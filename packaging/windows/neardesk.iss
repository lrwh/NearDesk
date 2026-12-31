[Setup]
AppId=org.neardesk.desktop
AppName=NearDesk
AppVersion={#AppVersion}
DefaultDirName={autopf}\NearDesk
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
SetupIconFile=NearDesk.ico
UninstallDisplayIcon={app}\neardesk.exe
CloseApplications=yes
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\..\target\dist
OutputBaseFilename=NearDesk-{#AppVersion}-windows-x64-setup

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\neardesk.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.zh-CN.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\docs\USER-GUIDE.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\NearDesk"; Filename: "{app}\neardesk.exe"
Name: "{autodesktop}\NearDesk"; Filename: "{app}\neardesk.exe"; Tasks: desktopicon
