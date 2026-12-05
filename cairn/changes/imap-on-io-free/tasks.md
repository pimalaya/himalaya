---
cairn: tasks
change: imap-on-io-free
---

- [x] Baseline: suite (900 passed, 25 ignored) and `--json` outputs of f677c382
- [x] Adapter on io-imap `coroutine-v2`, pins updated, suite identical (same 900 tests); 57 commands against local Dovecot 2.4 and Stalwart 0.16, old and new binaries on fresh users: `--json` outputs and exit codes identical but for the server-assigned `uidValidity`, and the key order of `imap id`, a `HashMap` that already varies run to run on f677c382
- [-] Send and file through `pim_mail_send`: dropped, owner ruling A (2026-12-05), see below
- [-] Tests for every rule at risk; lines added against deleted: dropped with it
- [ ] Live on the Fastmail test account, on the owner's word: not run
- [x] Fold and log: no requirement moved, the behaviour being unchanged

## Stopped before send and file (2026-12-05)

Read before writing any code; each point checked in the sources named.

- One host, one TLS and one proxy. `PimHost` answers the network with one `NetHost`, built from the `smtp` block's TLS and proxy (src/pim.rs, `PimHost::new`); io-free's `NetConnect` carries only a `NetEndpoint`, and pimalaya-stream's `NetHost` holds one `Tls` and one `Proxy`. An `ImapPimBackend` served by that host would file the copy with the `smtp` block's settings: an `imap` block trusting its own CA certificate would fail, and one reaching its server through a proxy would connect around it.
- A second IMAP session per send. `EmailClient::new` opens the storage session up front (`open_storage`); the backend opens its own on the host, so a send with a copy logs in twice.
- Errors go back through the storage session anyway. A refused copy is named `mailbox-not-found` by `ImapClient::explain` (TRYCREATE, or a plain NO with the mailbox absent from a LIST) and coded `permission-denied` or `quota-exceeded` by `refusal_code`, which downcasts `ImapClientError`. Keeping them means translating `PimMailSendOutput::Unfiled` back through that session.
- Lines. Nothing in `apply` (src/unified/message/handler.rs) can go: the `SentCopy::Owed` branch still files the copy of every other store (Maildir, mbox, JMAP, pimdir uncarried). The switch only adds: the backend variant, the `imap` block conversion and its SASL mapping, the error translation, the fallback on `Filed(None)`. The stop criterion "adds more lines than it deletes" is crossed by construction.

Owner ruling A (2026-12-05): this change ends at the adapter; the copy stays on the storage session, and a host serving several backends, each with its own network settings, is the next io-pim round.
