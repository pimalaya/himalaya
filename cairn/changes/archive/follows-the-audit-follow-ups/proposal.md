---
cairn: change
id: follows-the-audit-follow-ups
status: landed
created: 2026-12-07
---

# Follows the audit follow-ups

## Why

The `coroutine-v2` audit of 2026-12-06 left rulings the libraries followed on 2026-12-06 and 2026-12-07, each pushed on its `coroutine-v2` branch:

- io-free (840cad1) says a replaced path by `FsError::Replaced`, marks `FsError`, `NetError` and `RandomError` non-exhaustive, and has a request for random bytes (`RandomBytes`, `RandomIo`, `Io::random_bytes`).
- pimalaya-stream (89f7870) answers both: `FsHost` with `FsError::Replaced` where it gave a std error of kind `StaleNetworkFileHandle`, and `RandomHost` behind a new `random` feature.
- io-http (08724f7) holds the one query serializer of the family, `rfc3986::query`, behind its `serde` feature.
- io-gmail (5884502) and io-msgraph (679362f) dropped their `v1::query` copies for it, a failure of io-msgraph's no longer swallowed into an empty list.
- io-mbox (03df400) tells a replaced mbox by the variant.
- io-imap (8e3843e) and io-smtp (c541fc1) draw the SCRAM nonce of their io-pim backends through `RandomBytes`, so `ImapPimVocab` and `SmtpPimVocab` ask `RandomIo`.

Himalaya pins the eight by git and does not build on those heads: four imports name the `v1::query` modules that are gone, and its io-pim vocabulary lacks the request the SMTP and IMAP backends now ask.

## What

1. Re-lock those eight packages on their pushed heads, Cargo.lock moving by their `source` lines and by what the two features Himalaya now asks bring.
2. Follow io-gmail and io-msgraph: the four listings building their query themselves (`GmailClient::raw_list`, `msgraph mail-folders list`, `msgraph mail-folders child-folders`, `msgraph messages list`) call io-http's `http_query_serialize`. A failure fails the command as the library's send error, the request never sent without its parameters.
3. Follow io-imap and io-smtp: the `HimalayaPim` vocabulary holds `RandomBytes` and `PimHost::run` answers it with pimalaya-stream's `RandomHost`, whose `random` feature the `smtp` feature turns on, the io-pim host compiling there.
4. Follow io-free where the first follow-up stopped: the pump of the mbox host runs over `ReadBufferNone`, io-mbox's vocabulary holding no read request.
5. Specify that the hosts answer with `RandomHost` too.

Nothing to follow for `FsError::Replaced` and the non-exhaustive marking: Himalaya reads a replaced mbox through io-mbox's `mbox_replaced()`, never off the filesystem error, and matches no `FsError` or `NetError` variant by variant.

## Out of scope

- No CHANGELOG entry. The four listings hand flat structs of options, which serialize whatever their values, so no command fails where it went out bare. The send through io-pim is not in a release, so its nonce changing source changes nothing against 3.0.0. A replaced mbox is coded `store-busy` as before.
- `ImapHost`, `SmtpHost` and `SieveHost` keep drawing the SCRAM nonce of their own sessions from the thread's random source (src/sasl.rs), being host code, as the std clients of io-imap and io-smtp do.
