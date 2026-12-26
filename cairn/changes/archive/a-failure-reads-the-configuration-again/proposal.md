---
cairn: change
id: a-failure-reads-the-configuration-again
status: landed
created: 2026-12-21
---

# A failure reads the configuration again

In v3.0.0 each client read the configuration as it was built, and a failed command dropped its client, so a password corrected after a refused login was used by the next command of a REPL or MCP session. Since the session keeps one account for every client (ae0e3942, unreleased), it went on with the wrong password until restarted.

## What

- `Session::forget` drops the loaded account and the secrets; `Command::execute` calls it on every failure, where it cleared the secrets alone, and `Session::keep_alive` on its own.
- A failed command drops the client it ran on, the raw one whole, and leaves the other alone. `Client::renew`, which built one backend again inside the raw client, goes, and with it the numbering of the profiles of a backend built twice.
- A command refused before it ran drops no client, as before.

## Cost

- A failure on one raw backend has the others connect again, so a failed `smtp raw` loses the mailbox `imap select` selected, where v3.0.0 kept one client per backend: a later `--no-select` fails rather than act on another mailbox.
- The REPL and the MCP server load the account as they start, so a file edited before the first command is read after a failure only, where v3.0.0 read it at the first command.
