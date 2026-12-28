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

[CustomMessages]
en.ShortMenu=Also add "Convert" to the short right-click menu (asks for an administrator, restarts File Explorer)
fr.ShortMenu=Ajouter aussi « Convertir » au menu court du clic droit (demande un administrateur, relance l'Explorateur)

[Files]
Source: "..\..\dist\Kimia\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[InstallDelete]
Type: files; Name: "{app}\menu.ps1"
Type: files; Name: "{app}\kimia_shell.*.old"

[Icons]
Name: "{userprograms}\Kimia"; Filename: "{app}\Kimia.exe"

[Run]
Filename: "{app}\Kimia.exe"; Parameters: "--register"; Flags: runhidden; Check: not Update
; An update started by Kimia itself, see `update` in the app.
Filename: "{app}\Kimia.exe"; Parameters: "--refresh"; Flags: runhidden; Check: Update
Filename: "{app}\Kimia.exe"; Flags: nowait; Check: Reopen
; Windows 11 only: Windows 10 has a single menu.
Filename: "{app}\Kimia.exe"; Parameters: "--short-menu"; Description: "{cm:ShortMenu}"; Flags: postinstall runhidden skipifsilent; MinVersion: 10.0.22000; Check: FileExists(ExpandConstant('{app}\KimiaMenu.msix'))
Filename: "{app}\Kimia.exe"; Description: "{cm:LaunchProgram,Kimia}"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\Kimia.exe"; Parameters: "--unregister"; Flags: runhidden; RunOnceId: "menu"
Filename: "{app}\Kimia.exe"; Parameters: "--no-short-menu"; Flags: runhidden; RunOnceId: "shortmenu"; MinVersion: 10.0.22000

[UninstallDelete]
Type: files; Name: "{app}\kimia_shell.*.old"

[Code]
function Update: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

function Reopen: Boolean;
begin
  Result := ExpandConstant('{param:REOPEN|0}') = '1';
end;

// File Explorer may be using the library of the short menu. A library in use can be renamed, not
// replaced: so nothing of the user has to be closed.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Name: String;
begin
  Name := ExpandConstant('{app}\kimia_shell');
  if FileExists(Name + '.dll') then
    RenameFile(Name + '.dll', Name + '.' + GetDateTimeString('yyyymmddhhnnss', #0, #0) + '.old');
  Result := '';
end;
