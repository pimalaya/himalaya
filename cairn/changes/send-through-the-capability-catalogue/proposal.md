---
cairn: change
id: send-through-the-capability-catalogue
status: active
created: 2026-12-05
---

# Send through the capability catalogue

## Why

io-pim's change capability-catalogue replaces the bound layers the send-through-io-pim trial ran on (branch send-through-io-pim) with a catalogue of capabilities behind one trait. This change checks it in Himalaya, on the same feature: `message send` over SMTP.

## What

- src/pim.rs: Himalaya's vocabulary, its secret sources (`pim_secret!`: raw, command kept in a memo) and backends (`pim_backend!`: io-smtp's `SmtpPimBackend`), the conversion of the `smtp` block, and the host answering the network with pimalaya-stream's `NetHost::answer` and the program runs with its `ProcessHost`.
- A credential command resolves inside I/O-free, through a memo bridged with the `SecretResolver` the other backends use, so a command several blocks name still runs once per run (spec config.md); its failure reads as the resolver's.
- The storage backends that send themselves, the Sent copy and `smtp send` keep their own path.
- Trial: io-smtp, pimalaya-config and pimalaya-stream are taken from their `coroutine-v2` branches, io-pim from its master; nothing is merged before a second consumer of io-pim is named.
