---
cairn: delta
change: follows-the-audit-fixes
---

## ADDED Requirements

None.

## MODIFIED Requirements

### Requirement: Network deadlines
Every network host (IMAP, SMTP, ManageSieve, the HTTP host of JMAP, Gmail and Microsoft Graph, and the host a send runs on) SHALL bound the connect to each address the server's name resolves to, the TLS handshake, each read and each write at one minute, the one constant `net::NET_TIMEOUT`, each socket operation its own budget, so a slow but progressing transfer never runs out of it and a server going silent on an otherwise healthy connection ends the command instead of blocking for ever. The name resolution itself has no deadline of Himalaya's (pimalaya-stream asks the system resolver, which cannot be bounded), and a name resolving to several addresses may take a minute for each of them. A socket operation the system interrupts (`EINTR`, a signal the process handles) SHALL run again, and a socket answering not ready before its deadline (`EAGAIN` on Unix, the Windows spelling of an expired deadline) SHALL be asked again for the time left, as pimalaya-stream's `NetHost` does: neither fails the command. Once its deadline passed, the request SHALL fail with the network's timeout (`Network request timed out`), never a raw errno. Under `native-tls` a write on a socket not ready and a handshake are not run again, and fail as they came.

#### Scenario: A silent SMTP server
- GIVEN an SMTP server accepting the connection and never writing
- WHEN `message send` runs, with or without `--save`, or `account check`
- THEN each send exits 1 after about a minute with `SMTP greeting failed`, `Network request timed out` among its sources, and `account check` exits 3, its `smtp` row `ok: false` with the same error

## REMOVED Requirements

None.
