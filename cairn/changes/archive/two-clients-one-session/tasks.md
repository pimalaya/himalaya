---
cairn: tasks
change: two-clients-one-session
---

- [x] io-smtp: `SmtpSession` keeps the capabilities of the last EHLO; spec, log, changelog
- [x] Himalaya: `Client` out of `Unified`, `Session` down to two of them
- [x] Raw commands on the raw client's endpoints; `Kept`, `RawClient` and the `*_account_open` functions gone
- [x] A failed raw command closes its backend's session alone (test)
- [x] A raw selection survives a unified command between two raw ones (test)
- [x] Specs folded (backends.md, commands.md, packaging.md, repl.md), log, changelog if a behaviour moved
- [x] Gates and parity
