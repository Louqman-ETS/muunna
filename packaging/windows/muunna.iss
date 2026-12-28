; Inno Setup: installs for the current user, without administrator rights.
#ifndef Version
  #define Version "0.1.0"
#endif

[Setup]
AppId={{654B311D-9414-4A53-957A-36ACC1AE08BF}
AppName=Muunna
AppVersion={#Version}
AppPublisher=Louqman
DefaultDirName={localappdata}\Programs\Muunna
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir=..\..\dist
OutputBaseFilename=Muunna-{#Version}-windows
SetupIconFile=..\icon\muunna.ico
UninstallDisplayIcon={app}\Muunna.exe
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
Source: "..\..\dist\Muunna\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[InstallDelete]
Type: files; Name: "{app}\muunna_shell.*.old"

[Icons]
Name: "{userprograms}\Muunna"; Filename: "{app}\Muunna.exe"

[Run]
Filename: "{app}\Muunna.exe"; Parameters: "--register"; Flags: runhidden; Check: not Update
; An update started by Muunna itself, see `update` in the app.
Filename: "{app}\Muunna.exe"; Parameters: "--refresh"; Flags: runhidden; Check: Update
Filename: "{app}\Muunna.exe"; Flags: nowait; Check: Reopen
; Windows 11 only: Windows 10 has a single menu.
Filename: "{app}\Muunna.exe"; Parameters: "--short-menu"; Description: "{cm:ShortMenu}"; Flags: postinstall runhidden skipifsilent; MinVersion: 10.0.22000; Check: FileExists(ExpandConstant('{app}\MuunnaMenu.msix'))
Filename: "{app}\Muunna.exe"; Description: "{cm:LaunchProgram,Muunna}"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\Muunna.exe"; Parameters: "--unregister"; Flags: runhidden; RunOnceId: "menu"
Filename: "{app}\Muunna.exe"; Parameters: "--no-short-menu"; Flags: runhidden; RunOnceId: "shortmenu"; MinVersion: 10.0.22000

[UninstallDelete]
Type: files; Name: "{app}\muunna_shell.*.old"

[Code]
// Muunna was called Kimia until 0.2.1. Its own uninstaller takes away the program, its folder and both
// menus; the settings are taken over by the app.
const
  Old = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{B8A0C0E5-6C0B-4C6B-9E0E-7D1C6E5B1F20}_is1';

function OldFile(Name: String): String;
begin
  Result := '';
  if RegQueryStringValue(HKCU, Old, 'InstallLocation', Result) then
    Result := AddBackslash(Result) + Name;
end;

procedure RegisterExtraCloseApplicationsResources;
begin
  if OldFile('') <> '' then
    RegisterExtraCloseApplicationsResource(False, OldFile('Kimia.exe'));
end;

procedure CurStepChanged(Step: TSetupStep);
var
  Folder, Command: String;
  Code: Integer;
begin
  // Setup closes the programs in use right after ssInstall: only then can their files go.
  if (Step <> ssPostInstall) or not RegQueryStringValue(HKCU, Old, 'UninstallString', Command) then
    Exit;
  Folder := OldFile('');
  Exec(RemoveQuotes(Command), '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART', '', SW_HIDE, ewWaitUntilTerminated, Code);
  // Files in use stay behind while the old app closes: tried again for a while.
  if (Folder = '') or (Pos('kimia', Lowercase(Folder)) = 0) then
    Exit;
  for Code := 1 to 20 do begin
    if DirExists(Folder) and not DelTree(Folder, True, True, True) then
      Sleep(500);
  end;
end;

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
function InUse(Name: String): Boolean;
var
  F: TFileStream;
begin
  Result := False;
  if FileExists(Name) then
    try
      F := TFileStream.Create(Name, fmOpenReadWrite or fmShareExclusive);
      F.Free;
    except
      Result := True;
    end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Name: String;
  I: Integer;
begin
  // An update starts while the app is leaving: it gets the time to do so.
  for I := 1 to 60 do
    if Update and InUse(ExpandConstant('{app}\Muunna.exe')) then
      Sleep(250);
  Name := ExpandConstant('{app}\muunna_shell');
  if FileExists(Name + '.dll') then
    RenameFile(Name + '.dll', Name + '.' + GetDateTimeString('yyyymmddhhnnss', #0, #0) + '.old');
  Result := '';
end;
