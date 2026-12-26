---
cairn: log
change: a-failure-reads-the-configuration-again
landed: 2026-12-21
---

# A failure reads the configuration again

A failed command has the next one read the configuration again, as in v3.0.0: a password corrected after a refused login works without restarting the REPL or the MCP server. The regression came with the one account a session keeps (2026-12-21, unreleased), so the changelog says nothing of it.

- `Session::forget` (src/session.rs) forgets the account and the secrets on every failure. A failure drops the client it ran on, the raw one whole; a refusal drops none.
- `Client::renew` and the profile numbering it needed are gone.
- tests/raw_session.rs: its scripted server now finds the message flagged, so the unified command between two raw ones succeeds; the test of a failed raw command asserts that every raw session goes.
- Unlike v3.0.0, which kept one client per raw backend, a failed `smtp raw` loses the mailbox `imap select` selected; a failed unified command keeps it.

Capabilities moved: [repl](../spec/repl.md), "A failure has the configuration read again" added, "A session connects once", "A session holds two clients" and "A session can be kept alive" changed.
