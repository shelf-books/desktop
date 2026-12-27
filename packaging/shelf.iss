; Copyright the Shelf contributors
; SPDX-License-Identifier: MIT

[Setup]
AppId={{7B0C6B0E-54A5-4F2C-9C40-3C8E4C9B7D15}
AppName=Shelf
AppVersion={#Version}
AppPublisher=The Shelf contributors
AppPublisherURL=https://shlf.bid
AppSupportURL=https://github.com/shelf-books/desktop/issues
VersionInfoVersion={#Version}
SourceDir=..
OutputDir=dist
OutputBaseFilename=shelf-books-{#Version}-windows-x64-setup
DefaultDirName={autopf}\Shelf
DisableProgramGroupPage=yes
; For one user, so nobody has to run it as administrator.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile=packaging\shelf.ico
UninstallDisplayIcon={app}\shelf-books.exe
WizardStyle=modern

[Languages]
Name: en; MessagesFile: compiler:Default.isl
Name: de; MessagesFile: compiler:Languages\German.isl

[Files]
Source: stage\*; DestDir: {app}

[Icons]
Name: {autoprograms}\Shelf; Filename: {app}\shelf-books.exe

[Run]
Filename: {app}\shelf-books.exe; Description: {cm:LaunchProgram,Shelf}; Flags: nowait postinstall skipifsilent
