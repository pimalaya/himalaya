---
cairn: log
change: two-clients-one-session
landed: 2026-12-21
---

# Two clients in one session

`Session` holds two clients instead of one slot per protocol: one for the unified commands, one for the raw ones, both the same type (src/client.rs), the account's `PimBackends` over an `App`. `Unified` becomes that type, its methods kept in src/unified/run.rs; `Kept`, `RawClient`, the nine slots, the nine `*_account_open` functions, `smtp_open` and `sieve_open` are gone. `account check` opens its backends on the same client.

- Two clients and not one: `imap expunge`, `search`, `sort` and `thread` with `--no-select` act on the mailbox already selected, which a unified command on the same session would change.
- A failed raw command closes the session of its backend and builds that backend again from the configuration, so its block's error, its proxy password and its secret are read afresh; the other backends keep their sessions.
- io-smtp's `SmtpSession` keeps the EHLO capabilities, so `smtp send` runs on the binding's session as the others do.
- The read buffers of every `App` grow to what ManageSieve needs too (`READ_LIMIT`), so the raw client has no case of its own for it.
- The `raw_client` and `pim_network` cfgs of build.rs are gone, the first without a user, the second equal to `network`.

Behaviour moved: the raw `smtp` and `sieve` commands end their session politely (`QUIT`, `LOGOUT`), and a failed raw command too, where the connection was dropped. Capabilities moved: repl, backends, commands, packaging.
