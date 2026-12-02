[CmdletBinding()]
param(
    [string] $MirrorRoot,
    [switch] $Offline,
    # Inno Setup's ISCC.exe. Found on the PATH or in its default location when omitted.
    [string] $InnoSetup,
    # Produce the staged payload, its manifest and the zip; no installer.
    [switch] $SkipInstaller,
    # Compile the installer directly from an existing verified payload directory
    # (no Git/Rust/Cargo required; compatible with stock Windows PowerShell 5.1).
    [string] $FromPayload,
    # Output directory when compiling from -FromPayload (defaults to parent of payload).
    [string] $OutputDir
)

# PLAN-018: builds a versioned Windows preview candidate from the committed
# source and its pinned upstreams, and stages everything the installed
# executable reads into one payload:
#
#   dist/autoscape-<version>-<rev12>/payload/auto-scape.exe
#   dist/autoscape-<version>-<rev12>/payload/resources/…
#   dist/autoscape-<version>-<rev12>.zip and .zip.sha256
#   dist/AutoScapeSetup-<version>.0-<rev12>.exe and .sha256   (needs Inno Setup 6)
#
# The payload records its identity in resources/release-manifest.json: source
# revision, upstream pins, the rustc of the build and the SHA-256 of every file.
# On a clean Windows VM with Inno Setup 6 but no toolchain, pass -FromPayload
# pointing at the extracted payload directory to verify every file hash against
# release-manifest.json and compile AutoScapeSetup-*.exe.

$ErrorActionPreference = 'Stop'

function Invoke-Git {
    $result = & git @args
    if ($LASTEXITCODE -ne 0) {
        throw "git $($args -join ' ') exited with $LASTEXITCODE"
    }
    $result
}

function Get-Sha256([string] $Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-RelativeUnixPath([string] $BaseDir, [string] $FullPath) {
    $base = $BaseDir.TrimEnd('\', '/')
    if (-not $FullPath.StartsWith($base, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Path '$FullPath' is not under '$base'"
    }
    $FullPath.Substring($base.Length).TrimStart('\', '/').Replace('\', '/')
}

function Write-Utf8NoBom([string] $Path, [string] $Text) {
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}

function Verify-PayloadManifest([string] $PayloadDir) {
    $manifestPath = Join-Path $PayloadDir 'resources\release-manifest.json'
    if (-not (Test-Path -LiteralPath $manifestPath)) {
        throw "Missing release manifest at $manifestPath"
    }
    $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    $expected = @{}
    foreach ($entry in $manifest.files) {
        $expected[$entry.path] = $entry
        $full = Join-Path $PayloadDir ($entry.path.Replace('/', '\'))
        if (-not (Test-Path -LiteralPath $full)) {
            throw "Payload file missing: $($entry.path)"
        }
        $item = Get-Item -LiteralPath $full
        if ($item.Length -ne [int64]$entry.bytes) {
            throw "Payload byte length mismatch for $($entry.path): got $($item.Length), expected $($entry.bytes)"
        }
        $actualSha = Get-Sha256 $full
        if ($actualSha -ne $entry.sha256) {
            throw "Payload SHA-256 mismatch for $($entry.path): got $actualSha, expected $($entry.sha256)"
        }
    }
    $actualFiles = @(Get-ChildItem -LiteralPath $PayloadDir -Recurse -File | ForEach-Object {
        Get-RelativeUnixPath $PayloadDir $_.FullName
    })
    foreach ($rel in $actualFiles) {
        if ($rel -eq 'resources/release-manifest.json') { continue }
        if (-not $expected.ContainsKey($rel)) {
            throw "Unexpected extra file in payload: $rel"
        }
    }
    return $manifest
}

function Find-Iscc([string] $Explicit) {
    $iscc = $Explicit
    if (-not $iscc) {
        $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
        if ($cmd) { $iscc = $cmd.Source }
    }
    $candidates = @()
    if ($env:LOCALAPPDATA) { $candidates += (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe') }
    if (${env:ProgramFiles(x86)}) { $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe') }
    if ($env:ProgramFiles) { $candidates += (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe') }
    foreach ($candidate in $candidates) {
        if (-not $iscc -and (Test-Path -LiteralPath $candidate)) { $iscc = $candidate }
    }
    if (-not $iscc -or -not (Test-Path -LiteralPath $iscc)) {
        throw 'Inno Setup 6 (ISCC.exe) was not found. Install it, pass -InnoSetup <path>, or use -SkipInstaller.'
    }
    return $iscc
}

function Build-Installer([string] $PayloadDir, [string] $Version, [string] $Revision, [string] $Short, [string] $DistDir) {
    $iscc = Find-Iscc $InnoSetup
    if ($Version -notmatch '^\d+\.\d+\.\d+$') {
        throw "The Cargo version '$Version' must be three numbers for the installer."
    }
    $iss = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\installer\autoscape.iss')).Path
    New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
    & $iscc "/DPayloadDir=$PayloadDir" "/DAppVersion=$Version.0" "/DSourceRevision=$Revision" "/DSourceShort=$Short" "/DOutputDir=$DistDir" $iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup exited with $LASTEXITCODE" }
    $setup = Join-Path $DistDir "AutoScapeSetup-$Version.0-$Short.exe"
    if (-not (Test-Path -LiteralPath $setup)) {
        throw "Expected installer output missing at $setup"
    }
    "$((Get-Sha256 $setup))  $([IO.Path]::GetFileName($setup))" | Set-Content -LiteralPath "$setup.sha256" -Encoding ascii
    Write-Output "installer $setup sha256 $(Get-Sha256 $setup)"
}

if ($FromPayload) {
    $payload = (Resolve-Path -LiteralPath $FromPayload).Path
    $manifest = Verify-PayloadManifest $payload
    $version = [string]$manifest.version
    $revision = [string]$manifest.source_revision
    $short = $revision.Substring(0, [Math]::Min(12, $revision.Length))
    $dist = if ($OutputDir) { $OutputDir } else { Split-Path -Parent $payload }
    Write-Output "verified payload $payload ($($manifest.files.Count) files, $version $short)"
    if ($SkipInstaller) { return }
    Build-Installer -PayloadDir $payload -Version $version -Revision $revision -Short $short -DistDir $dist
    return
}

$app = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
if (Invoke-Git -C $app status --porcelain --untracked-files=no) {
    throw 'Commit the AutoScape source changes before packaging.'
}
$revision = Invoke-Git -C $app rev-parse HEAD
$short = $revision.Substring(0, 12)
$version = (Select-String -LiteralPath (Join-Path $app 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches.Groups[1].Value

# The build is the committed revision, made from a clean clone with the pinned
# upstream group beside it (scripts/build-auto-os.ps1).
$env:AUTOSCAPE_SOURCE_REV = $revision
$buildArgs = @{}
if ($MirrorRoot) { $buildArgs.MirrorRoot = $MirrorRoot }
if ($Offline) { $buildArgs.Offline = $true }
& (Join-Path $PSScriptRoot 'build-auto-os.ps1') @buildArgs | Out-Null

$target = Join-Path $app 'target'
$group = Join-Path $target "auto-os\$short"
$exe = Join-Path $target 'debug\auto-scape.exe'
$stamp = Join-Path $target 'ace-node-desktop\out\f0-build-stamp.txt'
# The provider cache records the rustc that built it. Prepare it without the
# developer's prepared identity, so the stamp is this machine's toolchain.
Remove-Item Env:\ACE_NODE_DESKTOP_PREPARED_RUSTC -ErrorAction SilentlyContinue
Remove-Item Env:\ACE_NODE_DESKTOP_ROOT -ErrorAction SilentlyContinue
& $exe --prep-only
if ($LASTEXITCODE -ne 0) { throw "Provider preparation exited with $LASTEXITCODE" }
if (-not (Test-Path -LiteralPath $stamp)) { throw "Provider cache has no build stamp at $stamp" }

$name = "autoscape-$version-$short"
$dist = Join-Path $app 'dist'
$payload = Join-Path $dist "$name\payload"
if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Recurse -Force }
$resources = Join-Path $payload 'resources'
New-Item -ItemType Directory -Force -Path (Join-Path $resources 'ase-m0'), (Join-Path $resources 'ui') | Out-Null
Copy-Item -LiteralPath $exe -Destination $payload
Copy-Item -Path (Join-Path $group 'auto-lang\experimental\ase-m0\fixtures') -Destination (Join-Path $resources 'ase-m0') -Recurse
Copy-Item -Path (Join-Path $group 'auto-ui\examples\ui\013-todo') -Destination (Join-Path $resources 'ui') -Recurse
Copy-Item -LiteralPath (Join-Path $target 'ace-node-desktop') -Destination $resources -Recurse

$files = @(Get-ChildItem -LiteralPath $payload -Recurse -File | Sort-Object FullName | ForEach-Object {
    [ordered]@{
        path = Get-RelativeUnixPath $payload $_.FullName
        sha256 = Get-Sha256 $_.FullName
        bytes = $_.Length
    }
})
$manifest = [ordered]@{
    app = 'auto-scape'
    version = $version
    source_revision = $revision
    profile = 'dev'
    built_at = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    rustc = (& rustc --version)
    upstreams = (Get-Content -Raw -LiteralPath (Join-Path $app 'upstreams.json') | ConvertFrom-Json)
    requires = @(
        'Microsoft Edge WebView2 Runtime (Evergreen)'
        'Microsoft Visual C++ 2015-2022 Redistributable (x64)'
    )
    files = $files
}
Write-Utf8NoBom -Path (Join-Path $resources 'release-manifest.json') -Text ($manifest | ConvertTo-Json -Depth 6)

$zip = Join-Path $dist "$name.zip"
Compress-Archive -LiteralPath $payload -DestinationPath $zip -Force
"$((Get-Sha256 $zip))  $name.zip" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
Write-Output "payload $payload"
Write-Output "zip $zip sha256 $(Get-Sha256 $zip)"

if ($SkipInstaller) { return }
Build-Installer -PayloadDir $payload -Version $version -Revision $revision -Short $short -DistDir $dist
