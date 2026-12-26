---
cairn: log
change: sieve-among-the-backends
landed: 2026-12-20
---

# ManageSieve among the backends

The owner ruled on 2026-12-20 to hold ManageSieve in io-pim-backends' enum as a backend serving no capability, and accepted the `--backend` help changing. Himalaya's own `Backend` enum, its `kind()` mapping, `SieveClient` and the SASL and secret helpers only it used are gone: `--backend` reads io-pim-backends' `BackendKind` (`None` when left out or given the hidden `auto`), and the sieve block becomes an endpoint whose session the `sieve` commands borrow, its password read through the account's memo.

- Spec: commands.md (the `--backend` values, the ManageSieve commands on the backend's session) and config.md (the error when `--backend` is left out).
- Output: the help and completions of `--backend` no longer list `auto` nor `[default: auto]`; a password command shared by the sieve block and the IMAP or SMTP one runs once per session.
