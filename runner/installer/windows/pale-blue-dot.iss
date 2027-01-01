#define MyAppName "Pale Blue Dot"
#define MyAppVersion "0.1.0"
#define MyAppPublisher "Pale Blue Dot"
#define MyAppURL "http://localhost:4180"

[Setup]
AppId={{8F3C2A71-6B14-4E2A-9C55-7A1D0B4E91F2}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={localappdata}\Programs\PaleBlueDot
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\..\..\dist
OutputBaseFilename=PaleBlueDot-Setup
Compression=lzma
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\PaleBlueDot.exe
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
CloseApplicationsFilter=PaleBlueDot.exe,pale-blue-dot-rs.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked
Name: "startup"; Description: "Start Pale Blue Dot when Windows starts"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "stage\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs; Excludes: "workload\*,src\*,runtime\*,fixtures\*,*.wgsl"
Source: "Launch-PaleBlueDot.ps1"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Pale Blue Dot"; Filename: "{app}\PaleBlueDot.exe"; WorkingDir: "{app}"
Name: "{group}\Stop Pale Blue Dot Runner"; Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\Stop-PaleBlueDot.ps1"""; WorkingDir: "{app}"
Name: "{autodesktop}\Pale Blue Dot"; Filename: "{app}\PaleBlueDot.exe"; WorkingDir: "{app}"; Tasks: desktopicon
Name: "{userstartup}\Pale Blue Dot"; Filename: "{app}\PaleBlueDot.exe"; WorkingDir: "{app}"; Tasks: startup

[Run]
; PrivilegesRequired=lowest makes Inno Setup pass Redirection Guard to [Run] children.
; Launch through Task Scheduler or Explorer so PaleBlueDot.exe gets a normal
; user token. WMI Win32_Process.Create keeps the installer's Redirection Guard.
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File ""{app}\Launch-PaleBlueDot.ps1"""; Description: "Launch Pale Blue Dot"; Flags: postinstall nowait runhidden

[UninstallRun]
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\Stop-PaleBlueDot.ps1"""; Flags: runhidden; RunOnceId: "StopPaleBlueDot"
