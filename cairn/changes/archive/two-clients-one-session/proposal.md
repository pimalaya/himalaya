---
cairn: change
id: two-clients-one-session
status: landed
created: 2026-12-21
---

# Two clients in one session

`Session` (src/session.rs) lists one slot per protocol, nine of them, each opened by its own `*_account_open` function, while io-pim's `PimBackends` already holds one endpoint per backend with its configuration, secret and session. The slots come from v3, where each protocol had a client of its own. Owner ruling 2026-12-21: drop them, after the review of 2026-12-20 is pushed and repinned.

## Shape

```rust
pub struct Session<'a> {
    pub source: AccountSource<'a>,
    pub backend: Option<BackendKind>,
    pub memo: PimMemo,
    pub unified: Option<Client>,
    pub raw: Option<Client>,
}
```

Both clients are the same type: the App, the account's `PimBackends`, the error of each block that does not translate and the network tables, as `Unified` holds them today. An endpoint opens its session the first time a command reaches it.

`Kept`, `RawClient`, the nine slots and the nine `*_account_open` functions go. A raw command takes its endpoint from the raw client's backends, by kind.

## Why two clients and not one

Some raw IMAP commands act on the mailbox already selected (`imap expunge`, `envelope search`, `sort`, `thread` with `--no-select`). Over one session, a unified command between two of them selects another mailbox: `imap select Spam`, `envelope list -m Archive`, then `imap expunge Spam --no-select` would purge Archive.

## Points to settle in the code

- SMTP: `smtp send` reads the EHLO capabilities (DSN), which the binding drops. io-smtp's `SmtpSession` keeps them.
- ManageSieve: the raw client widens its App's read buffers for the largest script. The raw client's App takes these buffers, once a sieve command reaches it.
- A failed raw command closes the session of its backend alone, as each slot does today, not the others.
- `--backend` filters the unified commands only: the raw client is built with no filter.
- A block that does not translate fails the raw commands of its own backend only (`broken`), with today's error; a missing block keeps its error too.
- The raw client reads `clientCert`, TLS and proxy from the profile of its endpoint, registered when a command first reaches it.

## Gate

Tests, clippy over every feature set, and the raw cases of the parity suites (Stalwart IMAP, JMAP and sieve, local, HTTP) with no difference beyond those accepted on 2026-12-20.
