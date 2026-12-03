; The installer of Vireo for Windows, for Inno Setup 6 (https://jrsoftware.org/isinfo.php).
;
; `cargo xtask dist` compiles it and passes the folders and the version as
; defines. To compile it by hand:
;
;   ISCC /DAppVersion=0.29.0 /DNumericVersion=0.29.0.0 /DSourceDir=<folder with vireo.exe>
;        /DOutputDir=<where to write> /DOutputBase=Vireo-Setup
;        /DIconFile=crates\app\resources\vireo.ico packaging\windows\vireo.iss
;
; The folder of the sources also holds bin\vireo.exe, the console launcher that is the `vireo`
; command of a terminal.
;
; The installer needs no administrator: it installs for the current user
; (under %LOCALAPPDATA%\Programs) and writes only to the user's part of the
; registry. Updating Vireo runs it again with /VERYSILENT; a Vireo of 0.29.0
; adds /RELAUNCH=1, and later versions start the program themselves.
;
; A build for testing updates passes /DTestId=<name>: it then has an identity of
; its own, so that installing and removing it never touches a Vireo that is
; installed for real (see "Testing updates" in CONTRIBUTING.md).

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef NumericVersion
  #define NumericVersion "0.0.0.0"
#endif
#ifndef SourceDir
  #error SourceDir is the folder that holds vireo.exe, bin\vireo.exe and the licenses.
#endif
#ifndef OutputDir
  #define OutputDir SourcePath + "Output"
#endif
#ifndef OutputBase
  #define OutputBase "Vireo-Setup"
#endif
#ifndef IconFile
  #define IconFile SourceDir + "\vireo.ico"
#endif

#ifdef TestId
  #define InstallerId "VireoTest-" + TestId
  #define ShownName "Vireo test " + TestId
#else
  ; Never change the id: it is how a newer installer finds the copy to update.
  #define InstallerId "{{B5E1C7A4-3F0D-4C86-9A52-6D1E8F47A9C3}"
  #define ShownName "Vireo"
#endif

; The files a double click can open that Vireo offers to take over.
#define Assoc(Ext) \
  "Root: HKCU; Subkey: ""Software\Classes\." + Ext + "\OpenWithProgids""; ValueType: string; ValueName: ""Vireo.File""; ValueData: """"; Flags: uninsdeletevalue; Tasks: associate"

[Setup]
AppId={#InstallerId}
AppName={#ShownName}
AppVersion={#AppVersion}
AppVerName={#ShownName} {#AppVersion}
AppPublisher=Vireo
VersionInfoVersion={#NumericVersion}
VersionInfoDescription=Vireo setup
DefaultDirName={autopf}\Vireo
DefaultGroupName={#ShownName}
DisableProgramGroupPage=yes
DisableReadyPage=no
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBase}
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\vireo.exe
UninstallDisplayName={#ShownName}
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "contextmenu"; Description: "Add ""Open with Vireo"" to the right-click menu of files and folders"; GroupDescription: "Explorer:"
Name: "addtopath"; Description: "Add the &vireo command to the PATH, to open files and folders from a terminal"; GroupDescription: "Command line:"
Name: "associate"; Description: "&Offer Vireo for common text and source files (Open with)"; GroupDescription: "File types:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\vireo.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\THIRD-PARTY-LICENSES.html"; DestDir: "{app}"; Flags: ignoreversion
; The `vireo` command of a terminal: a console program that starts vireo.exe, or runs it to its
; end for what answers in text, so that a shell can read its output and its exit code.
Source: "{#SourceDir}\bin\vireo.exe"; DestDir: "{app}\bin"; Flags: ignoreversion

[InstallDelete]
; Up to 1.0.1 the command was the batch file bin\vireo.cmd, which the launcher replaces: an
; update must not leave a second command of the same name beside it.
Type: files; Name: "{app}\bin\vireo.cmd"

[Icons]
Name: "{autoprograms}\{#ShownName}"; Filename: "{app}\vireo.exe"
Name: "{autodesktop}\{#ShownName}"; Filename: "{app}\vireo.exe"; Tasks: desktopicon

[Registry]
; "Open with Vireo" for files, folders and the background of a folder window.
Root: HKCU; Subkey: "Software\Classes\*\shell\Vireo"; ValueType: string; ValueName: ""; ValueData: "Open with Vireo"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\*\shell\Vireo"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\vireo.exe"""; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\*\shell\Vireo\command"; ValueType: string; ValueName: ""; ValueData: """{app}\vireo.exe"" ""%1"""; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Vireo"; ValueType: string; ValueName: ""; ValueData: "Open with Vireo"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Vireo"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\vireo.exe"""; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\Vireo\command"; ValueType: string; ValueName: ""; ValueData: """{app}\vireo.exe"" ""%1"""; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Vireo"; ValueType: string; ValueName: ""; ValueData: "Open Vireo here"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Vireo"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\vireo.exe"""; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\Vireo\command"; ValueType: string; ValueName: ""; ValueData: """{app}\vireo.exe"" ""%V"""; Tasks: contextmenu

; The kind of file Vireo opens, which the extensions below are offered for.
Root: HKCU; Subkey: "Software\Classes\Vireo.File"; ValueType: string; ValueName: ""; ValueData: "Vireo document"; Flags: uninsdeletekey; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\Vireo.File\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\vireo.exe,0"; Tasks: associate
Root: HKCU; Subkey: "Software\Classes\Vireo.File\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\vireo.exe"" ""%1"""; Tasks: associate
{#Assoc("txt")}
{#Assoc("md")}
{#Assoc("markdown")}
{#Assoc("json")}
{#Assoc("toml")}
{#Assoc("yaml")}
{#Assoc("yml")}
{#Assoc("xml")}
{#Assoc("ini")}
{#Assoc("cfg")}
{#Assoc("log")}
{#Assoc("env")}
{#Assoc("rs")}
{#Assoc("py")}
{#Assoc("js")}
{#Assoc("jsx")}
{#Assoc("ts")}
{#Assoc("tsx")}
{#Assoc("go")}
{#Assoc("c")}
{#Assoc("h")}
{#Assoc("cpp")}
{#Assoc("hpp")}
{#Assoc("cs")}
{#Assoc("java")}
{#Assoc("lua")}
{#Assoc("luau")}
{#Assoc("sh")}
{#Assoc("ps1")}
{#Assoc("html")}
{#Assoc("css")}
{#Assoc("sql")}

[Run]
Filename: "{app}\vireo.exe"; Description: "Launch Vireo"; Flags: nowait postinstall skipifsilent
; An update, which runs silently, starts the new version when it is done.
Filename: "{app}\vireo.exe"; Flags: nowait runasoriginaluser; Check: RelaunchRequested

[Code]
const
  EnvironmentKey = 'Environment';

{ Whether the update asked for Vireo to be started again. }
function RelaunchRequested: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

{ Whether the folder is one of the entries of the PATH, whatever the case or a trailing slash. }
function PathHolds(Paths, Folder: string): Boolean;
begin
  Result := Pos(';' + Lowercase(Folder) + ';', ';' + Lowercase(Paths) + ';') > 0;
end;

procedure AddToPath(Folder: string);
var
  Paths: string;
begin
  if not RegQueryStringValue(HKCU, EnvironmentKey, 'Path', Paths) then
    Paths := '';
  if PathHolds(Paths, Folder) then
    Exit;
  if (Paths <> '') and (Paths[Length(Paths)] <> ';') then
    Paths := Paths + ';';
  RegWriteExpandStringValue(HKCU, EnvironmentKey, 'Path', Paths + Folder);
end;

procedure RemoveFromPath(Folder: string);
var
  Paths, Kept, Entry: string;
  At: Integer;
begin
  if not RegQueryStringValue(HKCU, EnvironmentKey, 'Path', Paths) then
    Exit;
  Kept := '';
  while Paths <> '' do
  begin
    At := Pos(';', Paths);
    if At = 0 then
    begin
      Entry := Paths;
      Paths := '';
    end
    else
    begin
      Entry := Copy(Paths, 1, At - 1);
      Delete(Paths, 1, At);
    end;
    if (Entry <> '') and (CompareText(Entry, Folder) <> 0) then
    begin
      if Kept <> '' then
        Kept := Kept + ';';
      Kept := Kept + Entry;
    end;
  end;
  RegWriteExpandStringValue(HKCU, EnvironmentKey, 'Path', Kept);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddToPath(ExpandConstant('{app}\bin'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath(ExpandConstant('{app}\bin'));
end;
