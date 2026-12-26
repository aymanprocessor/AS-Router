; Builds the setup of AS Router with Inno Setup 6:
;   ISCC scripts\setup.iss /DProgram=C:\path\as-router.exe /OC:\output
#ifndef Program
  #define Program "..\target\release\as-router.exe"
#endif
#define Version GetStringFileInfo(Program, "FileVersion")

[Setup]
; Windows finds the installed program by this id, and so does src/installed.rs. Never change it.
AppId={{EF3663D1-F9B7-4E2D-A1DE-810A78E5DE73}
AppName=AS Router
AppVersion={#Version}
AppVerName=AS Router {#Version}
AppPublisher=Ayman Saad
AppPublisherURL=https://github.com/aymanprocessor/AS-Router
VersionInfoVersion={#Version}
; Only for this user, because the program replaces its own file when it updates.
PrivilegesRequired=lowest
DefaultDirName={autopf}\AS Router
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
WizardStyle=modern dynamic
WizardSmallImageFile=..\assets\icon.png
WizardImageFile=..\assets\setup.png
; Without these, the dark wizard shows the pictures of Inno Setup.
WizardSmallImageFileDynamicDark=..\assets\icon.png
WizardImageFileDynamicDark=..\assets\setup.png
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\as-router.exe
UninstallDisplayName=AS Router
OutputBaseFilename=AS-Router-Setup
SolidCompression=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ar"; MessagesFile: "compiler:Languages\Arabic.isl"

[Messages]
; The longer text of Inno Setup breaks a word in two.
ar.FinishedLabel=تم تثبيت [name] على جهازك.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
; An older setup does not replace a program that has updated itself.
Source: "{#Program}"; DestDir: "{app}"; DestName: "as-router.exe"; Flags: replacesameversion

[Icons]
Name: "{autoprograms}\AS Router"; Filename: "{app}\as-router.exe"
Name: "{autodesktop}\AS Router"; Filename: "{app}\as-router.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\as-router.exe"; Description: "{cm:LaunchProgram,AS Router}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; From the updates of the program.
Type: files; Name: "{app}\as-router.old.exe"
Type: files; Name: "{app}\as-router.new"
