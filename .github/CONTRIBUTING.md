# Contributing

The app is in development, so ideas help most right now.

| You want to | Go to |
|---|---|
| Share an idea or ask a question | [Discussions](https://github.com/shelf-books/desktop/discussions) |
| Report a bug | [Issues](https://github.com/shelf-books/desktop/issues) |
| Report a security problem | [SECURITY.md](SECURITY.md) |
| Correct a book | [shlf.bid/edit](https://shlf.bid/edit), no account needed |
| Change the code | [Setup](#setup), then [Workflow](#workflow) |

## Who decides

[tn3w](https://github.com/tn3w) maintains the app alone: reviews and merges changes, makes
the releases and answers security reports. Decisions are made in the open, in issues,
discussions and pull requests, and anyone can argue for a different one there.
Contributors write code and report bugs; that needs no special access. Everyone follows
the [Code of Conduct](CODE_OF_CONDUCT.md).

## Setup

You need the current stable [Rust](https://rustup.rs) on Windows, Linux or macOS.
Debian and Ubuntu also need `libfontconfig-dev` and `libxkbcommon-x11-dev`.

```sh
cargo run --locked
```

## Workflow

1. Open a discussion or an issue first, so we can agree on the change.
2. Fork and branch off `main`. One topic per pull request.
3. Make the change. Every bug fix and every major new feature needs automated tests.
4. Run the checks. Warnings fail them:

   ```sh
   cargo fmt --all --check
   cargo clippy --locked --all-targets -- -D warnings
   cargo test --locked
   ```

5. Update the README if behaviour changed, and [CHANGELOG.md](CHANGELOG.md) if users
   notice it.
6. Open the pull request. Say what changed, how you tested it and on which system.

### Review

Pull requests from contributors are read line by line before they are merged. A change is
accepted when:

- it fits the project, covers one topic and is no larger than needed
- it follows the [security rules](SECURITY.md#rules-for-the-app)
- it works on Windows, Linux and macOS, and does not make the app slower
- new dependencies and workflow changes have a reason
- its tests fail without the change and pass with it
- all checks on GitHub pass

## Releases

Versions follow [Semantic Versioning](https://semver.org). The maintainer raises the
version in `Cargo.toml`, renames the section *Unreleased* of the [changelog](CHANGELOG.md)
to that version and pushes a signed tag such as `v0.1.0`.

## Style

- `rustfmt` formats the code and Clippy checks it.
- Follow the surrounding code. Less code beats more code.
- Self-documenting names, early returns, shallow nesting, at most 90 characters per line.
- No comments that repeat the code.
- Every source file starts with the copyright and license lines the others have.

## License

The code is under the [MIT license](../LICENSE), and so is what you contribute.
