---
cairn: tasks
change: borrow-the-message
---

- [x] Prototype over the four repositories, report to the owner (2026-12-06)
- [x] Owner: accepted (2026-12-06)
- [x] `PimHost::send_message`, `PimHost::send_and_file` and `submission` borrow the message
- [x] `EmailClient::send_message` and `send_and_file_over_imap` borrow the message
- [x] `apply` lends its bytes to the send
- [x] Gmail and Graph `send_message` borrow; JMAP and pimdir are handed a copy
- [x] Spec folded (backends), log written
- [x] Gate: fmt, clippy over every feature set of the CI, tests with the default features and without SMTP, cairn/verify.sh
- [ ] Re-lock on io-pim, io-imap and io-smtp once their changes of the same id are pushed
