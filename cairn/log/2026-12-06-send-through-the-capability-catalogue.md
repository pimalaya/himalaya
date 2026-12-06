---
cairn: log
change: send-through-the-capability-catalogue
landed: 2026-12-06
---

# Send through the capability catalogue

`message send` over SMTP runs through io-pim's capability catalogue: src/pim.rs declares Himalaya's vocabulary, its secret sources (`pim_secret!`, a raw value and a command kept in a memo bridged with the `SecretResolver` the other backends use) and backends (`pim_backend!`, io-smtp's `SmtpPimBackend`, then io-imap's `ImapPimBackend` for one-io-free-host's copy), converts the `smtp` block, and answers the network and the program runs on pimalaya-stream's hosts. A credential command several blocks name still runs once per run, and its failure reads as the resolver's. Tests: the SMTP capability table against what the backend states, a failing credential command, a refused recipient coded `recipient-refused`.

The trial became the send path of `coroutine-v2`: one-io-free-host files the IMAP copy through the same `pim_mail_send` on the storage's session. Gmail, Graph, JMAP and pimdir keep sending themselves, and the Maildir and mbox copy keeps Himalaya's own path until they serve `mail.message.add`.

## Capabilities moved

- [backends](../spec/backends.md): *Sending transport* through io-pim's `pim_mail_send` over `SmtpPimBackend` (folded with one-io-free-host).
- [config](../spec/config.md): *A credential command is spawned once per run* covers a send through io-pim and its failure.

## Left open

- The live send on the Fastmail test account, on the owner's word: not run.
- No owner review is recorded in the change, nor the second io-pim consumer its proposal waited for before merging; folded on the controller's instruction of 2026-12-06.
