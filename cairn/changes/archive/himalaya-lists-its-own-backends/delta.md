---
cairn: delta
change: himalaya-lists-its-own-backends
---

## ADDED Requirements

### Requirement: Himalaya lists its own backends
The backends Himalaya serves SHALL be its own list, `BACKENDS` (src/unified/backend.rs): IMAP, JMAP, Gmail, Microsoft Graph, Maildir, mbox, pimdir, SMTP and ManageSieve, in that order, `COMPILED` those of them the build compiles. `--backend`, its help, `account list`, `account check`, `account capability` and the refusals naming the supported backends SHALL read these, never io-pim-backends' `BackendKind::ALL` nor `BackendKind::COMPILED`, which name the backends of contacts and calendars too.

#### Scenario: A contacts backend is unknown
- GIVEN io-pim-backends naming a CardDAV backend
- WHEN `himalaya --backend carddav mailbox list` runs
- THEN clap refuses the value as any unknown one, listing the nine backends above

## MODIFIED Requirements

### Requirement: pimdir reads one account
The rest unchanged, after the refusal of a store where several accounts hold mail: the account SHALL be resolved as the store opens, before a command reads its input or anything of the store, asking io-pimdir for the account of mail (`PimdirPimSession::account`).

## REMOVED Requirements
