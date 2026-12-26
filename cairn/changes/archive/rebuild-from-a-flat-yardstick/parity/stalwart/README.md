---
cairn: change
id: rebuild-from-a-flat-yardstick
part: stalwart
---

# Local Stalwart for Himalaya comparisons

A Stalwart v0.16 (`stalwartlabs/stalwart:v0.16-alpine`) in the rootless Docker container `himalaya-cmp-stalwart`, one user, every protocol in cleartext on a high host port. Set up on 2026-12-15.

| What | Host address | Container port |
| --- | --- | --- |
| JMAP session (HTTP, also admin) | `http://localhost:28080/jmap/session` | 8080 |
| IMAP (cleartext, PLAIN allowed) | `127.0.0.1:21143` | 993, its implicit TLS turned off |
| SMTP submission (cleartext, PLAIN/LOGIN) | `127.0.0.1:21465` | 465, its implicit TLS turned off |
| ManageSieve (cleartext, PLAIN, STARTTLS offered) | `127.0.0.1:21190` | 4190 (mapped since 2026-12-20: recreate an older container with stop.sh, start.sh, seed.sh) |

- User: `test@pimalaya.org`, password `P!malaya-test-2026` (a local fixture; Stalwart refuses weak passwords).
- Admin: `admin` / `test` (recovery admin, `STALWART_RECOVERY_ADMIN`).
- JMAP runs over plain HTTP: `STALWART_PUBLIC_URL=http://localhost:28080` makes the session name `http://localhost:28080/jmap/` as `apiUrl`, and Himalaya's `jmap.server` accepts an `http://` URL (`parse_jmap_server` in /home/soywod/code/pimalaya/himalaya/src/pim/jmap.rs allows `http` and `https`). No certificate, no pasta.
- `/.well-known/jmap` answers `307` to `/jmap/session`; Himalaya follows no redirect, so the config points at `/jmap/session` directly.
- Data lives in the container: it survives `docker stop`/`start.sh`, not `stop.sh`.

## Files

- start.sh: starts or reuses the container. A running container whose user logs in is reused, a stopped one is started, otherwise a fresh one is created and provisioned over Stalwart's JMAP management API (`x:Domain/set`, `x:Account/set`, `x:NetworkListener/set` on `imaps` and `submissions`, `x:Imap/set` allowPlainTextAuth, `x:MtaStageAuth/set` PLAIN/LOGIN off port 25, `x:Http/set` rate limits raised to 100,000 requests a minute, `x:SystemSettings/set` hostname `stalwart.localhost`), then restarted so the listeners rebind. Provisioning responses land in provision.json.
- stop.sh: removes the container and its data.
- seed.sh: runs seed.py (python3 imaplib through `nix-shell -p python3`) which APPENDs 19 messages; it refuses a non-empty INBOX unless given `--force`. Message-IDs (`<seed-NN@seed.pimalaya.test>`, the thread root aside) and MIME boundaries are fixed, so two seeds store the same bytes.
- himalaya.toml: accounts `st-imap` (IMAP + SMTP, PLAIN, `raw` password) and `st-jmap` (JMAP, HTTP Basic).
- parity-stalwart.py: Himalaya v3 against the io-pim binary, every unified command over IMAP and SMTP (config-imap.toml, msgs/) and over JMAP (config-jmap.toml, msgs-jmap/), plus every raw `imap`, `smtp` and `jmap` subcommand and `account check` over the accounts and their session variants (SASL mechanisms or JMAP credentials, secret commands, TLS, STARTTLS, scheme, proxy and socket errors) in config-imap.toml and config-jmap.toml; its docstring lists what it compares and normalizes. parity-imap.sh and parity-jmap.sh run it for one protocol; arguments are case filters. Outputs land in /tmp/claude-1000/s/000664943403/scratchpad/stalwart-parity/out (`<proto>-<n>.v3`, and `.new` when different). The scripts run from the scratch copy /tmp/claude-1000/s/000664943403/scratchpad/stalwart, which the driver refreshes from this folder, so provision.json and stalwart-config.json stay out of the repository.
- parity-sieve.py: Himalaya v3 against the io-pim binary on the ManageSieve listener (config-sieve.toml), every `sieve` subcommand, text and JSON, with its errors and the session variants (SASL mechanisms, secret commands, TLS, STARTTLS, cleartext authentication, scheme, proxy and socket errors), plus `account check`, `account capability` and `vacation` on accounts holding a sieve block and a REPL session; it compares the server's scripts afterwards and resets them itself, so it needs no fresh container. Added on 2026-12-20. Outputs land next to the others (`sieve-<n>.v3`, and `.new` when different).

## Seeded content

| Mailbox | Role | Messages |
| --- | --- | --- |
| INBOX | inbox | 12 (3 pages at page size 5) |
| Sent Items | sent | 2 |
| Drafts | drafts | 1 (`\Draft`) |
| Deleted Items | trash | 1 (`\Seen \Deleted`) |
| Archive | archive (created with `USE (\Archive)`) | 2 |
| Archive/2024 | none (nested) | 1 |
| Junk Mail | junk | 0 |

INBOX covers: dates from 2025-01-06 to 2025-12-01 across offsets -0700 to +0900; flags `\Seen`, `\Answered`, `\Flagged`, keyword `$Important`, unseen ones; a two-message thread (`In-Reply-To`/`References`); Cc and multiple To; `Reply-To` and `List-Id`; a multipart/alternative text+HTML; a PDF attachment (`invoice-2025-031.pdf`); an RFC 2047 B-encoded subject (`Réunion du café ☕ demain à 9h`) and a Q-encoded From name (`Zoé Lefèvre`); a very long subject.

## Usage

```sh
cd /tmp/claude-1000/s/000664943403/scratchpad/stalwart
./start.sh   # idempotent
./seed.sh    # once per fresh container
./stop.sh
# back to the 12-message baseline after a send test:
./stop.sh && ./start.sh && ./seed.sh
```

Docker defaults to `DOCKER_HOST=unix:///run/user/1000/docker.sock` in the scripts.

## Verified on 2026-12-15

Binaries: /tmp/claude-1000/s/000664943403/scratchpad/himalaya-ref-smtp (`+imap +maildir +rustls-ring +smtp`) and /tmp/claude-1000/s/000664943403/scratchpad/himalaya-ref-jmap (`+imap +jmap +maildir +rustls-ring +smtp`, built 2026-12-15 with `CARGO_INCREMENTAL=0 nix develop --command cargo build --no-default-features --features rustls-ring,imap,smtp,maildir,jmap`), both `heads/coroutine-v2, rev 673b7e8`. Dates below show in the local timezone (+0100).

```sh
H=/tmp/claude-1000/s/000664943403/scratchpad/himalaya-ref-smtp
$H -c himalaya.toml -a st-imap mailbox list
```

```
Account:  st-imap (imap)

Archive        archive  Archive
Archive/2024   -        Archive/2024
Deleted Items  trash    Deleted Items
Drafts         drafts   Drafts
Inbox          inbox    Inbox
Junk Mail      junk     Junk Mail
Sent Items     sent     Sent Items
```

```sh
$H -c himalaya.toml -a st-imap envelope list
```

```
Account:  st-imap (imap)
Mailbox:  inbox
Page:     1, envelopes 1 to 12, the last

12  *     2025-12-01 08:00  Carol Lee      Latest unread message
11  *     2025-11-25 09:45  Alice Martin   A message with a very long subject line that goes on and on to test truncation in envelope listings
10    !   2025-10-19 00:30  Bob Durand     Server maintenance window
9         2025-09-01 11:00  Alice Martin   Holiday schedule
8   *     2025-08-13 05:00  Carol Lee      Lunch on Friday?
7         2025-06-30 20:11  Bob Durand     Quarterly numbers
6         2025-05-01 09:00  Pimalaya News  Pimalaya newsletter, May 2025
5   *     2025-04-10 18:20  Zoé Lefèvre    Réunion du café ☕ demain à 9h
4   * !   2025-03-14 17:45  Carol Lee      Invoice 2025-031 attached
3         2025-02-05 08:02  Alice Martin   Re: Project kickoff
2    R    2025-02-04 20:30  Bob Durand     Project kickoff
1         2025-01-06 09:15  Alice Martin   Welcome to the test account
```

`envelope list -s 5 -p 3` gives envelopes 11 to 12 (ids 2 and 1), `-m Archive/2024` the nested message.

```sh
printf 'From: Test User <test@pimalaya.org>\nTo: test@pimalaya.org\nSubject: Sent by himalaya over SMTP\nDate: Tue, 15 Dec 2026 21:00:00 +0100\n\nHello from the verification run.\n' > send-test.eml
$H -c himalaya.toml -a st-imap message send send-test.eml
```

```
Message successfully sent
```

Exit 0; a few seconds later `envelope list -s 3` shows `13  *  2026-12-15 21:00  Test User  Sent by himalaya over SMTP` on top of INBOX. No copy lands in Sent Items (`message.send.save-copy` is unset). The baseline was then reset (stop, start, seed).

```sh
J=/tmp/claude-1000/s/000664943403/scratchpad/himalaya-ref-jmap
$J -c himalaya.toml -a st-jmap mailbox list
```

```
Account:  st-jmap (jmap)

h  archive  Archive
c  junk     Junk Mail
i  -        2024
d  drafts   Drafts
e  sent     Sent Items
a  inbox    Inbox
b  trash    Deleted Items
```

```sh
$J -c himalaya.toml -a st-jmap envelope list
```

```
Account:  st-jmap (jmap)
Mailbox:  inbox
Page:     1, envelopes 1 to 12, the last

bqaaaaam  *     2025-12-01 08:00  Carol Lee      Latest unread message
bmaaaaal  *     2025-11-25 09:45  Alice Martin   A message with a very long subject line that goes on and on to test truncation in envelope listings
biaaaaak    !   2025-10-19 00:30  Bob Durand     Server maintenance window
beaaaaaj        2025-09-01 11:00  Alice Martin   Holiday schedule
baaaaaai  *     2025-08-13 05:00  Carol Lee      Lunch on Friday?
2aaaaah         2025-06-30 20:11  Bob Durand     Quarterly numbers
yaaaaag         2025-05-01 09:00  Pimalaya News  Pimalaya newsletter, May 2025
uaaaaaf   *     2025-04-10 18:20  Zoé Lefèvre    Réunion du café ☕ demain à 9h
qaaaaae   * !@  2025-03-14 17:45  Carol Lee      Invoice 2025-031 attached
iaaaaad         2025-02-05 08:02  Alice Martin   Re: Project kickoff
iaaaaac    R    2025-02-04 20:30  Bob Durand     Project kickoff
eaaaaab         2025-01-06 09:15  Alice Martin   Welcome to the test account
```

## Things to know when comparing outputs

- JMAP `mailbox list` order is not stable: two runs on the same data printed the mailboxes in different orders; sort before diffing.
- JMAP mailbox names are leaves (`2024`, not `Archive/2024`) and JMAP ids differ per fresh container (they matched across the two seedings here, but do not rely on it).
- The attachment marker `@` shows on the invoice over JMAP, not over IMAP.
- Stalwart 0.16 matches no IMAP `SEARCH HEADER Message-ID` (known since 2026-11-08).
- A `message send` test adds to INBOX: reset with `./stop.sh && ./start.sh && ./seed.sh` before a comparison.
- A `UID COPY` or `UID MOVE` of several messages assigns the target UIDs in an order that changes from run to run of one binary (v3 against v3 differs); UIDVALIDITY is drawn per mailbox at each seed.
- The SMTP EHLO reply announces `FUTURERELEASE 604800 <time>`, seven days from now, so a raw `EHLO` differs by the second.
- Delivered messages carry two DKIM signatures whose keys are drawn per container, and their `t=` time.
- The default HTTP rate limits (1,000 authenticated and 100 anonymous requests a minute) answer `429` within a minute of parity reads; start.sh raises them.
- Never send to an outside domain: Stalwart looks the domain up (DNS) and bounces. Replies take `--to test@pimalaya.org`.
