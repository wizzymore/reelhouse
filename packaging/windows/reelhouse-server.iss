; Windows installer for Reelhouse Server (Inno Setup 6).
;
; Build it with scripts/build-windows-installer.ps1, or by hand:
;   iscc /DAppVersion=0.1.1 /DStagingDir=<folder with reelhouse-server.exe, reelhouse-launcher.exe,
;        ffmpeg.exe, ffprobe.exe, web\> /O<output dir> packaging\windows\reelhouse-server.iss
;
; Installs for the current user only, into %LOCALAPPDATA%\Programs\Reelhouse Server, without admin
; rights, so the server can update itself in place (src/update.rs). The library database and settings
; live in the data directory (%APPDATA%\reelhouse) and survive uninstalling.

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef StagingDir
  #error Pass /DStagingDir=<staging folder>
#endif

; Never change: update.rs uses it to keep the installed version current.
#define AppId "{5CFC9385-8070-4C82-8777-B56164132FC2}"

[Setup]
AppId={{#AppId}
AppName=Reelhouse Server
AppVersion={#AppVersion}
AppVerName=Reelhouse Server {#AppVersion}
AppPublisher=Reelhouse
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\Reelhouse Server
DefaultGroupName=Reelhouse Server
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\..\client\src-tauri\icons\icon.ico
UninstallDisplayIcon={app}\reelhouse.ico
UninstallDisplayName=Reelhouse Server
OutputBaseFilename=Reelhouse-Server-{#AppVersion}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; The running server is stopped in PrepareToInstall below.
CloseApplications=no

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StagingDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\..\client\src-tauri\icons\icon.ico"; DestDir: "{app}"; DestName: "reelhouse.ico"; Flags: ignoreversion

[Icons]
; The launcher starts the server without a terminal window, or opens the web UI if it already runs.
Name: "{autoprograms}\Reelhouse Server"; Filename: "{app}\reelhouse-launcher.exe"; IconFilename: "{app}\reelhouse.ico"; Comment: "Start Reelhouse Server, or open it in your browser"
Name: "{autodesktop}\Reelhouse Server"; Filename: "{app}\reelhouse-launcher.exe"; IconFilename: "{app}\reelhouse.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\reelhouse-launcher.exe"; Description: "Start Reelhouse Server"; Flags: nowait postinstall

[UninstallRun]
Filename: "{app}\reelhouse-server.exe"; Parameters: "stop"; Flags: runhidden waituntilterminated; RunOnceId: "StopServer"
Filename: "{app}\reelhouse-server.exe"; Parameters: "autostart off"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveLoginItem"

[UninstallDelete]
; Files a self-update added or left behind (*.old).
Type: filesandordirs; Name: "{app}"

[Code]
// Stop a running server before replacing its files (upgrade or reinstall).
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Server: String;
  Code: Integer;
begin
  Result := '';
  Server := ExpandConstant('{app}\reelhouse-server.exe');
  if FileExists(Server) then
    Exec(Server, 'stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
