# Shelf for desktop

[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/18869/badge)](https://www.bestpractices.dev/projects/18869)

A fast, native book app for Windows, Linux and macOS. No account, no ads, no tracking.

<p align="center">
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/library_dark.webp"><img src=".github/assets/library_light.webp" width="100%" alt="All books as covers, with the details of the chosen one beside them"></picture>
</p>

<p align="center">
<picture><source media="(prefers-color-scheme: dark)" srcset=".github/assets/table_dark.webp"><img src=".github/assets/table_light.webp" width="100%" alt="The same books as a table with author, shelf and date"></picture>
</p>

> [!NOTE]
> Shelf for desktop is in development: it keeps a library and opens books, PDFs and
> comics, but there is nothing to download. To read on your phone today, use
> [Shelf for Android](https://github.com/shelf-books/android).

## What it will do

- **Read**: open a book and start reading, without setting anything up first.
- **Manage**: sort, complete and correct whole collections, like a librarian.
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

| System | Planned packages | Tested |
|---|---|---|
| Linux | Snap, Arch (AUR), deb, rpm, archive, each for x64 and ARM; openSUSE, Fedora, Debian and Ubuntu repositories | By us and on GitHub |
| Windows | Installer and portable program | By us and on GitHub |
| macOS | Disk image | No, we have no Mac |

## Contributing

Ideas are most useful now: tell us in the
[discussions](https://github.com/shelf-books/desktop/discussions) what you need from a book
app on your computer. Bugs go to the
[issues](https://github.com/shelf-books/desktop/issues), and
[CONTRIBUTING.md](.github/CONTRIBUTING.md) explains how to change the code. Report security
problems [privately](.github/SECURITY.md). What changed is in the
[changelog](.github/CHANGELOG.md).

## License

[MIT](LICENSE)
