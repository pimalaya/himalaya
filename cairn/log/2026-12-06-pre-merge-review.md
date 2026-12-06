---
cairn: log
change: pre-merge-review
landed: 2026-12-06
---

# Pre-merge review

Himalaya re-locked on every family crate's pushed head before the `coroutine-v2` merge (io-free f2138ae, pimalaya-stream b6de71e, io-proxy 1bd85bb, io-http 8458c34, io-imap d25a89b, io-smtp fbc6fbd, io-managesieve cb4cfa7, io-oauth d115f25, io-jmap 417dd31, io-gmail 3329a80, io-msgraph c051d97, io-maildir ecb0150, io-mbox 6a01d9f, io-pim 2479d0c; pimalaya-config kept at 14803a0) and closed the findings of the final coherence review that name it.

## What landed

- The libraries' renames followed (`message_send`, `user_get`, `MboxCreate`, a boxed `GmailSendError::Api`); MSRV 1.92.
- IMAP and SMTP refuse a credential-disclosing mechanism over cleartext unless `imap.allow-cleartext-auth` or `smtp.allow-cleartext-auth` opts in, as ManageSieve did; uncoded, as ManageSieve's refusal is.
- The IMAP host refuses every command after one lost the connection; a sent copy losing the storage's session marks it lost, and the unified commands drop a client left lost.
- Graph's and Gmail's batches send a 5xx part again only for a safe method, a throttled one whatever its method.
- JMAP fills its URL templates through io-jmap's resolvers and prints no such URL; a refused Graph page token is printed redacted.
- The mbox cache saves through a temporary file of its own; the mbox rewrite's fallback to the system's temporary directory is kept, its reason specified.
- Errors read one level per message, the libraries walking their chain; one test reads its cause in `sources` now.

Verified: 941 tests pass, 25 ignored (the live suites, not run); clippy clean over the CI `features` sets; the build without SMTP passes its 343 tests; `cargo deny` ok. Each regression test failed on the code before (tasks.md).

## Capabilities moved

- [backends](../spec/backends.md): added *A lost connection ends a session* (IMAP joins SMTP and ManageSieve, replacing *A lost connection ends an SMTP or ManageSieve session*) and *The JMAP URL templates are filled encoded*; *Network deadlines* bounds the connect per resolved address, the resolver unbounded; *mbox writes lock and rewrite in place* places the temporary file and says why it may fall back; *mbox reads go through a cache* saves through a temporary file of its own; *Graph batches* and *Gmail batches* resend a 5xx only to a safe method; `enqueue_with_body` named as the code calls it.
- [config](../spec/config.md): *Multi-account schema* refuses a credential over cleartext on IMAP, SMTP and ManageSieve alike, each block's `allow-cleartext-auth` opting in.
- [packaging](../spec/packaging.md): added *Minimum Rust version*; *Himalaya is an io-free host* names `TimeHost` and `MboxLockHost`.
- [repl](../spec/repl.md): *A session connects once* drops a unified client left with its IMAP connection lost.

## Left open

- io-gmail's `GmailBatchResponseError::Api` holds a whole `GmailApiError` (144 bytes since `method`), over clippy's `result_large_err` bound for every caller returning it in a `Result`; boxing it, as `GmailSendError::Api` is, would spare callers the workaround src/gmail/backend.rs now carries.
