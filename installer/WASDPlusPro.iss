[Setup]
AppName=WASD+ Pro Native
AppVersion=3.0.0
AppPublisher=roplizer3-tech
DefaultDirName={autopf}\WASDPlusPro
DefaultGroupName=WASD+ Pro Native
UninstallDisplayIcon={app}\WASDPlus.App.exe
Compression=lzma2/fast
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist-release
OutputBaseFilename=WASDPlusPro-Setup
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\publish\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\WASD+ Pro Native"; Filename: "{app}\WASDPlus.App.exe"
Name: "{autodesktop}\WASD+ Pro Native"; Filename: "{app}\WASDPlus.App.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\WASDPlus.App.exe"; Description: "{cm:LaunchProgram,WASD+ Pro Native}"; Flags: nowait postinstall skipifsilent
