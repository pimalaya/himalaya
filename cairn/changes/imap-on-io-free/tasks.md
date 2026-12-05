---
cairn: tasks
change: imap-on-io-free
---

- [x] Baseline: suite (900 passed, 25 ignored) and `--json` outputs of f677c382
- [x] Adapter on io-imap `coroutine-v2`, pins updated, suite identical (same 900 tests); 57 commands against local Dovecot 2.4 and Stalwart 0.16, old and new binaries on fresh users: `--json` outputs and exit codes identical but for the server-assigned `uidValidity`, and the key order of `imap id`, a `HashMap` that already varies run to run on f677c382
- [ ] Send and file through `pim_mail_send`, the fallback kept
- [ ] Tests for every rule at risk; lines added against deleted
- [ ] Live on the Fastmail test account, on the owner's word
- [ ] Fold and log
