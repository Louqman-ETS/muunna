; Inno Setup: installs for the current user, without administrator rights.
#ifndef Version
  #define Version "0.1.0"
#endif

[Setup]
AppId={{B8A0C0E5-6C0B-4C6B-9E0E-7D1C6E5B1F20}
AppName=Kimia
AppVersion={#Version}
AppPublisher=Louqman
DefaultDirName={localappdata}\Programs\Kimia
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir=..\..\dist
OutputBaseFilename=Kimia-{#Version}-windows
SetupIconFile=..\icon\kimia.ico
UninstallDisplayIcon={app}\Kimia.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[Files]
Source: "..\..\dist\Kimia\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{userprograms}\Kimia"; Filename: "{app}\Kimia.exe"

[Run]
Filename: "{app}\Kimia.exe"; Parameters: "--register"; Flags: runhidden
Filename: "{app}\Kimia.exe"; Description: "{cm:LaunchProgram,Kimia}"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\Kimia.exe"; Parameters: "--unregister"; Flags: runhidden; RunOnceId: "menu"
