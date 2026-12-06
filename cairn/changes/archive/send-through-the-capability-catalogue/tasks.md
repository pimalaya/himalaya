---
cairn: tasks
change: send-through-the-capability-catalogue
---

- [x] src/pim.rs over io-pim's catalogue, io-smtp's backend and pimalaya-stream's hosts
- [x] Test tying the SMTP capability table to what the backend states
- [x] Test: a failing credential command reads as the resolver's (also passes on v3)
- [x] Test: a refused recipient fails `message send` coded `recipient-refused` (also passes on v3)
- [x] Whole suite, clippy
- [ ] Live send on the Fastmail test account, on the owner's word: not run
- [x] Fold (2026-12-06): `message send` over SMTP runs through it on `coroutine-v2`, and one-io-free-host files the IMAP copy through it on the storage's session; spec backends.md (*Sending transport*) and config.md (*A credential command is spawned once per run*), log 2026-12-06-send-through-the-capability-catalogue.md. Folded on the controller's instruction of 2026-12-06; no separate owner review is recorded here, nor the second io-pim consumer the proposal waited for
