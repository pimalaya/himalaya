---
cairn: change
id: rebuild-from-a-flat-yardstick
part: v3-bugs
---

# Potential v3 bugs

Himalaya v3 is the reference of the migration: these are reproduced as v3 does them, and kept here for a later change. None is fixed by the migration.

- JMAP `mailbox list` follows the server's order, which Stalwart changes on each restart; RFC 8621 sorts by (sortOrder, name). Found 2026-12-15.
- JMAP `message send` with `save-copy` files two copies in Sent: the submission's onSuccessUpdateEmail moves the sent email there, then Himalaya imports a second one. Found 2026-12-15.
- Gmail's label patch maps `\Draft` to `DRAFT` on add and remove although its doc says Draft is dropped; unreachable, the capability table refuses `flags.draft` for Gmail. Found 2026-12-16.
- Withdrawn 2026-12-16: IMAP `message add` does not trust `APPENDUID 0`. imap-codec reads no UID 0 (NonZeroU32), in v3 as in the binding, so both fall back to a Message-ID search; io-imap's `an_appenduid_naming_uid_0_is_not_read_and_the_uid_is_searched` pins it.
- IMAP `message add` fails when the id lookup fails after a successful APPEND, although the message is stored, so a retry duplicates it. Found 2026-12-16.
- `message read --seen` on JMAP ignores an `Email/set` refusal of `$seen` yet prints `\Seen` among the flags; Maildir and mbox do the same with an item error of their seen write. Found 2026-12-16.
- The mbox not-found text "not found in mbox {path}" leaves the path unquoted, unlike every other backend. Found 2026-12-16.
- `attachment download` refusals "No part with id ..." and "No attachment with id ..." carry no code and print `null`. Found 2026-12-16.
- Graph `envelope list` computes `$skip` with a wrapping multiplication, so a huge page wraps around. Found 2026-12-16.
- JMAP search lowers `mid:` to `NOT` of an empty condition, which matches nothing. Found 2026-12-16.
- Gmail search's `next_day` date step panics at the end of the calendar. Found 2026-12-16.
- The search query lowering keeps an `expect("an operator joins two operands or more")` on a production path. Found 2026-12-16.
- mbox `mailbox create Sub --parent Nope` with no mailbox `Nope` creates the directory `Nope` and the mbox `Nope/Sub` and succeeds, where Maildir and pimdir refuse the missing parent. Found 2026-12-16.
- pimdir `mailbox create` on a store whose source declares `collection.create` as `none` says "The sources of this store declare no capabilities", although they declare some. Found 2026-12-16.
- A malformed encoded word in a display name (`=?utf-8?Q?B=C3=A9a b?=`) is decoded on Maildir and mbox but printed raw on pimdir (io-pimdir's summary). Found 2026-12-16.
- Maildir, mbox and pimdir write failures (permission denied) and the Maildir "it holds `Work/Sub`" refusal print `code: null` in JSON. Found 2026-12-16.
- JMAP `message copy` onto the mailbox the message is in prints "1 message(s) successfully copied" although nothing is copied (the mailbox id is already set; INBOX keeps 12 messages), where IMAP passes the server's refusal and `message move` treats its own mailbox as a no-op. Found 2026-12-16 on Stalwart.
- IMAP flag writes send a flag's raw spelling in STORE while SEARCH sends its canonical IANA spelling. Found 2026-12-16 by the binding unit tests.
- Graph's per-item text "Graph refused the message with status N" looks unreachable: the batch parser always fills a message ("unknown Microsoft Graph API error", or "null" without a body). Found 2026-12-16 by the binding unit tests.
- `imap id --json` prints the server's parameters in an order drawn on each run (a `HashMap` in `ImapIdOutput`), where the text form sorts them. Found 2026-12-16 on Stalwart.
- `smtp send --notify`, `--ret` and `--envid` read DSN from the EHLO before AUTH and send no EHLO after it, so a server announcing DSN only to an authenticated client (Stalwart) is refused with "SMTP server does not announce DSN". Found 2026-12-16 on Stalwart.
- A Maildir store whose root cannot be read (mode 000) passes `account check` (`ok: true`) and `maildir list` prints an empty listing with exit 0 and no warning: the root's read failure is an unreadable-folder item error, which both drop, where the unified `mailbox list` exits 3 and the check's doc says a store the listing cannot walk fails. Found 2026-12-16 by the raw parity cases.
- Raw `mbox rename` and `mbox delete` of a missing mbox print "Mbox rename failed: {path} not found" with `code: null`, where the raw message and flag commands and every raw `maildir` command code a missing mailbox `mailbox-not-found`. Found 2026-12-16 by the raw parity cases.
- A Gmail or Graph token command that prints nothing is taken as a token: the request goes out with `Authorization: Bearer ` and fails at the provider, where an empty token could be refused before connecting. Found 2026-12-16 by parity-http.py.
- `msgraph attachments create <id> <path>` on a missing file prints "No such file or directory (os error 2)" without the path. Found 2026-12-16 by parity-http.py.
- A pimdir store whose `pimdir.db` is read-only (mode 400) passes `account check` (`ok: true`), although its probe takes the database's write lock and every staged write then fails with "attempt to write a readonly database"; a read-only store directory fails the check. Found 2026-12-17 by the raw parity cases.
