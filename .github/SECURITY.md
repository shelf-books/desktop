# Security Policy

## Supported versions

There is no release yet. Until then, only the latest `main` is supported.

## Reporting a vulnerability

Report privately through [GitHub Security
Advisories](https://github.com/shelf-books/desktop/security/advisories/new). Please do not
open a public issue.

Include the commit, your system, steps to reproduce and the impact you see. Expect a first
reply within seven days and a fix or a plan before any public disclosure.

## Rules for the app

The app is not written yet. These rules apply to its code from the first line, and a pull
request that breaks one is not merged:

| From outside | What could go wrong | Rule |
|---|---|---|
| Books, comics and covers | A crafted file runs code, fills the memory or reads other files | Parsers in memory-safe Rust with size limits, fuzzed on every change. Scripts in books never run |
| Archives | Files are written outside their directory | Paths from an archive are never used as paths on the disk |
| Sync | Someone reads or changes a library | Only paired devices, always encrypted, with established protocols and no cryptography of our own |
| Internet | Reading habits leak | HTTPS only, and only for features the user asked for. No tracking |
| Pull requests | A workflow leaks a token or publishes a release | Workflows can only read the repository and have no secrets. Actions are pinned to a commit |

CodeQL and Semgrep check every change, and Dependabot reports vulnerable dependencies.

## Verify a release

There is nothing to verify yet. Releases will be built by GitHub from a signed tag that
nobody can move, and carry a signed proof of that.

## Known limits

- The folder that a computer shares with Shelf for Android is not encrypted. Whoever can read
  it sees books, notes and reading days. Names of people you lend to are only in it if the
  phone wrote them.
- Nobody on the team has a Mac. macOS is only tested automatically on GitHub.
