---
cairn: log
change: a-jmap-check-reaches-the-api
landed: 2026-12-26
---

# A JMAP check reaches the API

The audit before the merge had a JMAP session name an API host out of reach, as a server in a container naming itself does: every command failed, the release having ignored that host, while `account check` answered `ok: true`. Following the host named is decided; the check now asks it too.

Capabilities touched: commands.
