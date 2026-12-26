---
cairn: delta
change: two-clients-one-session
---

## ADDED Requirements

### Requirement: A session holds two clients
A session SHALL hold one client for the unified commands and one for the raw ones, each an App over the account's `PimBackends`, each endpoint opening its session the first time a command reaches it. A raw command failing SHALL close the session of its own backend alone.

#### Scenario: A raw selection stays
- GIVEN a REPL where `imap select Spam` ran, then `envelope list -m Archive`
- WHEN `imap expunge Spam --no-select` runs
- THEN Spam is purged and Archive is untouched

## MODIFIED Requirements

## REMOVED Requirements
