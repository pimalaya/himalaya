---
cairn: change
id: imap-on-io-free
status: active
created: 2026-12-05
---

# IMAP on io-free, and send-and-file through io-pim

## Why

io-imap's client moved onto io-free (io-imap cairn/changes/coroutine-v2, step F of its proposal, decided by the owner on 2026-12-05). Himalaya's IMAP adapter follows it in the same round, so one binary never holds two io-imap versions. With io-imap serving `mail.message.add` as an io-pim backend, the most common account (SMTP sender, IMAP store) can send and file its Sent copy through `pim_mail_send`, the rule Himalaya applies by hand today (`SentCopy::Owed` in src/unified/message/handler.rs).

## What

1. Adapter: src/imap and its callers on io-imap's `coroutine-v2` branch. The suite, the `--json` outputs and the error codes stay those of this branch at f677c382.
2. Send and file: `message send` with an `smtp` sender and an `imap` store goes through `pim_mail_send` (sender `SmtpPimBackend`, store `ImapPimBackend`), its copy rules and error messages unchanged. When the store reports no id (a server without UIDPLUS), Himalaya keeps its own fallback, a SELECT then a SEARCH by Message-ID (owner ruling, 2026-12-05).

## Out of scope

The four defects of cairn/changes/adapter-defects-from-the-io-pim-trial, though the second (a failing fallback reported as a failed add) touches the same lines; behaviour stays as it is unless the owner rules otherwise.
