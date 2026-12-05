[Setup]
AppName=WASD+ Pro 2026
AppVersion=4.2.2
AppPublisher=roplizer3-tech
DefaultDirName={autopf}\WASDPlusPro
DefaultGroupName=WASD+ Pro 2026
UninstallDisplayIcon={app}\WASDPlusPro.exe
Compression=lzma2/fast
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist-release
OutputBaseFilename=WASDPlusPro-v4.2.2-Setup
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\publish\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\WASD+ Pro 2026"; Filename: "{app}\WASDPlusPro.exe"
Name: "{autodesktop}\WASD+ Pro 2026"; Filename: "{app}\WASDPlusPro.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\WASDPlusPro.exe"; Description: "{cm:LaunchProgram,WASD+ Pro 2026}"; Flags: nowait postinstall skipifsilent
