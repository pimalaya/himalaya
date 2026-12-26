---
cairn: log
change: himalaya-lists-its-own-backends
landed: 2026-12-21
---

# Himalaya lists its own backends

Himalaya follows the family's contacts and calendars with nothing visible changed: `BACKENDS` and `COMPILED` (src/unified/backend.rs) replace io-pim-backends' lists, which now name the backends of contacts and calendars too, so `--backend carddav` stays an unknown value.

- The matches on `BackendKind` and `PimErrorCode` end on a wildcard, so a backend added upstream needs no edit here. A mail code io-pim adds later prints `null` until src/error/pim.rs names it.
- io-pimdir resolves the account of a store per domain, on first use: Himalaya asks the one of mail as the store opens, so a store of several mail accounts is refused before a command reads its input, as before.
- The test `a_store_two_accounts_share_is_refused_without_an_account` runs on a `Session`, raw and unified, the refusal being raised there and no longer by `PimdirPimSession::open`.
- In a REPL or MCP session opened on a store holding no mail yet, the account is now found once a sync brings one, where the session read none until it ended.

Capabilities moved: [backends](../spec/backends.md), "Himalaya lists its own backends" added, "pimdir reads one account" says when the account is resolved.
