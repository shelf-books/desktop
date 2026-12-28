# Shelf for desktop

[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/18869/badge)](https://www.bestpractices.dev/projects/18869)

A fast, native book app for Windows and Linux. No account, no ads, no tracking.

<p align="center">
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/library_dark.webp"><img src=".github/assets/library_light.webp" width="100%" alt="All books as covers, with shelves and lists at the side"></picture>
</p>

<p align="center">
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/reader_dark.webp"><img src=".github/assets/reader_light.webp" width="49%" alt="An open book with two pages, a highlight and the table of contents"></picture>
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/book_dark.webp"><img src=".github/assets/book_light.webp" width="49%" alt="The page of one book with its rating, dates, tags, notes and review"></picture>
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/table_dark.webp"><img src=".github/assets/table_light.webp" width="49%" alt="The same books as a table with author, shelf, rating, lists and dates"></picture>
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/for_you_dark.webp"><img src=".github/assets/for_you_light.webp" width="49%" alt="Suggested books, each with the reason why"></picture>
</p>

## Install

| System | How |
|---|---|
| Windows | The installer or the portable program from the [newest release] |
| Any Linux | `sudo snap install shelf-books`, or the archive from the [newest release] |
| Arch | `shelf-books-bin` from the [AUR](https://aur.archlinux.org/packages/shelf-books-bin) |
| Debian, Ubuntu, Fedora, openSUSE | [Repository with updates][repository], or the package from the [newest release] |

There are packages for x64, and for Linux also for ARM. Windows warns about the installer,
because it has no certificate yet. [How to check a file](.github/SECURITY.md#verify-a-release).
On your phone, use [Shelf for Android](https://github.com/shelf-books/android).

[newest release]: https://github.com/shelf-books/desktop/releases/latest
[repository]: https://software.opensuse.org/download.html?project=home:tn3w:shelf-books&package=shelf-books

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

## License

[MIT](LICENSE)
