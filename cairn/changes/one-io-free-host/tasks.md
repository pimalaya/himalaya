---
cairn: tasks
change: one-io-free-host
---

- [x] IMAP on Himalaya's own host, `ImapClientStd` unused: 900 tests pass; 57 commands on local Dovecot and Stalwart identical to 52f90046 but for `uidValidity` and the order of `imap id`; SCRAM-SHA-256 login and refusal identical on Dovecot
- [x] Network settings per profile: SMTP connects with profile 1, the IMAP session with profile 0 (6b840b85 and this step)
- [x] Send and file through `pim_mail_send` on the one host: SMTP submits, `ImapPimBackend` adds the copy on the storage's lent session; the checks `add_message` made after the send come first (a failing one sends without a copy, reported as before), the `Message-ID` fallback and the refusal explanations kept. tests/imap_send_copy.rs (5 tests) passes on this code and on 6b840b85, and a copy sent to another mailbox fails two of them; 905 tests pass; 57 commands on Dovecot and Stalwart identical but for `uidValidity`, the order of `imap id`, and the UID order Stalwart gives a two-message COPY, which varies with either binary (same bytes written, traced)
- [x] ManageSieve on its own host (src/sieve/host.rs implementing `ManagesieveClient`), io-managesieve on `coroutine-v2`: 905 tests pass; 21 `sieve` commands against a local Stalwart (capability, list, check, put, get, activate, rename, deactivate, delete, raw, a wrong password) give the same `--json` and exit codes as cf9b3a9c
- [ ] Fold and log
