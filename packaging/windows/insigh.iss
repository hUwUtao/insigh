; Insigh Windows Installer (Inno Setup)
; Installs CLAP and VST3 plugins into standard system plugin directories.

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

[Setup]
AppId={{8D6B2A4E-4B8F-4C2E-9F53-7A4E1E9D6B01}
AppName=Insigh
AppVersion={#MyAppVersion}
AppPublisher=Pieworks
AppPublisherURL=https://github.com/hUwUtao/insigh
AppSupportURL=https://github.com/hUwUtao/insigh/issues
DefaultDirName={commoncf64}\Pieworks\Insigh
DisableProgramGroupPage=yes
DisableDirPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
OutputDir=..\..\dist
OutputBaseFilename=insigh-{#MyAppVersion}-windows-x86_64-setup
PrivilegesRequired=admin

[Types]
Name: "full"; Description: "Full installation (CLAP + VST3)"
Name: "custom"; Description: "Custom installation"; Flags: iscustom

[Components]
Name: "clap"; Description: "CLAP Plugin (Common Files\CLAP)"; Types: full custom
Name: "vst3"; Description: "VST3 Plugin (Common Files\VST3)"; Types: full custom

[Files]
Source: "..\..\dist\insigh-windows-x86_64\Insigh.clap"; DestDir: "{commoncf64}\CLAP"; Components: clap; Flags: ignoreversion
Source: "..\..\dist\insigh-windows-x86_64\Insigh.vst3\*"; DestDir: "{commoncf64}\VST3\Insigh.vst3"; Components: vst3; Flags: ignoreversion recursesubdirs createallsubdirs
