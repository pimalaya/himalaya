---
cairn: tasks
change: adapter-defects-from-the-io-pim-trial
---

# Tasks

- [ ] io-jmap: `if_in_state` on `JmapEmailSetArgs`, released.
- [ ] JMAP removal: a test where the email gains a mailbox between the read and the write, failing first; `ifInState`, the bounded retry, the refusal.
- [ ] IMAP add: a test where SELECT or SEARCH fails after a successful APPEND without `APPENDUID`, failing first; the unknown UID in place of the failure.
- [ ] JMAP send: a test where the submission answer holds neither `created` nor `notCreated`, failing first; the failure and its warning.
- [ ] IMAP row without UID: a test where an unsolicited FETCH arrives during a listing and during a read, failing first; the row left out of the unified paths, `himalaya imap` unchanged.
- [ ] CHANGELOG under Fixed, fold the delta into cairn/spec/backends.md, log.
