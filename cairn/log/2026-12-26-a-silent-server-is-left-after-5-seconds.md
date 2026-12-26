---
cairn: log
change: a-silent-server-is-left-after-5-seconds
landed: 2026-12-26
---

# A silent server is left after 5 seconds

The audit before the merge had a server stop talking after its last answer: `mailbox list` took a minute and `message send` two, waiting for the answer to `LOGOUT` and to `QUIT`, and a send interrupted there kept no copy of a message the server had taken. The closings of io-imap, io-smtp and io-managesieve now give up after 5 seconds.

Capabilities touched: repl.
