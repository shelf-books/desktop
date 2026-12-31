<h1 align="center">
<img src="packaging/bid.shlf.Shelf.svg" width="56" align="absmiddle" alt=""> Shelf for desktop
</h1>

<p align="center">
<b>A fast, native book app for Windows and Linux.</b><br>
No account, no ads, no tracking · <a href="https://shlf.bid">shlf.bid</a>
</p>

<p align="center">
<a href="https://github.com/shelf-books/desktop/releases/latest"><img src="https://img.shields.io/github/v/release/shelf-books/desktop?style=flat-square&labelColor=3a2a22&label=version&color=a34a28" alt="Latest version"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-5c6636?style=flat-square&labelColor=3a2a22" alt="MIT license"></a>
<a href="https://github.com/shelf-books/desktop/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/shelf-books/desktop/ci.yml?style=flat-square&labelColor=3a2a22&branch=main&label=CI&color=55359c" alt="CI status"></a>
<a href="https://www.bestpractices.dev/projects/18869"><img src="https://img.shields.io/cii/level/18869?style=flat-square&labelColor=3a2a22&label=best%20practices&color=8a3b5c" alt="OpenSSF Best Practices"></a>
</p>

<p align="center">
<a href="https://github.com/shelf-books/desktop/releases/latest/download/shelf-books-windows-x64-setup.exe"><img src=".github/assets/get_windows.png" height="60" alt="Download for Windows"></a>
<a href="https://snapcraft.io/shelf-books"><img src=".github/assets/get_snap.png" height="60" alt="Get it from the Snap Store"></a>
<a href="https://aur.archlinux.org/packages/shelf-books-bin"><img src=".github/assets/get_arch.png" height="60" alt="Get it on the AUR for Arch Linux"></a>
<a href="https://github.com/shelf-books/desktop/releases/latest/download/shelf-books-linux-x64.deb"><img src=".github/assets/get_debian.png" height="60" alt="Download for Debian and Ubuntu"></a>
<a href="https://github.com/shelf-books/desktop/releases/latest/download/shelf-books-linux-x64.rpm"><img src=".github/assets/get_fedora.png" height="60" alt="Download for Fedora and openSUSE"></a>
</p>

<p align="center">
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/library_dark.webp"><img src=".github/assets/library_light.webp" width="100%" alt="All books as covers, with shelves and lists at the side"></picture>
</p>

<p align="center">
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/reader_dark.webp"><img src=".github/assets/reader_light.webp" width="49%" alt="An open book with two pages, a highlight and the table of contents"></picture>
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/book_dark.webp"><img src=".github/assets/book_light.webp" width="49%" alt="The page of one book with its rating, dates, tags, notes and review"></picture>
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/table_dark.webp"><img src=".github/assets/table_light.webp" width="49%" alt="The same books as a table with author, shelf, rating, lists and dates"></picture>
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/for_you_dark.webp"><img src=".github/assets/for_you_light.webp" width="49%" alt="Suggested books, each with the reason why"></picture>
</p>

<p align="center">
<a href="https://youtu.be/cauYA8Vbj8k"><img src=".github/assets/video.webp" width="100%" alt="Watch Shelf in a video of 73 seconds"></a>
</p>

## Install

The buttons above lead to the newest version. With these commands, Shelf also gets
updates.

**Any Linux with Snap**

```sh
sudo snap install shelf-books
```

**Arch**, with an AUR helper like `yay`:

```sh
yay -S shelf-books-bin
```

Without one, repeat this for each update:

```sh
sudo pacman -S --needed base-devel git
git clone https://aur.archlinux.org/shelf-books-bin.git
cd shelf-books-bin && makepkg -si
```

**Debian 12 and 13, Ubuntu 24.04, 26.04 and 26.10**

```sh
system=$(. /etc/os-release; echo "$ID"_"$VERSION_ID" | sed 's/^u/xU/; s/^d/D/')
packages=https://download.opensuse.org/repositories/home:/tn3w:/shelf-books/$system
sudo wget -O /etc/apt/keyrings/shelf-books.asc $packages/Release.key
echo "deb [signed-by=/etc/apt/keyrings/shelf-books.asc] $packages/ /" |
  sudo tee /etc/apt/sources.list.d/shelf-books.list
sudo apt update && sudo apt install shelf-books
```

**Fedora 43 and newer**

```sh
packages=https://download.opensuse.org/repositories/home:/tn3w:/shelf-books
sudo dnf config-manager addrepo \
  --from-repofile=$packages/Fedora_$(rpm -E %fedora)/home:tn3w:shelf-books.repo
sudo dnf install shelf-books
```

**openSUSE Tumbleweed**. For Leap, write `openSUSE_Leap_16.0` or `openSUSE_Leap_16.1`:

```sh
packages=https://download.opensuse.org/repositories/home:/tn3w:/shelf-books
sudo zypper addrepo $packages/openSUSE_Tumbleweed/home:tn3w:shelf-books.repo
sudo zypper install shelf-books
```

**Something else**: the [newest release](https://github.com/shelf-books/desktop/releases/latest) also has a portable program for
Windows, an archive for any Linux, and packages for ARM.

The installer for Windows has no certificate yet, so Edge holds it back. In the list of
downloads, choose "…" beside it and "Keep", then "Keep anyway" behind the arrow of the button
"Delete". If Windows itself warns, choose "More info" and "Run anyway".
[How to check a file](.github/SECURITY.md#verify-a-release).

On your phone, use [Shelf for Android](https://github.com/shelf-books/android).

## What it does

- **Read**: open EPUB, FB2, MOBI, AZW3, DOCX, HTML, text, PDF and CBZ, mark passages and
  write notes.
- **Manage**: sort, complete and correct whole collections, like a librarian. Bring yours
  along from Calibre, Goodreads or StoryGraph.
- **Discover**: search millions of books of [shlf.bid](https://shlf.bid), also without
  internet once the catalogue is downloaded.
- **Sync**: keep books, notes and reading progress the same on paired devices, live and
  without an account.

It is designed for large screens, keyboard and mouse, and shares no code or layout with
the Android app. Only the [sync](crates/sync) is common to both.

## Sync

In the settings, "Pair a device" shows a code for one device, and nothing is shared until you
allow it. Type the code on your other computer, and both have the books of both. Shelf for
Android will scan it with one of its next versions.

Your devices connect directly and always encrypted. To find each other they use
[iroh](https://www.iroh.computer), the free public relays of its makers, n0, and our own,
shlf.bid. If no direct way exists, a relay passes on the encrypted data. It sees network
addresses, never your books. Without a paired device or an open code, none of this runs.

## Command line

The same program also works without its window, even while the app is open:

```sh
shelf-books import ~/Books goodreads.csv  # books, folders, a Calibre folder or CSV
shelf-books export books.csv              # or books.json, or - for JSON to a pipe
shelf-books check                         # find missing, changed and broken files
```

`import --offline` does not look books up on [shlf.bid](https://shlf.bid). The exit code is
not 0 if something went wrong. `shelf-books --help` shows the rest.

## Platforms

One program in Rust for all systems, built to start and respond without noticeable delay.

| System | Tested |
|---|---|
| Linux | By us and on GitHub |
| Windows | On GitHub |
| macOS | No, we have no Mac, so there is no package |

## Contributing

Tell us in the
[discussions](https://github.com/shelf-books/desktop/discussions) what you need from a book
app on your computer. Bugs go to the
[issues](https://github.com/shelf-books/desktop/issues), and
[CONTRIBUTING.md](.github/CONTRIBUTING.md) explains how to change the code. Report security
problems [privately](.github/SECURITY.md). What changed is in the
[changelog](.github/CHANGELOG.md).

The code is mirrored daily on [Codeberg](https://codeberg.org/shelf-books/desktop).

## License

[MIT](LICENSE)

The catalogue is made from the data of these sources. All records were converted and
merged.

<sub>
<a href="https://openlibrary.org">Open Library</a> (CC0) ·
<a href="https://www.wikidata.org">Wikidata</a> (CC0) ·
<a href="https://www.gutenberg.org">Project Gutenberg</a> (public domain) ·
<a href="https://data.dnb.de/opendata/">DNB</a> Germany (CC0) ·
<a href="https://data.digar.ee/">ERB</a> Estonia (CC0) ·
<a href="https://www.bnf.fr/fr/les-donnees-de-la-bnf">BnF</a> France (Licence Ouverte) ·
<a href="https://libris.kb.se/">LIBRIS</a> Sweden (CC0) ·
<a href="https://data.bn.org.pl/">BN</a> Poland (CC0) ·
<a href="https://aleph.nkp.cz/data/">NKP and the Czech union catalogue</a> (CC0) ·
<a href="https://lod.nl.go.kr/">NLK</a> Korea (KOGL type 1) ·
<a href="https://data.nationallibrary.fi/">Fennica</a> Finland (CC0) ·
<a href="https://bl.iro.bl.uk/server/api/core/items/d194ffaf-4d53-4313-b6f2-25a97f92e99f">BNB</a> UK (CC0) ·
<a href="https://www.bne.es/es/catalogos/datos-enlazados">BNE</a> Spain (CC0) ·
<a href="https://ci.nii.ac.jp/books/">CiNii Books</a> Japan, NACSIS-CAT, National Institute
of Informatics (<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://ndlsearch.ndl.go.jp/">NDL</a> Japan
(<a href="https://www.ndl.go.jp/en/use/open_data/">NDL Public Data License 1.0</a>) ·
<a href="https://dati.lnb.lv/">LNB</a> Latvia (CC0) ·
<a href="https://opendata.bnportugal.gov.pt/">BNP</a> Portugal (CC0) ·
<a href="https://www.loc.gov/cds/products/MDSConnect-books_all.html">Library of Congress</a>
(public domain) ·
<a href="https://data.gov.tw/dataset/6730">NCL</a> Taiwan
(<a href="https://data.gov.tw/license">Open Government Data License 1.0</a>) ·
<a href="https://data.bibliotheken.nl/id/dataset/nbt">KB</a> Netherlands
(<a href="https://opendatacommons.org/licenses/by/1-0/">ODC-By 1.0</a>) ·
<a href="https://www.donneesquebec.ca/recherche/dataset/documents_publies_quebec">BAnQ</a> Quebec
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://data.norge.no/en/datasets/d1da7028-d509-3478-86ad-ea65b2089993">Nasjonalbiblioteket</a>
Norway via Sikt (<a href="https://data.norge.no/nlod/en/2.0">NLOD 2.0</a>) ·
<a href="https://labs.onb.ac.at/en/dataset/catalogue/">ÖNB Labs / Österreichische Nationalbibliothek</a> (CC0) ·
<a href="https://www.bib-bvb.de/web/b3kat/open-data">B3Kat</a> Germany (CC0) ·
<a href="https://wiki.k10plus.de/display/K10PLUS/Open+Data">K10plus</a> Germany (CC0) ·
<a href="https://opendata.swiss/en/dataset/swiss-book-2001">Swiss Book (Swiss National Library)</a>
(<a href="https://www.nb.admin.ch/de/open-data-policy-de">open use</a>) ·
<a href="https://mnm.hu">Hungarian National Museum library</a> (CC0) ·
<a href="https://lobid.org/resources">hbz (lobid)</a> (CC0) ·
<a href="https://library.harvard.edu/services-tools/harvard-library-apis-datasets">Harvard Library</a> (CC0) ·
<a href="https://metadata.library.yale.edu/">Yale University Library</a>
(CC0, WorldCat records of OCLC: <a href="https://opendatacommons.org/licenses/by/1-0/">ODC-By 1.0</a>) ·
<a href="https://lito.cul.columbia.edu/extracts/ColumbiaLibraryCatalog/">Columbia University Libraries</a> (CC0) ·
<a href="https://library.princeton.edu">Princeton University Library</a> (CC0) ·
<a href="https://www.lib.umich.edu">University of Michigan Library</a> (CC0) ·
<a href="https://www.hathitrust.org/">HathiTrust</a> (CC0 for its own records) ·
<a href="https://data.seattle.gov">Seattle Public Library</a> (public domain) ·
<a href="https://www.doabooks.org">DOAB open access books</a> (CC0) ·
<a href="https://inventaire.io/">Inventaire</a> (CC0) ·
<a href="https://dados.ufg.br/dataset/8b2fe084-c02d-4af2-8ae8-a65eafb83b29">Universidade Federal de Goiás</a>
(<a href="https://opendefinition.org/licenses/cc-by/">CC BY</a>) ·
<a href="https://data.gov.tw/dataset/7502">National Central Library and union catalogue Taiwan</a>
(<a href="https://data.gov.tw/license">Open Government Data License 1.0</a>) ·
<a href="https://e-isbn.pl">Polish ISBN agency (e-ISBN)</a> (open data, dane.gov.pl) ·
<a href="https://dati.comune.roma.it/catalog/dataset/d879">Biblioteche di Roma (Roma Capitale)</a>
(<a href="https://opendefinition.org/licenses/cc-by/">CC BY</a>) ·
<a href="https://data.gov.gr/dataset/books-eudoxus">Eudoxus university textbooks (ΕΔΥΤΕ)</a>
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://data.gov.gr/dataset/katalogos-tekmirion-dramalibrary">Drama Public Library</a>
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://data.gov.gr/dataset/katalogos-tekmirion-vivliothikis">Kilkis Public Library</a>
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://data.gov.gr/dataset/vivliografikos-katalogos-dimosias-kentrikis-vivliothikis-pyrgoy">Pyrgos Public Library</a>
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://data.gov.gr/dataset/katalogos-tekmirion-dimosias-roymaneioy-vivliothikis-molaon">Molaoi Public Library</a>
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://data.gov.gr/dataset/katalogos-tekmirion-dimosias-vivliothikis-areopolis">Areopoli Public Library</a>
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://datos.madrid.es/dataset/300493-0-biblioteca-especializada-catalog">Special libraries of Madrid (Ayuntamiento de Madrid)</a>
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://analisi.transparenciacatalunya.cat/d/38wg-dg8h">Generalitat de Catalunya. Entitat
Autònoma del Diari Oficial i de Publicacions</a>, with its
<a href="https://analisi.transparenciacatalunya.cat/d/tajd-qtp8">free publications</a>,
data last updated on 1 and 2 December 2026
(<a href="https://administraciodigital.gencat.cat/ca/dades/dades-obertes/informacio-practica/llicencies/">Llicència
oberta d'ús d'informació - Catalunya</a>) ·
<a href="https://data.gov.lv/dati/dataset/vienota-biblioteku-kopkataloga-atvertie-bibliografiskie-dati">Latvian
union catalogue</a>, Kultūras informācijas sistēmu centrs (CC0) ·
<a href="https://www.dati.gov.it/node/view-dataset/dataset?id=be683951-d9ba-4420-9d28-2d890d745e8b">Libraries
of Piedmont (Polo SBN TO0)</a>, Regione Piemonte
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://data.gov.hk/en-data/dataset/hk-lcsd-lib-lib-bro">A Catalogue of Books
Printed in Hong Kong</a>, Hong Kong Public Libraries, owned by the Government of the Hong
Kong Special Administrative Region, from DATA.GOV.HK
(<a href="https://data.gov.hk/en/terms-and-conditions">terms of use</a>) ·
<a href="https://donnees.montreal.ca/dataset/catalogue-bibliotheques">Bibliothèques
de Montréal</a>, Ville de Montréal
(<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>) ·
<a href="https://www.crossref.org/documentation/retrieve-metadata/">Crossref</a> books with a DOI
(facts, no rights claimed) ·
<a href="https://www.kiwi.fi/spaces/Datacatalog/pages/86977151/Melinda">Melinda</a>,
union catalogue of Finland, National Library of Finland (CC0).
</sub>
