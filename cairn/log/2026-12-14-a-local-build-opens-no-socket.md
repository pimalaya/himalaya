---
cairn: log
change: a-local-build-opens-no-socket
landed: 2026-12-14
---

# A local build opens no socket

The owner's ruling of 2026-12-14: the network host must not be compiled when nothing in the build talks to the network. A `--no-default-features --features maildir` build compiled io-net-std, io-http and io-socks, io-net, io-net-std, io-random-std, io-sasl, secrecy and url being plain dependencies, pimalaya-config's `net` feature always on, and the catalogue's net line and the net code unconditional. This predates the io-free split (io-free-hosts' `net` feature was always on), which kept it. cardamum, calendula and carillon follow the rule already; Himalaya now does. Nothing a user of a network build sees changes.

## What landed

- Cargo.toml: io-net, io-net-std, io-random-std, io-sasl, secrecy, url and its `idna_adapter` pin are optional, and pimalaya-config's `net` feature leaves the dependency line. Each network backend feature (`imap`, `smtp`, `jmap`, `gmail`, `msgraph`, `sieve`) turns on io-net, io-net-std, secrecy, url, `idna_adapter` and `pimalaya-config/net`; `imap`, `smtp` and `sieve` io-random-std and io-sasl too, the libraries asking random draws and SASL being theirs. `vendored` reaches io-net-std only when a backend built it (`io-net-std?/vendored`). The TLS features forward weakly (`io-net-std?/<provider>`), so a provider builds nothing without a network backend, as in cardamum, calendula and carillon. The lock is untouched.
- build.rs: a `network` cfg, set when any network backend feature is on, beside `backend`. src/lib.rs gates src/net.rs and src/secret.rs on it where it listed the six features, and the test net module src/http_script.rs on `all(network, test)`.
- src/app.rs: io-free's `app!` takes no cfg on a line, so the catalogue is declared in one of three shapes: with the net and random modules (IMAP, SMTP or ManageSieve built), with the net module alone (JMAP, Gmail or Microsoft Graph alone), with neither (local backends only). `App::local` builds the catalogue with no network settings, which the configuration loader, the secret commands and the Maildir and mbox clients run on where they built `App::open(NetView::default())`; `App::open` exists with the `network` cfg.
- src/config.rs and src/config/*.rs: pimalaya-config models the `tls` and `proxy` tables only with the io-net-std projection, so a build with no network backend loads them unread, `TlsConfig` and `ProxyConfig` being `IgnoredAny` there, and hands the account's tables to the backends only under `network`. A network build parses them as before. The two inheritance tests run under `network`.
- src/account/check.rs: the TLS row of `account check` (`tls_check`) is built under `network`, where it was allowed dead.
- .github/workflows/tests.yml: clippy also runs over `maildir`, `mbox`, `pimdir` and `maildir,mbox,pimdir` with no TLS provider, the builds that compile no network host.
- cairn/spec/packaging.md (the requirement that the network host is built only with a network backend, the catalogue's shapes, `App::local`, TLS providers forwarded weakly), cairn/spec/backends.md (the clippy sets, the `tls` and `proxy` exception to the configuration holding no gate), CONTRIBUTING.md, CHANGELOG.md.

## Checks

- Tests (`--locked`) against the pushed tree (5bcad185): 939 passed and 25 ignored by default and with all features, per binary the same on both sides. With `--no-default-features --features rustls-ring,maildir`, 340 passed where 342 did: the two inheritance tests of src/config.rs run only under `network`, every other binary the same.
- Clippy with `-D warnings` and `--all-targets` clean on every feature set of the CI matrix, and with no TLS provider on `maildir`, `mbox`, `pimdir`, `maildir,mbox,pimdir`, `maildir,vendored` and no feature at all.
- `cargo tree -e normal --no-default-features --features maildir` (then `mbox`, `pimdir`, the three, and each with `rustls-ring`) lists none of io-net, io-net-std, io-http, io-socks, rustls, native-tls, url, io-random-std and io-sasl. The default, `--all-features`, `rustls-ring,imap` and `native-tls,sieve` trees are the pushed tree's; `rustls-ring,jmap` lost io-sasl and io-random-std, which JMAP never asks.
- Cargo.lock unchanged; `cargo fmt --check`, `cargo deny check` and cairn/verify.sh clean. Rustdoc with `-D warnings` and all features clean, once the private link to `Self::page_ids` in src/gmail/backend.rs, failing on the pushed tree as well, names it without linking.

- Nothing ran against a real account or the user's configuration.

## Open

- Every build parsing the same `tls` and `proxy` tables needs pimalaya-config to model them without io-net-std (the tables in one feature, the projection onto io-net-std's view in another).
