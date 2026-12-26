---
cairn: log
change: regressions-against-v3-0-0
landed: 2026-12-21
---

# Regressions against v3.0.0

Three regressions of the endpoints branch against v3.0.0 are fixed, none released, so the changelog says nothing of them.

- JMAP, Gmail and Graph resolve mailbox names once per session again (io-jmap, io-gmail, io-msgraph, io-pim).
- An unreadable Maildir message or folder tells its reason in `sources` again (io-maildir).
- `account capability` (src/account/capability.rs) answers for the other backends when a pimdir store cannot be read, unless that store holds the mail; tests/account_capability.rs.

The changelog gains two lines the comparison found missing: when a session reads its configuration, and the host of Gmail's batches. Capability moved: [commands](../spec/commands.md), "Unified mailbox writes" and "An account lists what it serves" changed.
