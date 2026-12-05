---
cairn: tasks
change: one-io-free-host
---

- [x] IMAP on Himalaya's own host, `ImapClientStd` unused: 900 tests pass; 57 commands on local Dovecot and Stalwart identical to 52f90046 but for `uidValidity` and the order of `imap id`; SCRAM-SHA-256 login and refusal identical on Dovecot
- [ ] Network settings per profile
- [ ] Send and file through `pim_mail_send` on the one host
- [ ] Fold and log
