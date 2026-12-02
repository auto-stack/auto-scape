; AutoScape Windows preview installer (PLAN-018).
; Compiled by scripts/package-preview.ps1, which defines:
;   PayloadDir      the staged payload (auto-scape.exe and resources/)
;   AppVersion      numeric, "0.1.0.0"
;   SourceRevision  the full source revision
;   SourceShort     the 12-character short revision
;   OutputDir       where the installer is written
;
; Per user, no administrator: the program goes to %LOCALAPPDATA%\Programs\AutoScape
; and the profile stays in %USERPROFILE%\.config\autoos\apps\autoscape, outside
; the install directory, so an upgrade keeps it and the uninstaller leaves it.
; Compiled with Inno Setup 6 (ISCC.exe). Missing-runtime online bootstrapper
; branches (WebView2 / VC++ 2015-2022) remain to be tested on a bare Windows
; machine without those system runtimes.

#ifndef AppVersion
  #define AppVersion "0.0.0.0"
#endif
#ifndef SourceRevision
  #define SourceRevision "unknown"
#endif
#ifndef SourceShort
  #define SourceShort SourceRevision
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
AppVerName=AutoScape {#AppVersion} ({#SourceShort})
AppPublisher=Auto Stack
DefaultDirName={localappdata}\Programs\AutoScape
DisableDirPage=auto
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir={#OutputDir}
OutputBaseFilename=AutoScapeSetup-{#AppVersion}-{#SourceShort}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=force
CloseApplicationsFilter=*.exe,*.dll
RestartApplications=no
SetupLogging=yes
UninstallDisplayName=AutoScape {#AppVersion} ({#SourceShort})
VersionInfoVersion={#AppVersion}
VersionInfoDescription=AutoScape {#AppVersion} ({#SourceRevision})

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[InstallDelete]
; Replace bundled resources cleanly on upgrade so removed files do not linger.
Type: filesandordirs; Name: "{app}\resources"

[Files]
Source: "{#PayloadDir}\auto-scape.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#PayloadDir}\resources\*"; DestDir: "{app}\resources"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\AutoScape"; Filename: "{app}\auto-scape.exe"
Name: "{autodesktop}\AutoScape"; Filename: "{app}\auto-scape.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\auto-scape.exe"; Description: "{cm:LaunchProgram,AutoScape}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Remove any leftover directories inside the install tree; user data stays in
; %USERPROFILE%\.config\autoos\apps\autoscape outside {app}.
Type: filesandordirs; Name: "{app}\resources"

[Code]
const
  Webview2Key = 'Software\Microsoft\EdgeUpdate\Clients\' + '{#Webview2Client}';
  VcRuntimeKey = 'Software\Microsoft\VisualStudio\14.0\VC\Runtimes\x64';

function HasWebView2Version(const RootKey: Integer): Boolean;
var
  Value: String;
begin
  Result := RegQueryStringValue(RootKey, Webview2Key, 'pv', Value) and
            (Value <> '') and (Value <> '0.0.0.0') and (Value <> '0.0.0');
end;

// Microsoft Edge WebView2 Evergreen detection: HKLM (32/64-bit views) or HKCU.
function WebView2Installed(): Boolean;
begin
  Result := HasWebView2Version(HKLM32) or
            HasWebView2Version(HKLM64) or
            HasWebView2Version(HKCU);
end;

// Visual C++ 2019/2022 Redistributable (x64) supplies VCRUNTIME140.dll and
// VCRUNTIME140_1.dll (introduced in 14.20). Check registry DWORDs first, then
// fall back to the runtime DLLs in System32.
function VcRuntimeKeyPresent(const RootKey: Integer): Boolean;
var
  Installed, Major, Minor: Cardinal;
begin
  Result := RegQueryDWordValue(RootKey, VcRuntimeKey, 'Installed', Installed) and
            (Installed = 1) and
            RegQueryDWordValue(RootKey, VcRuntimeKey, 'Major', Major) and
            RegQueryDWordValue(RootKey, VcRuntimeKey, 'Minor', Minor) and
            ((Major > 14) or ((Major = 14) and (Minor >= 20)));
end;

function VcRuntimeInstalled(): Boolean;
begin
  Result := VcRuntimeKeyPresent(HKLM64) or
            VcRuntimeKeyPresent(HKLM32) or
            (FileExists(ExpandConstant('{sys}\vcruntime140.dll')) and
             FileExists(ExpandConstant('{sys}\vcruntime140_1.dll')));
end;

// Downloads a Microsoft bootstrapper into {tmp} and runs it. When Elevated is
// True, ShellExec('runas', ...) requests UAC elevation so a per-user setup can
// install machine-wide redistributables such as vc_redist.x64.exe.
function DownloadAndRunRuntime(const Title, Url, FileName, Arguments: String;
  const Elevated: Boolean): Boolean;
var
  Path: String;
  Code: Integer;
begin
  Result := False;
  if WizardSilent then
    Exit;
  if MsgBox(Title + ' is required. Download and install it now?', mbConfirmation, MB_YESNO) = IDNO then
    Exit;
  Path := ExpandConstant('{tmp}\') + FileName;
  try
    DownloadTemporaryFile(Url, FileName, '', nil);
  except
    Log('Failed to download ' + Url + ': ' + GetExceptionMessage);
    Exit;
  end;
  if not FileExists(Path) then
    Exit;
  if Elevated then begin
    Result := ShellExec('runas', Path, Arguments, '', SW_SHOW, ewWaitUntilTerminated, Code);
    if not Result then
      Log('ShellExec(runas) failed for ' + FileName + ': ' + SysErrorMessage(Code));
  end else begin
    if Exec(Path, Arguments, '', SW_SHOW, ewWaitUntilTerminated, Code) then
      Result := (Code = 0) or (Code = 3010)
    else
      Log('Exec failed for ' + FileName + ': ' + SysErrorMessage(Code));
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not VcRuntimeInstalled() then begin
    DownloadAndRunRuntime('The Microsoft Visual C++ 2015-2022 Redistributable (x64)',
      '{#VcRedist}', 'vc_redist.x64.exe', '/install /quiet /norestart', True);
    if not VcRuntimeInstalled() then begin
      Result := 'AutoScape needs the Microsoft Visual C++ 2015-2022 Redistributable (x64), which could not be installed.' + #13#10 +
                'Get it from https://aka.ms/vs/17/release/vc_redist.x64.exe and run Setup again.';
      Exit;
    end;
  end;
  if not WebView2Installed() then begin
    DownloadAndRunRuntime('The Microsoft Edge WebView2 Runtime',
      '{#Webview2Setup}', 'MicrosoftEdgeWebview2Setup.exe', '/silent /install', False);
    if (not WebView2Installed()) and (not WizardSilent) then
      MsgBox('AutoScape can still be installed, but web pages need the Microsoft Edge WebView2 Runtime.' + #13#10 +
             'Get it from https://developer.microsoft.com/microsoft-edge/webview2/', mbInformation, MB_OK);
  end;
end;

function InitializeUninstall(): Boolean;
begin
  // The profile (history, favorites, snapshots and site permissions) is kept.
  Result := True;
end;
