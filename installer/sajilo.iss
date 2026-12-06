#ifndef MyAppVersion
  #define MyAppVersion "0.1.1"
#endif

#ifndef MySourceDir
  #define MySourceDir "..\dist\windows"
#endif

[Setup]
AppId={{B6D9A5E2-4F8C-4D3A-9C1F-8E2A1B5C7D90}
AppName=Sajilo
AppVersion={#MyAppVersion}
AppVerName=Sajilo {#MyAppVersion}
AppPublisher=Suraj Adhikari
AppPublisherURL=https://github.com/SurajAdhikari01/sajilo-player
AppSupportURL=https://github.com/SurajAdhikari01/sajilo-player/issues
AppUpdatesURL=https://github.com/SurajAdhikari01/sajilo-player/releases
DefaultDirName={localappdata}\Programs\Sajilo
DefaultGroupName=Sajilo
PrivilegesRequired=lowest
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=Sajilo-Setup-{#MyAppVersion}
SetupIconFile=..\assets\sajilo.ico
UninstallDisplayIcon={app}\sajilo.exe
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#MySourceDir}\sajilo.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#MySourceDir}\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#MySourceDir}\mpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\LICENSE*"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\Sajilo\Sajilo"; Filename: "{app}\sajilo.exe"
Name: "{autodesktop}\Sajilo"; Filename: "{app}\sajilo.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\sajilo.exe"; Description: "{cm:LaunchProgram,Sajilo}"; Flags: nowait postinstall skipifsilent
