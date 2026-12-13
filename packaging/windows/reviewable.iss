#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef NumericVersion
  #define NumericVersion "0.1.0.0"
#endif
#ifndef BinaryPath
  #define BinaryPath "..\..\target\x86_64-pc-windows-msvc\release\reviewable.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "reviewable-" + AppVersion + "-windows-x86_64-setup"
#endif

[Setup]
AppId={{8F1A2C5D-7E94-4B83-A1E6-4D7E8F3B2C1A}
AppName=Reviewable
AppVersion={#AppVersion}
AppVerName=Reviewable {#AppVersion}
AppPublisher=Launch Platform LLC
AppPublisherURL=https://github.com/LaunchPlatform/reviewable
AppSupportURL=https://github.com/LaunchPlatform/reviewable/issues
AppUpdatesURL=https://github.com/LaunchPlatform/reviewable/releases
VersionInfoVersion={#NumericVersion}
DefaultDirName={autopf}\Reviewable
DefaultGroupName=Reviewable
LicenseFile=..\..\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ChangesEnvironment=yes
UninstallDisplayIcon={app}\reviewable.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add Reviewable to PATH (allows running reviewable from a terminal)"; GroupDescription: "Other tasks:"
Name: "installrevw"; Description: "Install optional 'revw' shell command (run revw to open the current folder)"; GroupDescription: "Other tasks:"; Flags: unchecked

[Files]
Source: "{#BinaryPath}"; DestDir: "{app}"; Flags: ignoreversion
Source: "revw.cmd"; DestDir: "{app}\bin"; Flags: ignoreversion; Tasks: installrevw
Source: "revw"; DestDir: "{app}\bin"; Flags: ignoreversion; Tasks: installrevw
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\icons\seti\NOTICE"; DestDir: "{app}"; DestName: "SETI-ICONS-NOTICE.txt"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Reviewable"; Filename: "{app}\reviewable.exe"
Name: "{group}\{cm:UninstallProgram,Reviewable}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Reviewable"; Filename: "{app}\reviewable.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\reviewable.exe"; Description: "{cm:LaunchProgram,Reviewable}"; Flags: nowait postinstall skipifsilent

[Code]
function EnvRootKey: Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function EnvSubKey: String;
begin
  if IsAdminInstallMode then
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

function PathContainsEntry(Paths, Entry: String): Boolean;
var
  NormalizedEntry: String;
begin
  NormalizedEntry := Uppercase(RemoveBackslashUnlessRoot(Entry));
  Result :=
    (Pos(';' + NormalizedEntry + ';', ';' + Uppercase(Paths) + ';') > 0) or
    (Pos(';' + NormalizedEntry + '\;', ';' + Uppercase(Paths) + ';') > 0);
end;

procedure EnvAddPath(PathToAdd: String);
var
  Paths: String;
  CleanPath: String;
begin
  CleanPath := RemoveBackslashUnlessRoot(PathToAdd);

  if RegValueExists(EnvRootKey, EnvSubKey, 'Path') then
  begin
    if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', Paths) then
    begin
      Log('Skipping PATH update: existing Path registry value could not be read.');
      exit;
    end;
  end
  else
    Paths := '';

  if PathContainsEntry(Paths, CleanPath) then
    exit;

  if (Length(Paths) > 0) and (Paths[Length(Paths)] <> ';') then
    Paths := Paths + ';';
  Paths := Paths + CleanPath;

  if not RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', Paths) then
    Log('Failed to write updated Path registry value.');
end;

procedure RemoveAllPathMatches(var Paths: String; Candidate: String);
var
  P: Integer;
begin
  while True do
  begin
    P := Pos(';' + Uppercase(Candidate) + ';', ';' + Uppercase(Paths) + ';');
    if P = 0 then
      break;
    if P = 1 then
      Delete(Paths, 1, Length(Candidate) + 1)
    else
      Delete(Paths, P - 1, Length(Candidate) + 1);
  end;
end;

procedure EnvRemovePath(PathToRemove: String);
var
  Paths: String;
  OriginalPaths: String;
  CleanPath: String;
begin
  if not RegQueryStringValue(EnvRootKey, EnvSubKey, 'Path', Paths) then
    exit;

  OriginalPaths := Paths;
  CleanPath := RemoveBackslashUnlessRoot(PathToRemove);
  RemoveAllPathMatches(Paths, CleanPath);
  RemoveAllPathMatches(Paths, CleanPath + '\');

  if Paths <> OriginalPaths then
  begin
    if not RegWriteExpandStringValue(EnvRootKey, EnvSubKey, 'Path', Paths) then
      Log('Failed to write cleaned Path registry value.');
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    if WizardIsTaskSelected('addtopath') then
      EnvAddPath(ExpandConstant('{app}'));
    if WizardIsTaskSelected('installrevw') then
      EnvAddPath(ExpandConstant('{app}\bin'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  // Run in usUninstall so Inno Setup's ChangesEnvironment WM_SETTINGCHANGE broadcast
  // (during PerformUninstall) picks up the updated registry value.
  if CurUninstallStep = usUninstall then
  begin
    EnvRemovePath(ExpandConstant('{app}'));
    EnvRemovePath(ExpandConstant('{app}\bin'));
  end;
end;
