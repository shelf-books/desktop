# Shelf for desktop

[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/18869/badge)](https://www.bestpractices.dev/projects/18869)

A fast, native book app for Windows, Linux and macOS. No account, no ads, no tracking.

> [!NOTE]
> Shelf for desktop is a prototype with invented books. There is nothing to download yet. To read on your
> phone today, use [Shelf for Android](https://github.com/shelf-books/android).

## What it will do

- **Read**: open a book and start reading, without setting anything up first.
- **Manage**: sort, complete and correct whole collections, like a librarian.
- **Sync**: keep books and reading progress the same as in Shelf for Android.

It is designed for large screens, keyboard and mouse, and shares no code or layout with
the Android app. Only the sync protocol will be common to both.

## Platforms

One program in Rust for all systems, built to start and respond without noticeable delay.

| System | Planned packages | Tested |
|---|---|---|
| Linux | Flatpak, AppImage, Snap, deb, rpm, Arch package, plain archive | By us and on GitHub |
| Windows | Installer and portable program | By us and on GitHub |
| macOS | Disk image | Only on GitHub, we have no Mac |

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
