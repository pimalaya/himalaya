# Contributing guide

Thank you for investing your time in contributing to Himalaya.

Whether you are a human or an AI agent, read these in order before touching the code:

1. the [Pimalaya README](https://github.com/pimalaya) for what the project is and how its repositories stack;
2. the [Pimalaya CONTRIBUTING](https://github.com/pimalaya/.github/blob/master/CONTRIBUTING.md) guide, which chains to the shared architecture and guidelines;
3. the inline header documentation, starting with src/lib.rs: it is the architecture document of this crate;
4. the cairn/ folder, which follows [Cairn](https://github.com/pimalaya/cairn): spec/ is current truth, changes/ holds in-flight proposals (landed ones move to changes/archive/), and log/ is the dated history; `sh cairn/verify.sh` checks the structure.

Everything below documents only what differs from the Pimalaya standards.

## Where changes belong

Himalaya is the CLI front-end of the Pimalaya email stack, a thin shell driving the sans-I/O io- libraries. Triage before patching, since protocol and storage fixes usually belong upstream:

- IMAP, JMAP, Gmail, Microsoft Graph and SMTP wire semantics belong in [io-imap](https://github.com/pimalaya/io-imap), [io-jmap](https://github.com/pimalaya/io-jmap), [io-gmail](https://github.com/pimalaya/io-gmail), [io-msgraph](https://github.com/pimalaya/io-msgraph) and [io-smtp](https://github.com/pimalaya/io-smtp);
- local storage semantics belong in [io-maildir](https://github.com/pimalaya/io-maildir) and [io-mbox](https://github.com/pimalaya/io-mbox);
- the commands, rendering, composition and the shared cross-protocol surface live here.

The clap, printer, plain text layout (columns and fields), prompt, first-run welcome, REPL loop and MCP protocol come from [pimalaya/cli](https://github.com/pimalaya/cli), the TOML loader, account resolution and secret resolution from [pimalaya/config](https://github.com/pimalaya/config), the modules performing the I/O (network with its TLS and proxy, files, programs, clock) from the std host crate of each domain ([pimalaya/io-net-std](https://github.com/pimalaya/io-net-std) and its siblings io-fs-std, io-env-std, io-process-std, io-random-std and io-time-std), the SASL mechanisms from [pimalaya/io-sasl](https://github.com/pimalaya/io-sasl), and MIME composition from [pimalaya/mml](https://github.com/pimalaya/mml). The src/lib.rs header maps each backend to its crate.

## Feature matrix

Himalaya is a binary, not a layered library, so it has no coroutine/client split. Its cargo features gate the backends (`imap`, `smtp`, `jmap`, `gmail`, `msgraph`, `maildir`, `mbox` and `pimdir`, all on by default), the ManageSieve service protocol (`sieve`, on by default), the bundled SQLite (`vendored`), and the TLS provider (`rustls-ring` default, `rustls-aws`, `native-tls`). The network host (io-net-std and what only the network backends use) comes with the network backends alone: code needing it is gated on the `network` cfg build.rs sets, and a build of local backends with no TLS provider compiles none of it. Build a reduced set to check the feature gates still hold when touching them:

```sh
cargo build --no-default-features --features imap,smtp,rustls-ring
cargo build --no-default-features --features jmap,rustls-ring
cargo test --no-default-features --features sieve,rustls-ring
cargo build --no-default-features --features maildir
cargo tree -e normal --no-default-features --features maildir -i io-net-std
```

The last command must fail, io-net-std matching no package of that build.

## Dependencies

Cargo.toml patches the Pimalaya crates still ahead of their crates.io release to git. To build against a local checkout, swap the matching `.git` entry for `.path = "../<repo>"`. If cargo reports two versions of a crate, patch every Pimalaya crate that pulls it transitively so the graph converges on the local copies.

## Tests

Tests come on two levels (GUIDELINES tests-002, cairn/spec/packaging.md). Unit tests live in src/, in each file's test module, and touch no network: they test pure functions, and drive Himalaya's own coroutines (src/jmap/send.rs, src/sieve/deactivate.rs) by hand. Integration tests live in tests/ and run the built binary on local files, or against the test accounts in the live suites. Production code holds no test code, and a helper several test modules need is copied into each.

## Continuous integration

Every push runs the offline jobs of .github/workflows/tests.yml: the tests, and clippy over every feature set a packager may pick (the `features` job). The live suites (tests/google.rs, tests/microsoft.rs, tests/fastmail.rs, the `live` job), which reach the real providers and spend their quotas, run weekly on Mondays at 01:00 UTC and by hand, never on a push:

```sh
gh workflow run tests.yml
```

A release runs them by hand on the commit it tags, and tags it once they pass.
