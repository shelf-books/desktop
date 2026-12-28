# Copyright the Shelf contributors
# SPDX-License-Identifier: MIT

# Packs the program that GitHub built from the signed tag.
%global debug_package %{nil}
%global __strip /bin/true

Name:           shelf-books
Version:        @VERSION@
Release:        0
Summary:        Read and manage your books
License:        MIT
URL:            https://shlf.bid
Source0:        shelf-books-%{version}-linux-x64.tar.gz
ExclusiveArch:  x86_64
# The program looks for these only while it runs.
Requires:       libEGL.so.1()(64bit)
Requires:       libvulkan.so.1()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       libwayland-egl.so.1()(64bit)

%description
Shelf keeps all your books in one place, opens them, and helps you find the
next one. It stays fast with a hundred thousand books and needs no account.
There are no ads and no tracking.

- Reads EPUB, FB2, MOBI, AZW3, DOCX, HTML, text, PDF and CBZ
- Highlights with notes, bookmarks, and pages the way you like them
- Shelves, lists, series, tags and ratings, and changes to many books at once
- Searches saved as lists that fill themselves
- Millions of books of shlf.bid to search, also offline once downloaded
- Suggestions that say why, chosen on your computer
- Encrypted sync between paired devices
- Import from Calibre, Goodreads and StoryGraph

%prep
%setup -q -n shelf-books-%{version}-linux-x64

%build

%install
mkdir -p %{buildroot}%{_prefix}
cp -a bin share %{buildroot}%{_prefix}

%files
%{_bindir}/shelf-books
%{_datadir}/applications/bid.shlf.Shelf.desktop
%{_datadir}/licenses/shelf-books
%{_datadir}/metainfo/bid.shlf.Shelf.metainfo.xml
%dir %{_datadir}/icons/hicolor
%dir %{_datadir}/icons/hicolor/scalable
%dir %{_datadir}/icons/hicolor/scalable/apps
%{_datadir}/icons/hicolor/scalable/apps/bid.shlf.Shelf.svg
%dir %{_datadir}/metainfo

%changelog
