---
cairn: log
change: the-tables-need-no-network
landed: 2026-12-14
---

# The tables need no network

The "Open" point of cairn/log/2026-12-14-a-local-build-opens-no-socket.md, closed. A build with no network backend loaded the `tls` and `proxy` tables of the account and of every backend block unread (serde's `IgnoredAny`), pimalaya-config modelling them only beside their projection onto io-net-std: a malformed table was accepted there and refused by a network build. pimalaya-config now models the tables in its `net` feature, with no network crate, and the projection in `net-std` (pimalaya-config cairn/log/2026-12-14-the-tables-need-no-network.md), so every build parses the same configuration again, and the local builds still compile no network host.

## What landed

- Cargo.toml: pimalaya-config takes `net` beside `toml` on its dependency line; the six network backend features turn on `pimalaya-config/net-std` where they turned on `net`. The lock records pimalaya-config by path while the config change is local (an untracked .cargo/config.toml).
- src/config.rs and src/config/*.rs: back to their shape before 257f8515 but for `App::local`: the `TlsConfig` and `ProxyConfig` aliases of `IgnoredAny` are gone, the blocks import pimalaya-config's types in every build, and `take_named_account` hands the account's tables to the backends in every build, the two inheritance tests running there too. `a_malformed_tls_or_proxy_table_is_refused_by_every_build` checks a certificate without its key, a misspelt `rustls` key, an unknown `proxy` key and an unknown provider are refused; against the pushed tree it fails on a `maildir` build, the table loading.
- src/net.rs: `profile_view` and `ProxyConfigError` come from `pimalaya_config::net::view`. build.rs: its header no longer ties the tables to the `network` cfg.
- .github/workflows/tests.yml: the `features` job fails when the `rustls-ring,maildir`, `rustls-ring,mbox`, `rustls-ring,pimdir` or `rustls-ring,maildir,mbox,pimdir` build has io-net-std, io-http, io-socks, rustls or native-tls among its normal dependencies (`cargo tree -e normal --prefix none`).
- cairn/spec/backends.md (the `tls` and `proxy` exception gone), cairn/spec/packaging.md (pimalaya-config's `net` in every build and `net-std` with the network backends, the tables read by a local build, the CI check), CHANGELOG.md (the unreleased local build entry: its tables read and refused as in any build).

A network build reads, refuses and connects as before. A local build refuses a malformed `tls` or `proxy` table as a network build does, as every build did before 257f8515.

## Checks

- Tests, before (the pushed tree 257f8515, `--locked`) and after: 940 passed where 939 did, 25 ignored, by default and with all features, the new test; with `rustls-ring,maildir` 343 where 340 did, and with `rustls-ring,maildir,mbox,pimdir` 577 where 574 did, the new test and the two inheritance tests, all in the library's unit binary, every other binary the same.
- Clippy with `-D warnings` and `--all-targets` clean on the eighteen sets of the `features` job, and with no feature at all. Rustdoc with `-D warnings` and all features, `cargo fmt --check`, `cargo deny check` and cairn/verify.sh clean.
- The new CI step, run locally with the same commands: the four local builds list none of the five crates. With pimalaya-config's dependency line turned to `net-std` by hand (reverted), the `rustls-ring,maildir` build lists io-net-std, io-http and io-socks and the step fails.
- Nothing ran against a real account or the user's configuration.

Capabilities moved: backends, packaging.
