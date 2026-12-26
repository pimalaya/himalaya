---
cairn: change
id: regressions-against-v3-0-0
status: landed
created: 2026-12-21
---

# Regressions against v3.0.0

## Why

A comparison of the endpoints branch with the v3.0.0 release found three regressions Himalaya or its bindings hold:

- JMAP, Gmail and Graph listed the mailboxes again at each name resolved, where v3.0.0 kept them per client (left open by rebuild-from-a-flat-yardstick, "Divergences from v3 to settle in the parity phase").
- An unreadable Maildir message or folder lost its reason from `sources`.
- `account capability` failed whole when a pimdir store beside another storage could not be read.

## What

- The bindings keep the list in the session they are lent, with v3.0.0's freshness: forgotten by a write of the binding, and by the failure of a command, which closes the session.
- io-maildir gives the whole chain of the failure.
- `account capability` answers for the other backends; the capabilities routed to the store read `none` with its error, where v3.0.0 said `none` alone. A store holding the mail still fails the command.
