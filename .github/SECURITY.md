# Security Policy

## Supported versions

The newest release and the latest `main` are supported.

## Reporting a vulnerability

Report privately through [GitHub Security
Advisories](https://github.com/shelf-books/desktop/security/advisories/new). Please do not
open a public issue.

Include the version or commit, your system, steps to reproduce and the impact you see. Expect a first
reply within seven days and a fix or a plan before any public disclosure.

## Rules for the app

These rules apply to all code, and a pull request that breaks one is not merged:

| From outside | What could go wrong | Rule |
|---|---|---|
| Books, comics and covers | A crafted file runs code, fills the memory or reads other files | Parsers in memory-safe Rust with size limits, fuzzed on every change. Scripts in books never run, and nothing in a book loads from the internet |
| Archives | Files are written outside their directory | Paths from an archive are never used as paths on the disk |
| Sync | Someone reads or changes a library | Only paired devices, always encrypted, with established protocols and no cryptography of our own |
| Internet | Reading habits leak | Encrypted only, and only for features the user asked for. No tracking |
| Pull requests | A workflow leaks a token or publishes a release | Workflows can only read the repository and have no secrets. Only a release can write, and it waits for a maintainer. Actions are pinned to a commit |

CodeQL and Semgrep check every change, and Dependabot reports vulnerable dependencies.

## Verify a release

GitHub builds each release from a signed tag that nobody can move. It is published only after a maintainer approved it, and cannot be changed afterwards. Check
that a file comes from there with the [GitHub CLI](https://cli.github.com):

```sh
gh attestation verify FILE --repo shelf-books/desktop \
  --signer-workflow shelf-books/desktop/.github/workflows/release.yml
```

The Windows installer has no certificate of its own yet, so Windows warns about it.

## Known limits

- When a book is added, Shelf looks up its ISBN or its title and author on shlf.bid, and later
  the cover if the file has none. So shlf.bid could see which address asks for which books.
  On the command line, `import --offline` leaves out the first, but not the covers in the app.
  It also asks about each book that has a number there, for its series, tags, year and
  description, and again after three months. A switch in the settings turns all of this off,
  and the downloaded catalogue answers all but the covers itself.
- Paired devices find each other through [iroh](https://www.iroh.computer), the free public
  relays of n0 and our own, shlf.bid. A relay sees the network addresses and public keys of
  the devices and when they connect, and passes on encrypted data if no direct way exists. It
  never sees books, notes or names. In the local network, a computer announces its public key.
  None of this happens without a paired device or an open code.
- A paired device gets the whole library and can change it. A computer that joins another one
  adds its own library too. After a device is removed it gets nothing new, but keeps what it
  already has.
- The switch for looking up books does not turn off sync. Removing all devices does.
- The page "For you" asks shlf.bid about up to eight of the last liked books, each in a request
  of its own, unless the catalogue was downloaded. Ratings and notes are never sent.
- What is typed into the search of the catalogue also goes to shlf.bid, unless the whole
  catalogue was downloaded in the settings. Then only covers are still loaded from there. The
  search of the own library never leaves the computer.
- The folder that a computer shares with Shelf for Android is not encrypted. Whoever can read
  it sees books, notes and reading days. Names of people you lend to are only in it if the
  phone wrote them.
- Backups are not encrypted, and they still have what was removed from the library since. They
  have the names of people you lend to, but not the keys of the device.
- The library that draws PDFs unpacks compressed data without a limit, so a crafted PDF can
  fill the memory. Books of all other kinds have limits.
- Nobody on the team has a Mac, so Shelf is not tested on macOS.
