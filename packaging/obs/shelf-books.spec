# Copyright the Shelf contributors
# SPDX-License-Identifier: MIT

# Packs the program that GitHub built from the signed tag.
%global debug_package %{nil}
%global __strip /bin/true

Name:           shelf-books
Version:        @VERSION@
Release:        0
Summary:        Keep a library of your books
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
A fast, native book app. Add books by dropping files, search while typing, and
sort them by shelves, lists and ratings. No account, no ads, no tracking.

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
