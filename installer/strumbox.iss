; StrumBox Windows Installer Script (Inno Setup 6)
; Builds StrumBox-Setup.exe with Desktop/Start Menu shortcuts and .sb file association.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppId={{8E9B7D4C-4B27-4F8B-A1E3-6D93F2189B42}
AppName=StrumBox
AppVersion={#AppVersion}
AppVerName=StrumBox {#AppVersion}
AppPublisher=Paul Robin
AppPublisherURL=https://github.com/paulrobin/StrumBox
AppSupportURL=https://github.com/paulrobin/StrumBox/issues
DefaultDirName={autopf}\StrumBox
DefaultGroupName=StrumBox
DisableProgramGroupPage=yes
; Installs cleanly for the current user without requiring admin UAC, or all users if chosen
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=StrumBox-Setup
SetupIconFile=..\assets\strumbox.ico
UninstallDisplayIcon={app}\strumbox.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Shortcuts:"
Name: "associate_sb"; Description: "Open StrumBox Song (&.sb) files when double-clicked"; GroupDescription: "File associations:"

[Files]
Source: "..\target\release\strumbox.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\StrumBox"; Filename: "{app}\strumbox.exe"; IconFilename: "{app}\strumbox.exe"
Name: "{autodesktop}\StrumBox"; Filename: "{app}\strumbox.exe"; IconFilename: "{app}\strumbox.exe"; Tasks: desktopicon

[Registry]
; Associate .sb files with StrumBox (uses HKA so it works for both per-user and all-users installs)
Root: HKA; Subkey: "Software\Classes\.sb"; ValueType: string; ValueName: ""; ValueData: "StrumBoxSong"; Flags: uninsdeletevalue; Tasks: associate_sb
Root: HKA; Subkey: "Software\Classes\StrumBoxSong"; ValueType: string; ValueName: ""; ValueData: "StrumBox Song"; Flags: uninsdeletekey; Tasks: associate_sb
Root: HKA; Subkey: "Software\Classes\StrumBoxSong\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\strumbox.exe"",0"; Tasks: associate_sb
Root: HKA; Subkey: "Software\Classes\StrumBoxSong\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\strumbox.exe"" ""%1"""; Tasks: associate_sb

[Run]
Filename: "{app}\strumbox.exe"; Description: "Launch StrumBox"; Flags: nowait postinstall skipifsilent
