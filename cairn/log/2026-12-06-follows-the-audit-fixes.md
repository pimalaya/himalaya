---
cairn: log
change: follows-the-audit-fixes
landed: 2026-12-06
---

# Follows the audit fixes

Himalaya re-locked on the six libraries the `coroutine-v2` audit of 2026-12-06 fixed (io-free d7b276a, pimalaya-stream aeb0910, io-mbox 5aa1cca, io-oauth 8c407f4, io-jmap 50b2005, io-imap 927947e) and followed the three whose fix reaches its code. Cargo.lock moved by those six `source` lines alone.

## What landed

- The JMAP host shares its session: `JmapContext::session` holds an `Arc<JmapSession>`, as io-jmap's `session()` and `set_session` now ask, so no method copies it.
- `mbox_error` asks io-mbox's `mbox_replaced()` and `mbox_changing()` where it listed the nested error paths by hand. Each of the eight nestings the lists named is answered by the new methods and they answer no other, so `store-busy` is given as before.
- The pumps of the HTTP host and of the Maildir host run over io-free's `ReadBufferNone`, their vocabularies holding no read request.
- Through pimalaya-stream, a socket operation a signal interrupted runs again, and a socket answering not ready before its deadline is asked again for the time left, where both failed the command. Himalaya 3.0.0 already ran them again, on pimalaya-stream 0.4.1's `Stream`, so the failure never reached a release and the CHANGELOG has no entry for it.

Verified: `cargo test --locked --all-features` 937 passed, 25 ignored (the live suites, not run); `cargo clippy --locked --all-targets -- -D warnings` clean over the 14 sets of the CI `features` job; `cargo test --locked --no-default-features --features rustls-ring,maildir` 343 passed; `cargo deny --offline --locked check` ok. The two tests of `mbox_error` passed on the hand-written lists before they went and pass unchanged after.

## Capabilities moved

- [backends](../spec/backends.md): *Network deadlines* runs an interrupted socket operation again and asks a socket not ready before its deadline again, where it retried no interrupted call.

## Left open

- The pump of the mbox host (src/mbox/host.rs) still allocates a 16-byte `ReadBuffer` its vocabulary never reads: `ReadBufferNone` fits it too, the audit named two sites only.
- As pimalaya-stream leaves them: a write on a socket not ready and a handshake under `native-tls` are not run again, and no test delivers a real signal to a blocked read.
