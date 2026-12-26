---
cairn: delta
change: a-failure-reads-the-configuration-again
---

## ADDED Requirements

### Requirement: A failure has the configuration read again
A command that fails, a partial outcome included, SHALL forget the account and every secret read by command, so the next command needing the account reads the configuration again: a password corrected in the file after a refused login is used without restarting the REPL or the MCP server. It SHALL close and drop the client it ran on, the raw one whole, every backend it connected included, and leave the other alone, on the configuration it was built from until a failure of its own: the mailbox a raw `imap select` selected outlives a failed unified command. A command refused before it ran (commands, "An unserved verb is refused before connecting") SHALL forget the account the same way and drop no client. The tools an MCP server lists, and the account it names, SHALL stay those of its start.

#### Scenario: A corrected password
- GIVEN an MCP server or a REPL whose IMAP block holds a wrong `password.raw`, a listing refused by the server
- WHEN the file is corrected and the listing runs again, unified (`mailbox list`) or raw (`imap list`)
- THEN it logs in with the corrected password and lists the mailboxes

## MODIFIED Requirements

### Requirement: A session connects once
The rest unchanged: the account SHALL be loaded when a command needs it and kept until one fails, and a command that fails SHALL drop its client and forget the account as the requirement above says.

### Requirement: A session holds two clients
A session SHALL hold one client for the unified commands and one for the raw ones, both over the account's `PimBackends` on an `App` of their own, so that the mailbox a raw command selects is the one the next raw command acts on, whatever a unified command selected in between. The raw client SHALL ignore `--backend`. A block that does not translate SHALL fail each raw command of its own backend, and no other.

#### Scenario: A raw selection stays
- GIVEN a REPL where `imap select Spam` ran, then `flag add -m Archive --flag seen 5`
- WHEN `imap expunge Spam --no-select` runs
- THEN `EXPUNGE` is sent on the connection where Spam is selected, Archive untouched

#### Scenario: A unified failure
- GIVEN a REPL where `imap select Spam` ran, then `flag add -m Nope --flag seen 5` failed
- WHEN `imap expunge Spam --no-select` runs
- THEN `EXPUNGE` is sent on the connection where Spam is selected

#### Scenario: A failure on another backend
- GIVEN a REPL where `imap select Spam` ran, then `smtp raw -- NOOP` failed to connect
- WHEN `imap expunge Spam --no-select` runs
- THEN it runs on a new IMAP connection, where no mailbox is selected, and fails, Spam untouched

### Requirement: A session can be kept alive
The rest unchanged: a keepalive that fails SHALL forget the account too.

## REMOVED Requirements
