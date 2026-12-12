; Inno Setup script — Installateur .exe Windows pour FluxPlay 0.4.0
; Compilation : iscc packaging/fluxplay.iss (sur runner Windows, Inno Setup 6)

#define MyAppName "FluxPlay"
#define MyAppPublisher "FluxPlay"
#define MyAppURL "https://github.com/LTechnologies0/fluxplay"
#define MyAppVersion "0.4.0"
#define MyAppExeName "fluxplay.exe"

[Setup]
AppId={{7C9A1B2D-3E4F-5A6B-7C8D-9E0F1A2B3C4D}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={pf}\FluxPlay
DefaultGroupName=FluxPlay
AllowNoIcons=yes
LicenseFile=
OutputDir=dist
OutputBaseFilename=fluxplay-windows-x86_64-setup-0.4.0
SetupIconFile=crates\fluxplay\assets\fluxplay.ico
Compression=lzma
SolidCompression=yes
PrivilegesRequired=admin
ArchitecturesInstallIn64BitMode=x64
ArchitecturesAllowed=x64

[Languages]
Name: "french"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "dist\fluxplay-windows-x86_64\fluxplay.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "dist\fluxplay-windows-x86_64\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "crates\fluxplay\assets\fluxplay.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\FluxPlay"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\{cm:UninstallProgram,FluxPlay}"; Filename: "{uninstallexe}"
Name: "{desktop}\FluxPlay"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,FluxPlay}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\libmpv-2.dll"
