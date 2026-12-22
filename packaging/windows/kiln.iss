; The Windows installer. Built by tools/package.ps1, which passes the version.
; Installs for the current user, so it needs no administrator rights.

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif

[Setup]
AppId={{7D0E8A62-3C0B-4E57-9B1B-6A6C2F1D7A55}
AppName=Kiln
AppVersion={#AppVersion}
AppPublisher=Kiln contributors
DefaultDirName={autopf}\Kiln
DefaultGroupName=Kiln
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\..\assets\icon\kiln.ico
UninstallDisplayIcon={app}\kiln.exe
UninstallDisplayName=Kiln
OutputDir=..\..\target\dist
OutputBaseFilename=kiln-{#AppVersion}-windows-x86_64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\..\LICENSE
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=yes

[Tasks]
Name: "desktopicon"; Description: "Put a shortcut on the desktop"; Flags: unchecked
Name: "path"; Description: "Add kiln to PATH, for terminals and AI agents"; Flags: unchecked

[Files]
Source: "..\..\target\starter\*"; DestDir: "{app}\starter"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\..\target\release\kiln.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\assets\fonts\*-OFL.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "{#PublicDocs}\*.md"; DestDir: "{app}\docs"; Flags: ignoreversion recursesubdirs
Source: "..\..\examples\README.md"; DestDir: "{app}\examples"; Flags: ignoreversion
Source: "..\..\examples\Blink\Blink.ino"; DestDir: "{app}\examples\Blink"; Flags: ignoreversion
Source: "..\..\examples\ESP32Info\ESP32Info.ino"; DestDir: "{app}\examples\ESP32Info"; Flags: ignoreversion
Source: "..\..\examples\PlatformIOBlink\platformio.ini"; DestDir: "{app}\examples\PlatformIOBlink"; Flags: ignoreversion
Source: "..\..\examples\PlatformIOBlink\src\main.cpp"; DestDir: "{app}\examples\PlatformIOBlink\src"; Flags: ignoreversion
Source: "..\..\examples\PlatformIOBlink\include\blink.h"; DestDir: "{app}\examples\PlatformIOBlink\include"; Flags: ignoreversion
Source: "..\..\examples\PlatformIOBlink\test\test_blink\test_main.cpp"; DestDir: "{app}\examples\PlatformIOBlink\test\test_blink"; Flags: ignoreversion
Source: "..\..\examples\plugins\tidy\plugin.toml"; DestDir: "{app}\examples\plugins\tidy"; Flags: ignoreversion
Source: "..\..\examples\plugins\tidy\plugin.wat"; DestDir: "{app}\examples\plugins\tidy"; Flags: ignoreversion
Source: "..\..\examples\plugins\tidy\plugin.wasm"; DestDir: "{app}\examples\plugins\tidy"; Flags: ignoreversion

[Icons]
Name: "{group}\Kiln quick start"; Filename: "{app}\docs\quick-start.md"
Name: "{group}\Kiln"; Filename: "{app}\kiln.exe"
Name: "{autodesktop}\Kiln"; Filename: "{app}\kiln.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\kiln.exe"; Description: "Start Kiln"; Flags: nowait postinstall skipifsilent

[Code]
function EnvironmentRoot: Integer;
begin
  if IsAdminInstallMode then Result := HKEY_LOCAL_MACHINE
  else Result := HKEY_CURRENT_USER;
end;

function EnvironmentKey: String;
begin
  if IsAdminInstallMode then
    Result := 'System\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Paths: String;
begin
  if (CurStep <> ssPostInstall) or not WizardIsTaskSelected('path') then exit;
  if not RegQueryStringValue(EnvironmentRoot, EnvironmentKey, 'Path', Paths) then Paths := '';
  if Pos(';' + Lowercase(ExpandConstant('{app}')) + ';', ';' + Lowercase(Paths) + ';') > 0 then exit;
  if (Paths <> '') and (Paths[Length(Paths)] <> ';') then Paths := Paths + ';';
  RegWriteExpandStringValue(EnvironmentRoot, EnvironmentKey, 'Path', Paths + ExpandConstant('{app}'));
end;

{ Take only our own folder out of PATH again. Settings and projects stay. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Paths, Ours: String;
  At: Integer;
begin
  if CurUninstallStep <> usPostUninstall then exit;
  if not RegQueryStringValue(EnvironmentRoot, EnvironmentKey, 'Path', Paths) then exit;
  Ours := ';' + Lowercase(ExpandConstant('{app}')) + ';';
  At := Pos(Ours, ';' + Lowercase(Paths) + ';');
  if At = 0 then exit;
  Paths := ';' + Paths + ';';
  Delete(Paths, At, Length(Ours) - 1);
  Paths := Copy(Paths, 2, Length(Paths) - 2);
  RegWriteExpandStringValue(EnvironmentRoot, EnvironmentKey, 'Path', Paths);
end;
