; Copyright the Shelf contributors
; SPDX-License-Identifier: MIT

[Setup]
AppId={{7B0C6B0E-54A5-4F2C-9C40-3C8E4C9B7D15}
AppName=Shelf
AppVersion={#Version}
AppPublisher=The Shelf contributors
AppPublisherURL=https://shlf.bid
AppSupportURL=https://github.com/shelf-books/desktop/issues
AppUpdatesURL=https://github.com/shelf-books/desktop/releases
AppComments=Read and manage your books
VersionInfoVersion={#Version}
VersionInfoDescription=Shelf Setup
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
; The system then offers Shelf below "Open with", but the user chooses the program.
ChangesAssociations=yes
SetupIconFile=packaging\shelf.ico
UninstallDisplayIcon={app}\shelf-books.exe
WizardStyle=modern

[Languages]
Name: en; MessagesFile: compiler:Default.isl
Name: de; MessagesFile: compiler:Languages\German.isl

[Files]
Source: stage\*; DestDir: {app}

[Icons]
Name: {autoprograms}\Shelf; Filename: {app}\shelf-books.exe; Comment: Read and manage your books

[Registry]
Root: HKA; Subkey: Software\Classes\Shelf.Book; ValueType: string; ValueData: Shelf; Flags: uninsdeletekey
Root: HKA; Subkey: Software\Classes\Shelf.Book\DefaultIcon; ValueType: string; ValueData: {app}\shelf-books.exe
Root: HKA; Subkey: Software\Classes\Shelf.Book\shell\open\command; ValueType: string; ValueData: """{app}\shelf-books.exe"" ""%1"""
Root: HKA; Subkey: Software\Classes\.epub\OpenWithProgids; ValueType: string; ValueName: Shelf.Book; Flags: uninsdeletevalue
Root: HKA; Subkey: Software\Classes\.fb2\OpenWithProgids; ValueType: string; ValueName: Shelf.Book; Flags: uninsdeletevalue
Root: HKA; Subkey: Software\Classes\.mobi\OpenWithProgids; ValueType: string; ValueName: Shelf.Book; Flags: uninsdeletevalue
Root: HKA; Subkey: Software\Classes\.azw3\OpenWithProgids; ValueType: string; ValueName: Shelf.Book; Flags: uninsdeletevalue
Root: HKA; Subkey: Software\Classes\.pdf\OpenWithProgids; ValueType: string; ValueName: Shelf.Book; Flags: uninsdeletevalue
Root: HKA; Subkey: Software\Classes\.cbz\OpenWithProgids; ValueType: string; ValueName: Shelf.Book; Flags: uninsdeletevalue

[Run]
Filename: {app}\shelf-books.exe; Description: {cm:LaunchProgram,Shelf}; Flags: nowait postinstall skipifsilent
