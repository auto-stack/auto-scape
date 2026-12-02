; AutoScape Windows preview installer (PLAN-018).
; Compiled by scripts/package-preview.ps1, which defines:
;   PayloadDir      the staged payload (auto-scape.exe and resources/)
;   AppVersion      numeric, "0.1.0.0"
;   SourceRevision  the full source revision
;   OutputDir       where the installer is written
;
; Per user, no administrator: the program goes to %LOCALAPPDATA%\Programs\AutoScape
; and the profile stays in %USERPROFILE%\.config\autoos\apps\autoscape, outside
; the install directory, so an upgrade keeps it and the uninstaller leaves it.
; NOT YET COMPILED: this definition was written without Inno Setup on the
; build machine. Compile and run it before relying on it.

#ifndef AppVersion
  #define AppVersion "0.0.0.0"
#endif
#ifndef SourceRevision
  #define SourceRevision "unknown"
#endif
#ifndef PayloadDir
  #define PayloadDir "..\dist\payload"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

; Microsoft Edge WebView2 Runtime (Evergreen), per Microsoft's detection guidance.
#define Webview2Client "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
#define Webview2Setup "https://go.microsoft.com/fwlink/p/?LinkId=2124703"
; Microsoft Visual C++ 2015-2022 Redistributable (x64).
#define VcRedist "https://aka.ms/vs/17/release/vc_redist.x64.exe"

[Setup]
AppId={{8E0C4B62-6B1E-4E7B-9B3A-2C1D5A0F9E41}
AppName=AutoScape
AppVersion={#AppVersion}
AppVerName=AutoScape {#AppVersion} ({#SourceRevision})
AppPublisher=Auto Stack
DefaultDirName={localappdata}\Programs\AutoScape
DisableDirPage=auto
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir={#OutputDir}
OutputBaseFilename=AutoScapeSetup-{#AppVersion}-{#SourceRevision}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
UninstallDisplayName=AutoScape {#AppVersion}
VersionInfoVersion={#AppVersion}

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#PayloadDir}\auto-scape.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\resources\*"; DestDir: "{app}\resources"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\AutoScape"; Filename: "{app}\auto-scape.exe"
Name: "{autodesktop}\AutoScape"; Filename: "{app}\auto-scape.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\auto-scape.exe"; Description: "{cm:LaunchProgram,AutoScape}"; Flags: nowait postinstall skipifsilent

[Code]
const
  Webview2Key32 = 'Software\Microsoft\EdgeUpdate\Clients\' + '{#Webview2Client}';
  Webview2Key64 = 'Software\WOW6432Node\Microsoft\EdgeUpdate\Clients\' + '{#Webview2Client}';
  VcRuntimeKey = 'Software\Microsoft\VisualStudio\14.0\VC\Runtimes\x64';

// A runtime counts as present when its version value is set and not 0.0.0.0.
function Installed(const Key32, Key64: String): Boolean;
var
  Value: String;
begin
  Result := False;
  if RegQueryStringValue(HKLM, Key64, 'pv', Value) or RegQueryStringValue(HKLM, Key32, 'pv', Value) or
     RegQueryStringValue(HKCU, Key32, 'pv', Value) then
    Result := (Value <> '') and (Value <> '0.0.0.0') and (Value <> '0.0.0');
end;

// Downloads a Microsoft bootstrapper and runs it quietly. Returns False when
// the user declines or the download fails; the setup goes on and the app
// names what is missing.
function InstallRuntime(const Title, Url, FileName, Arguments: String): Boolean;
var
  Path: String;
  Code: Integer;
begin
  Result := False;
  if MsgBox(Title + ' is required. Download and install it now?', mbConfirmation, MB_YESNO) = IDNO then
    Exit;
  Path := ExpandConstant('{tmp}\') + FileName;
  DownloadTemporaryFile(Url, FileName, '', nil);
  if not FileExists(Path) then
    Exit;
  if Exec(Path, Arguments, '', SW_SHOW, ewWaitUntilTerminated, Code) then
    Result := (Code = 0) or (Code = 3010);
end;

function InitializeSetup(): Boolean;
begin
  Result := True;
  if not Installed(Webview2Key32, Webview2Key64) then
    if not InstallRuntime('The Microsoft Edge WebView2 Runtime', '{#Webview2Setup}',
        'MicrosoftEdgeWebview2Setup.exe', '/silent /install') then
      MsgBox('AutoScape is installed, but web pages need the Microsoft Edge WebView2 Runtime.' + #13#10 +
             'Get it from https://developer.microsoft.com/microsoft-edge/webview2/', mbInformation, MB_OK);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not Installed(VcRuntimeKey, VcRuntimeKey) then
    if not InstallRuntime('The Microsoft Visual C++ 2015-2022 Redistributable', '{#VcRedist}',
        'vc_redist.x64.exe', '/install /quiet /norestart') then
      Result := 'AutoScape needs the Microsoft Visual C++ 2015-2022 Redistributable (x64), which could not be installed.';
end;

function InitializeUninstall(): Boolean;
begin
  // The profile (history, favorites, snapshots and site permissions) is kept.
  Result := True;
end;
