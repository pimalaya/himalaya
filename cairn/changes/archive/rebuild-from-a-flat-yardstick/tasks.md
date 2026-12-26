---
cairn: tasks
change: rebuild-from-a-flat-yardstick
---

## 0. Clean start

- [x] examples/flat.rs: mailbox list on IMAP or Maildir, 176 code lines, clippy clean, smoke-run on a scratch Maildir (2026-12-15)
- [x] Restore to HEAD the slice edits, flat.rs and its `[[example]]` kept, clippy clean on the restored tree (2026-12-15)

## 1. Contract

- [x] (c) errors carry a code, no variant per error (owner, 2026-12-15)
- [x] (c) code shape and what the error carries: `PimError { code, text }`, `#[repr(u16)]` codes, in flat.rs (2026-12-15)
- [x] (a) `io` passed to each method (2026-12-15)
- [x] (b) `async fn`, allow on a public trait (2026-12-15)
- [x] (d) `Result<Vec<T>>`, partial success typed per capability (2026-12-15)

## 2. Split along crate lines

- [x] Contract, bindings and app split as crate-like modules in examples/flat, +32 lines of overhead (2026-12-15)
- [x] Line budget per layer: a line only for a behaviour with its test (2026-12-15)

## 3. Real behaviours, one test each

- [x] Maildir root check, root named INBOX, unreadable folder as item error (2026-12-15)
- [x] IMAP roles, STATUS counts (2026-12-15)
- [x] Per-item errors (2026-12-15)
- [x] Session loss and reopen, secret memo and forget (2026-12-15)
- [x] TLS, STARTTLS, SASL from config (2026-12-15)
- [x] Codes Himalaya prints: `mailbox-unreadable`, `mailbox-not-found`, the rest null (2026-12-15)

## 4. Himalaya's mailbox list

- [x] (e) no serde in libraries, app wrappers converted by hand (2026-12-15)
- [x] (f) dispatch by hand, a storage enum (2026-12-15)
- [x] (g) `app.run(|io| ...)` (2026-12-15)
- [x] Byte for byte: 24 offline cases identical to the binary, five pinned in the example (2026-12-15)

## 5. Widen

- [x] envelope list: 51 of 54 cases identical, three differences for the owner (2026-12-15)
- [x] message send: 55 of 59 cases identical, four differences for the owner (2026-12-15)
- [x] the rest by repetition: done by section 7 (2026-12-16)

## 6. Close the three commands, then try HTTP

- [x] NOPERM and OVERQUOTA codes from every refused IMAP command (2026-12-15)
- [x] Storage opened before the command, as Himalaya does (2026-12-15)
- [x] IMAP success paths compared with the binary on a local Stalwart: 62 of 62 (2026-12-15)
- [x] JMAP binding for the three commands, compared on a local Stalwart: 78 of 78 (2026-12-15)
- [ ] Later change: mime-rs `decode_text` reads encoded words as Himalaya does; left open, to a later mime-rs change (owner ruling 2026-12-15)

## 7. Migrate into the libraries and Himalaya

- [x] Nine repos reset onto their upstream, the catalogue commits dropped (2026-12-16)
- [x] Path patches everywhere until the end, then git pins (2026-12-16)
- [x] 0: the example transposed: io-pim contract, IMAP, Maildir, SMTP and JMAP bindings, Himalaya's three commands
- [x] 0b: mbox, pimdir and Gmail on the three commands
- [x] 0c: Graph on the three commands
- [x] 1: mailbox create, delete, rename
- [x] 2: flag add, remove, set
- [x] 3a: message add, copy, move, delete
- [x] 3b: message read; attachment list, download
- [x] Conformance pass back to v3 (2026-12-16)
- [x] 4: message write, reply, forward
- [x] 5: envelope search
- [x] 6: vacation get, set
- [x] examples/flat deleted once v3 became the reference (2026-12-16)
- [ ] Tests and parity at the end, then src/unified deleted; left open, obsolete: io-pim's the-account-layer keeps src/unified/<domain>/ for the commands and runs the final parity gate
- [x] Search matcher: a coroutine break in place of the closure (deferred by the owner)
- [ ] mbox cache: v3 wrote and read ~/.cache/himalaya/mbox, the binding rereads every message (deferred by the owner); left open
- [x] Raw commands open their session through the binding, Himalaya's own clients deleted (owner, 2026-12-16): IMAP first, then JMAP, SMTP, Maildir, mbox, Gmail, Graph; parity of the raw commands against v3
  - [x] IMAP: the raw `imap` commands and `account check` on the binding session, src/imap/client.rs unreferenced (2026-12-16)
  - [x] JMAP: the raw `jmap` commands and `account check` on the binding session, `vacation` back on their slot as in v3, src/jmap/client.rs unreferenced (2026-12-16)
  - [x] SMTP: the raw `smtp` commands and `account check` on the binding session, src/smtp/client.rs unreferenced (2026-12-16)
  - [x] Maildir: the raw `maildir` commands and `account check` on the binding store, src/maildir/client.rs and src/maildir/backend.rs unreferenced (2026-12-16)
  - [x] mbox: the raw `mbox` commands on the binding store, their v3 cache kept in src/mbox/cache.rs, src/mbox/client.rs and src/mbox/backend.rs unreferenced (2026-12-16)
  - [x] Gmail: the raw `gmail` commands and `account check` on the binding session, `vacation` back on their slot as in v3, src/gmail/client.rs unreferenced; offline parity 332 of 332 with Graph (2026-12-16)
  - [x] Graph: the raw `msgraph` commands and `account check` on the binding session, the listing rows on the binding's envelope, src/msgraph/client.rs and src/msgraph/backend.rs unreferenced (2026-12-16)
  - [x] pimdir: the raw `pimdir` commands, `account check` and `account capability` on the binding store, `PimdirClient` folded into `PimdirPimBackend`, src/pimdir/client.rs deleted; offline parity 198 of 198 new cases (2026-12-17)
  - [x] Live parity of the raw `gmail` and `msgraph` commands, `vacation` and `account check` on the Google and Microsoft test accounts: 347 of 347 identical (2026-12-17, owner's grant)
  - [ ] Gmail settings writes (`settings vacation set`, unified `vacation set`, `settings filters create`) on their success path: the delegated token needs https://www.googleapis.com/auth/gmail.settings.basic granted to the service account in the Workspace domain-wide delegation (owner); left open until the owner grants that scope
- [x] Git pins and relock: io-pim master 48871cd, io-imap e18b001, io-smtp 1367068, io-jmap db1cd3f, io-gmail aace845, io-msgraph 0f21022, io-maildir 45e6ab6, io-mbox d70edbc, Himalaya 437b1e70, all pushed with CI green (2026-12-17, owner's grant)
- [x] Secrets asked of the host: io-pim keeps `PimSecretKey`, `PimSecretGet`, `PimSecretForget` and is no_std, the bindings ask at session open, Himalaya's `secret` module answers through `SecretResolver`; parity http 332/332, local 1450/1456, Stalwart partial 1230/1230 (2026-12-17)
- [x] Apps only declare (io-pim apps-only-declare): capabilities declared by the bindings, `pim_backends!`, `PimSession` and `PimKept`, `pim_message_send`, `PimRun`; src/pim.rs split and src/unified/capability.rs reduced to app policy; parity local 1450/1456, http 332/332, Stalwart partial 1079 identical, 1 harness-only difference, stopped by the owner (2026-12-17)
- [x] Spec fold and log (2026-12-18)
