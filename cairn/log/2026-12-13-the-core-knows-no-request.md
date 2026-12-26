---
cairn: log
change: the-core-knows-no-request
landed: 2026-12-13
---

# On the split core

Wave 6 of io-free's change the-core-knows-no-request (io-free cairn/changes/the-core-knows-no-request): io-free names no request any more, the requests live in one crate per domain (io-net, io-fs, io-env, io-process, io-random, io-time) and the hosts in one crate per domain and runtime (io-net-std, io-fs-std, io-env-std, io-process-std, io-random-std, io-time-std). io-free-hosts leaves the manifest. Nothing a user sees changes.

## What landed

- Cargo.toml: io-free-hosts out; io-net and the six std hosts in, io-env as a dev-dependency (the test net module asks `EnvGet`). The `rustls-ring`, `rustls-aws`, `native-tls` and `vendored` features forward to io-net-std where they forwarded to io-free-hosts. Every family crate is pinned by git in `[patch.crates-io]`, io-fs among them for io-fs-std.
- src/app.rs: the catalogue names `io_net_std`, `io_env_std`, `io_process_std`, `io_random_std` and `io_time_std`, the filesystem module being io-fs-std's when mbox is not built.
- Imports: `io_free::net::*` became `io_net::*`, `io_free_hosts::net::view` and `proxy` `io_net_std::view` and `proxy`, `fs_path_from_std` comes from io-fs-std.
- src/http_script.rs: the test net module takes its types from io-net and io-env, its slot is `io_net::NetSlot`, and it no longer forgets a closed stream's buffer by hand: io-free's pump does it as it hands the close out.
- Docs naming io-free-hosts (src/lib.rs, src/app.rs, CONTRIBUTING.md, cairn/spec/packaging.md and backends.md, the CHANGELOG's TLS feature entry) name the new crates.

## Checks

- Tests against the reference tree (8d17c78f, `--locked`): 939 passed and 25 ignored by default and with all features, 342 passed with `--no-default-features --features rustls-ring,maildir`, the same on both sides. Clippy with `-D warnings` clean on every feature set of the CI matrix.
- `--json` outputs against the reference binary (built from 8d17c78f): 66 commands over an IMAP account on a loopback dovecot and a local Maildir account, both seeded with one fictional corpus and reset before each run (account, mailbox, envelope list and search, message read, add, copy, move and delete, flags, attachments, IMAP status and select, Maildir list, and their failures). Every output and every stderr is identical once the values generated per run are masked: the Maildir file names of new messages, IMAP's UIDVALIDITY, and the binary's own name in a usage error. Two runs of the reference differ in those same values.
- Nothing ran against a real account or the user's configuration.
