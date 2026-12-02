[CmdletBinding()]
param(
    [string] $MirrorRoot,
    [switch] $Offline,
    # Inno Setup's ISCC.exe. Found on the PATH or in its default location when omitted.
    [string] $InnoSetup,
    # Produce the staged payload, its manifest and the zip; no installer.
    [switch] $SkipInstaller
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
$group = Join-Path $target "auto-os/$short"
$exe = Join-Path $target 'debug/auto-scape.exe'
$stamp = Join-Path $target 'ace-node-desktop/out/f0-build-stamp.txt'
# The provider cache records the rustc that built it. Prepare it without the
# developer's prepared identity, so the stamp is this machine's toolchain.
Remove-Item Env:\ACE_NODE_DESKTOP_PREPARED_RUSTC -ErrorAction SilentlyContinue
Remove-Item Env:\ACE_NODE_DESKTOP_ROOT -ErrorAction SilentlyContinue
& $exe --prep-only
if ($LASTEXITCODE -ne 0) { throw "Provider preparation exited with $LASTEXITCODE" }
if (-not (Test-Path -LiteralPath $stamp)) { throw "Provider cache has no build stamp at $stamp" }

$name = "autoscape-$version-$short"
$dist = Join-Path $app 'dist'
$payload = Join-Path $dist "$name/payload"
if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Recurse -Force }
$resources = Join-Path $payload 'resources'
New-Item -ItemType Directory -Force -Path (Join-Path $resources 'ase-m0'), (Join-Path $resources 'ui') | Out-Null
Copy-Item -LiteralPath $exe -Destination $payload
Copy-Item -Path (Join-Path $group 'auto-lang/experimental/ase-m0/fixtures') -Destination (Join-Path $resources 'ase-m0') -Recurse
Copy-Item -Path (Join-Path $group 'auto-ui/examples/ui/013-todo') -Destination (Join-Path $resources 'ui') -Recurse
Copy-Item -LiteralPath (Join-Path $target 'ace-node-desktop') -Destination $resources -Recurse

$files = @(Get-ChildItem -LiteralPath $payload -Recurse -File | Sort-Object FullName | ForEach-Object {
    [ordered]@{
        path = [IO.Path]::GetRelativePath($payload, $_.FullName).Replace('\', '/')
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
    upstreams = Get-Content -Raw -LiteralPath (Join-Path $app 'upstreams.json') | ConvertFrom-Json -AsHashtable
    requires = @(
        'Microsoft Edge WebView2 Runtime (Evergreen)'
        'Microsoft Visual C++ 2015-2022 Redistributable (x64)'
    )
    files = $files
}
$manifest | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $resources 'release-manifest.json') -Encoding utf8NoBOM

$zip = Join-Path $dist "$name.zip"
Compress-Archive -LiteralPath $payload -DestinationPath $zip -Force
"$((Get-Sha256 $zip))  $name.zip" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
Write-Output "payload $payload"
Write-Output "zip $zip sha256 $(Get-Sha256 $zip)"

if ($SkipInstaller) { return }

$iscc = $InnoSetup
if (-not $iscc) { $iscc = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source }
foreach ($candidate in @(
    (Join-Path $env:LOCALAPPDATA 'Programs/Inno Setup 6/ISCC.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6/ISCC.exe'),
    (Join-Path $env:ProgramFiles 'Inno Setup 6/ISCC.exe')
)) {
    if (-not $iscc -and (Test-Path -LiteralPath $candidate)) { $iscc = $candidate }
}
if (-not $iscc -or -not (Test-Path -LiteralPath $iscc)) {
    throw 'Inno Setup 6 (ISCC.exe) was not found. Install it, pass -InnoSetup <path>, or use -SkipInstaller.'
}
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "The Cargo version '$version' must be three numbers for the installer." }
& $iscc "/DPayloadDir=$payload" "/DAppVersion=$version.0" "/DSourceRevision=$revision" "/DOutputDir=$dist" (Join-Path $PSScriptRoot '../installer/autoscape.iss')
if ($LASTEXITCODE -ne 0) { throw "Inno Setup exited with $LASTEXITCODE" }
$setup = Join-Path $dist "AutoScapeSetup-$version.0-$short.exe"
"$((Get-Sha256 $setup))  $([IO.Path]::GetFileName($setup))" | Set-Content -LiteralPath "$setup.sha256" -Encoding ascii
Write-Output "installer $setup sha256 $(Get-Sha256 $setup)"
