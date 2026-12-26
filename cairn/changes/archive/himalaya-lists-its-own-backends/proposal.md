---
cairn: change
id: himalaya-lists-its-own-backends
status: landed
created: 2026-12-21
---

# Himalaya lists its own backends

The family gains contacts and calendars (io-pim cairn/changes/the-family-on-endpoints): io-pim-backends' `BackendKind` now names CardDAV, CalDAV, vdir and Google People, io-pim has their error codes, and io-pimdir resolves the account of a store per domain. Himalaya listed `BackendKind::ALL` and `COMPILED`, so a contacts backend would have shown in `--backend` and passed its parser. Nothing a user sees may change.

## What

- `BACKENDS` and `COMPILED` (src/unified/backend.rs): the backends Himalaya serves, and those of them the build compiles, read everywhere `BackendKind::ALL` and `BackendKind::COMPILED` were.
- The matches on `BackendKind` end on a wildcard: none reaches it, each kind coming from `BACKENDS`, and its answer is true of any backend of another domain (no block, nothing declared, its own name).
- The match on `PimErrorCode` names every code a mail capability fails with, the uncoded ones included, then ends on a wildcard printing `null`, for the codes of contacts and calendars. The cost: a mail code io-pim adds later prints `null` until it is named.
- `PimdirPimSession::account(PimDomain::Mail)` is asked as soon as the store opens (`Client::open`, the unified commands through `Client::enter`, `account check`, `account capability`), since the binding now resolves it on the first read: a store of several mail accounts is still refused before a command reads its input.
- `item-duplicate` and `body-pending`, new in io-pim, map to Himalaya's codes of these names, which those failures already printed.
