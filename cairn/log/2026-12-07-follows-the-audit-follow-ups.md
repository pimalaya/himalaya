---
cairn: log
change: follows-the-audit-follow-ups
landed: 2026-12-07
---

# Follows the audit follow-ups

Himalaya re-locked on the eight libraries that followed the rulings of the `coroutine-v2` audit of 2026-12-06 (io-free 840cad1, pimalaya-stream 89f7870, io-http 08724f7, io-gmail 5884502, io-msgraph 679362f, io-mbox 03df400, io-imap 8e3843e, io-smtp c541fc1), and followed the four whose change reaches its code. Cargo.lock moved by those eight `source` lines, by `serde` under io-http and by `getrandom 0.4.3` under pimalaya-stream, the two features Himalaya now asks; the tree already held that getrandom.

## What landed

- The four listings building their query themselves call io-http's `http_query_serialize`, the `v1::query` modules of io-gmail and io-msgraph being gone: `GmailClient::raw_list`, `msgraph mail-folders list`, `msgraph mail-folders child-folders` and `msgraph messages list`. A failure is the library's `InvalidRequest` and fails the command before any request, where io-msgraph's copy answered an empty list and the request went out bare. The `gmail` and `msgraph` features turn on io-http's `serde` feature.
- The io-pim host answers random bytes: `HimalayaPim` holds `Random(RandomBytes)`, which `SmtpPimVocab` and `ImapPimVocab` ask whatever the mechanism, and `PimHost::run` answers it with pimalaya-stream's `RandomHost`, the operating system's secure source. The `smtp` feature turns on pimalaya-stream's `random` feature. A send over `scram-sha-256` so takes its nonce from 18 of those bytes, where the backends of io-smtp and io-imap drew 24 alphanumerics from the thread's generator.
- The pump of the mbox host runs over io-free's `ReadBufferNone`, the site the first follow-up left open.
- Nothing moved for `FsError::Replaced` and the non-exhaustive `FsError` and `NetError`: Himalaya reads a replaced mbox through io-mbox's `mbox_replaced()` and matches neither error variant by variant.

Before any source moved, the tree stopped on the new heads at the four `v1::query` imports and at `HimalayaPim: Yields<RandomBytes>`, nothing else.

Verified: `cargo test --locked --all-features` 938 passed, 25 ignored (the live suites, not run, and the pimdir test seeding 50,000 mails); `cargo clippy --locked --all-targets -- -D warnings` clean over the 14 sets of the CI `features` job; `cargo test --locked --no-default-features --features rustls-ring,maildir` 343 passed; `cargo deny --offline --locked check` ok. The one test added, `pim::tests::the_host_answers_the_random_bytes_asked`, asks 18 random bytes twice of a `PimHost` and touches no network; it compiles on neither the previous lock nor the previous vocabulary, so it was never seen red.

## Capabilities moved

- [packaging](../spec/packaging.md): *Himalaya is an io-free host* lists `RandomHost` among the pimalaya-stream hosts.

## Left open

- No test makes a listing's parameters fail to serialize: the four call sites hand flat structs of options, which always serialize, and `GmailClient::raw_list` is the only one generic over them.
- No test runs a whole SCRAM send through the host; io-smtp and io-imap hold the tests of the nonce, on a scripted host.
- The sessions `ImapHost`, `SmtpHost` and `SieveHost` open themselves keep the nonce of src/sasl.rs, drawn from the thread's generator.
- No CHANGELOG entry: against 3.0.0 and against `[Unreleased]` no command prints or fails differently.
