---
cairn: change
id: rebuild-from-a-flat-yardstick
part: journal
---

# Journal

Code lines are prodcount.py's lexer (no blanks, no comments, doc comments excluded).

## 2026-12-15, step 0

Everything edited since the catalogue commit restored to HEAD in himalaya, io-pim, io-imap and io-maildir (owner grant); examples/flat.rs and its `[[example]]` kept. Baseline, Himalaya production Rust: master 36,259, coroutine-v2 HEAD (catalogue) 29,847.

## 2026-12-15, step 1

flat.rs: one `PimError { code, text }`, a `#[repr(u16)]` `PimErrorCode` with a kebab-case name, a `Result` alias; `anyhow` left only in `main`. 176 to 225 lines (+49, the error). Clippy clean, smoke run unchanged, the no-backend case prints `Error: unconfigured: no backend`.

## 2026-12-15, step 2

examples/flat/{main,pim,imap,maildir}.rs, each module standing for a crate (imap and maildir use only `crate::pim` and io-* crates). 225 to 257 lines: main 101, pim 65, imap 73, maildir 18. Overhead +32: imports +14, `mod` +3, the library `ImapConfig` +6 (ruling e), its hand conversion +5, a bound folded by rustfmt +3, the `allow` +1. Generic params, `pub` and inline bounds cost no line.

- Trait generic over the vocabulary (`PimMailboxList<V>`): each binding puts its own bound on its impl, the contract names none; a generic method would force the union of every binding's bounds onto the trait.
- The secret (`pim_secret`, bound `Yields<ProcessExec>`) sits in the contract: lazy inside the session opening, shared by every password binding.
- Budget per layer, from here on: a line is added only for a behaviour with its test.

## 2026-12-15, step 3a (Maildir)

Root check first (`maildir_root_check`), the root named `INBOX` or `.` (a top-level inbox folder), role `inbox` on the inbox only, rows sorted by name, no counts, an unreadable folder an item error `mailbox-unreadable` "Cannot read the Maildir folder" with its source. Contract: `PimMailbox { id, name, role, total, unread }`, `PimMailboxRole` (io-pim's roles), `PimErrorCode::MailboxUnreadable = 6`, `PimError.source: Option<String>` (Himalaya prints `sources` in JSON item errors), `PimMailboxes { mailboxes, errors: Vec<(String, PimError)> }` as the partial success type (ruling d). Three tests on a real temp directory through a test-local `app! { fs: io_fs_std; }`, each seen failing when its behaviour is broken.

Lines, production: 257 to 328 (main 106, pim 90, imap 80, maildir 52); tests 113. Reference for the same behaviours: io-maildir binding 68 (to 52 here), io-pim contract 260 (to 90 here, secret included).

Left to step 4: Himalaya prints `code: null` for the missing root and other uncoded errors (codes `unsupported`, `unconfigured`, `secret`, `session`, `backend` map to null); exit 3 on a partial success.

## 2026-12-15, step 3b (IMAP listing)

`LIST "" "*"`, `\Noselect` rows left out, INBOX listed with id and name `Inbox` and role `inbox` (as the reference), other roles the first known special-use attribute (`\Subscribed` excluded, `spam` read as junk); with `counts`, `STATUS (MESSAGES UNSEEN)` per selectable mailbox; a refused STATUS an item error "Cannot count the messages" (`mailbox-not-found` on TRYCREATE or NONEXISTENT, else `mailbox-unreadable`, the command error as source); an undecodable STATUS or LIST line an item error, the LIST one without id; a STATUS failing without a server answer fails the listing. Contract: `counts: bool` on the method, `PimErrorCode::MailboxNotFound = 7`, item error id `Option<String>` (the reference prints errors without id), `PimMailboxRole::Other` dropped with `known(&str)` in place of `parse` (nothing produces or reads `Other` on mailbox list; back with a reader if a backend needs it). STATUS takes the LIST row's mailbox instead of reconverting the id, which removes the `MailboxInvalid` path. Seven hand-driven tests (copied `Hand` driver, test-local `vocab!`; dev-dependency `io-random` for `RandomBytes`), each seen failing when its behaviour is broken.

Lines, production: 328 to 410 (imap 140, pim 109, main 109, maildir 52); tests 301. Reference: the IMAP listing 198 (100 here), contract additions 32 (19 here).

## 2026-12-15, step 3c (IMAP session, secret, config)

The session (io-imap `client::ImapSession`) is kept unless a stream failure lost it; a lost one is closed and opened again on the next call; a refused start closes its stream and forgets the refused secret; a unix socket skips SASL and never runs the secret command. Contract: `PimSasl` (anonymous, login, plain, oauthbearer, xoauth2, scram-sha-256) with `PimSaslUser { username, secret }` and `creds(io, host, port)` to io-sasl, shared by the future SMTP and Sieve bindings; `PimSecret { Raw, Command { argv, memo } }`, the memo a `Mutex<HashMap<argv, SecretString>>` shared by an account: a closed enum, not the reference's `PimSecret<V>` trait and macro. Library `ImapConfig { transport, session, sasl }`; the ID parameters resolved by the app into `session.auto_id`. Not reproduced: NOOP and LOGOUT (no Himalaya caller), lent sessions. Six hand-driven tests (kept session, lost and reopened, memo shared, refused secret forgotten, config on the wire, unix without SASL), each seen failing when broken.

Lines, production: 410 to 639 (pim 210, imap 172, main 205, maildir 52); tests 498. Reference for the same behaviours: library 363 (165 here), app 275 (97 here, an interim TOML of the example's own that step 4 replaces with Himalaya's config types).

Left to step 4: the NetView from `tls`/`proxy`, the read buffer bound, `parse_imap_server` texts, the secret error text, the source chain of session errors (`PimError.source`), Himalaya dropping the catalogue on a lost session versus the backend's own reopen.

## 2026-12-15, step 4 (Himalaya's mailbox list)

main.rs is now Himalaya's `mailbox list` on the rebuilt core: pimalaya-cli flags (`-c`, `-a`, `--json`, `--counts`), `himalaya::config` loaded as is and converted by hand into `MaildirStore` and the library `ImapConfig` (`parse_imap_server`, `from_url`, STARTTLS, SASL-IR, ALPN, the canned ID, `pim_sasl`), secrets resolved ahead as Himalaya does and put in the account memo, the NetView from `himalaya::net::view`, the read buffer bound per backend, role aliases rewritten on `PimMailbox` (Maildir spellings through `maildir_resolve`), app-side serde output types converted by hand, codes mapped (`mailbox-unreadable`, `mailbox-not-found`, the rest null), exit 3 on a partial success. Contract: `PimError.sources: Vec<String>` with `PimError::caused(code, &dyn Error)` (Himalaya prints the cause chain), `ROLES` table shared by `known` and `name`, `Unconfigured` removed (a storage enum refuses the empty account at build time).

- (f) dispatch by hand: `enum Storage { Imap, Maildir }` and a four-line `match` per capability; a macro is re-measured at three capabilities.
- (g) `app.run(|io| storage.mailbox_list(io, counts))`: one call site, an extension trait would add a trait and an impl per capability and remove no caller line.
- A lost IMAP session is reopened by the backend (step 3c); Himalaya's rebuild of the whole catalogue when lost (src/cli.rs:241-248: config read again, secret commands run again, App rebuilt) is no longer needed.

Parity: 24 offline cases (parity/parity.sh and parity/config.toml in this change; scratch paths) print the same bytes as the `himalaya` binary built with `rustls-ring,imap,maildir`, stdout, stderr and exit status: plain and JSON, counts, root `INBOX` and `.`, Maildir++, role aliases, a tab in a name, a missing root, an unreadable folder (exit 3), a missing unix socket, a bad scheme, a refused connection, a failing secret command, an empty account, an unknown account. Five tests in main.rs pin the decisive ones with the binary's bytes, each seen failing when broken (nine breaks). The IMAP rendering test follows list.rs's unit test format (no offline IMAP server).

Lines, production: 639 to 782 (main 320, pim 231, imap 179, maildir 52); tests 702. Himalaya-side reference for the same command, reused modules excluded: about 562 (list.rs 78, catalogue parts, role aliases, `run_shared`), against main.rs 320.

Not reproduced: `backend-not-built` for a backend left out of the build, `-b/--backend`, `--log-level`, the first-run welcome, capability refusals, subcommand aliases; NOPERM and OVERQUOTA codes (`permission-denied`, `quota-exceeded`) need a code set by the binding, the contract carrying text only; LIST failures carry no causes yet. Tests live in the example, not tests/.

## 2026-12-15, step 5a (envelope list)

Himalaya's `envelope list` on the core, IMAP and Maildir: `-p`, `-s` (0 for every message), `--page-token`, the `envelope.list` page size and date settings, IMAP's window counted back from EXISTS and Maildir's in-memory date order, the five printed columns (`-r` for recipients), plain and JSON output, `--has-attachment` (BODYSTRUCTURE on IMAP), Maildir dovecot keywords and the keywords header, `-m` through `Account::resolve_mailbox` and role aliases, an IMAP role resolved through LIST, a refused SELECT or an unknown Maildir name as `mailbox-not-found`, item errors (unreadable and headerless Maildir files on page 1, partial FETCH lines) and exit 3. `envelope list` takes no query (that is `envelope search`).

Contract: `PimEnvelope`, `PimAddress`, `PimFlag { raw, iana }` with an 11-flag table, `PimEnvelopes { envelopes, more, total, errors }` (the partial success type), `PimEnvelopeList<V>`, `MessageUnreadable = 8`, and the header, flag and part rules both bindings share (io-pim's mail modules cut down to what the listing reads). Mailbox resolution folded into each binding's listing, no resolve trait. Dispatch by hand costs 8 lines for mailbox list and 17 for envelope list (rustfmt splits the five-argument arms). 16 tests, each seen failing when broken.

Parity: 51 of 54 envelope cases and 24 of 24 mailbox cases identical (parity/parity-envelope.sh, store-envelope.sh, config-envelope.toml). The three differences, for the owner:
- Malformed encoded words: mime-rs `decode_text` decodes `=?utf-8?Q?a b?=` (white space inside) and keeps `=?utf-8?Q?a=4?=` (truncated escape) literal; io-pim's own decoder does the reverse. Matching means copying io-pim's decoder (55 to 70 lines); mime-rs looks right.
- An invalid `--page-token` on a failing IMAP account: Himalaya opens every backend before the command and prints the session error; the example validates the token first. The example's order looks better.
- Not covered by a case: mime-rs trims IMAP ENVELOPE strings, io-pim does not.
IMAP success paths rest on the hand-driven tests alone (no offline server).

Lines, production: 782 to 1,598 (pim 378, imap 445, maildir 225, main 550); tests 1,169. Reference for the same behaviours: at most 1,313 (Himalaya 223, io-pim 653 with flag and header counted whole, io-imap 304, io-maildir 133).

## 2026-12-15, step 5b (message send)

Himalaya's `message send` on the core, with a new SMTP binding (examples/flat/smtp.rs, io-smtp only): envelope from From, To, Cc and Bcc (Bcc stripped from the data), one session per send then QUIT, `recipient-refused` with the server reply cleaned, a failed DATA closing the stream, a refused sign-in forgetting the secret, no SASL on a unix socket, envelopes SMTP cannot carry refused before any I/O; the copy filed by IMAP APPEND (APPENDUID, else UID SEARCH on the Message-ID, TRYCREATE as `mailbox-not-found`) or a Maildir write into `cur/`, flagged `\Seen`; `--save`, `--no-save`, `save-copy`, aliases; input from an argument, a file or stdin, CRLF normalized; the receipt, JSON, the unfiled copy as an item error with exit 3; `capability-missing` refusals; one secret resolver per account shared by IMAP and SMTP.

Contract: `PimSubmit<V>`, `PimMessageAdd<V>`, `PimSent { Sent, Filed(id), Unfiled(PimError) }` with `pim_send` (send first, a failed copy never turns a sent message into a failure: ruling d), `MessageInvalid = 9`, `RecipientRefused = 10`; IMAP's role lookup became `resolve(io, mailbox)`, shared by envelope list and message add.

- (f) re-measured at three capabilities: hand dispatch 8 + 18 + 14 = 40 lines, a `macro_rules! dispatch` 12 lines plus 7 for its three uses = 19; main.rs 741 to 720. Break-even at two capabilities, better with each one: the macro is in.
- Lazy storage: an account whose IMAP is unreachable now sends, then reports the copy unfiled (exit 3), as Maildir does; Himalaya opens IMAP when it builds the catalogue and fails before sending. For the owner.

Parity against a reference built with `rustls-ring,imap,smtp,maildir` and a local aiosmtpd sink on 127.0.0.1 (parity/parity-send.sh, store-send.sh; the Maildir unique name normalized): 55 of 59 identical. Differences: the two lazy-storage cases above, the empty-account text not listing `smtp` (kept so the reference without SMTP still matches), and Himalaya's own control-character wording on addresses. Mailbox list 24 of 24 and envelope list 51 of 54 (unchanged) still identical.

Lines, production: 1,598 to 2,021 (main 720, pim 423, imap 478, maildir 255, smtp 145); tests 1,646. Reference for the same pieces: 1,080 (it also routes the pimdir queue, Graph and JMAP, which the example leaves out).

Left out: the REPL stdin check, MCP paths, the pimdir queue, Graph and JMAP and Gmail submission, `-b`, `--log-level`, the SCRAM server-error forget, STARTTLS and TLS SMTP paths untested.

## 2026-12-15, test fix and the run's end

The app tests of `message send` used a hand-written loopback SMTP server, a fake under GUIDELINES tests-002; replaced by a hand driver on `AppVocab` (network asks answered by hand, file system asks served by the real io-fs-std host) and rendering tests on built values with the binary's bytes; production unchanged, nine breaks each caught. The wiring of `run` for `message send` (save-copy resolution, the `\Seen` flag, the storage chosen, the SMTP net profile) is covered by parity/parity-send.sh only.

State: examples/flat holds mailbox list, envelope list and message send on IMAP, Maildir and SMTP; 2,021 production lines (main 720, pim 423, imap 478, maildir 255, smtp 145), 1,763 test lines, 52 tests, clippy clean; parity 24/24, 51/54, 55/59 against the binary. Against the reference for the same behaviours (HEAD's libraries and Himalaya parts): libraries about 1,300 for 2,625 (50%), app 720 for about 1,250 (58%).

Projection, extrapolated from three commands and three backends (HTTP backends not tried, pimdir out of scope): Himalaya at about 25,500 production lines (master 36,259, HEAD 29,847), the family libraries gaining about 7,000 instead of 14,049; Himalaya's src diff with master about as large as HEAD's on deletions (19,679 of 69,640 raw lines, 28%) with about 4,000 to 5,000 added instead of 6,234.

Not done in this run: "the rest by repetition" (the other commands, JMAP, Gmail, Graph, mbox, pimdir, Sieve). It waits on the owner's rulings on the seven parity differences and on the lazy storage opening.

## 2026-12-15, owner rulings on the run's differences

- The reference is Himalaya v3 (recent) unless its behaviour is a bug: the example aligns on the encoded-word decoder (Himalaya's own since v3, src/unified/message/header.rs on master, moved into io-pim by the catalogue commit; mime-rs `decode_text` differs on malformed words), on opening the storage before the send and on the session error before an invalid page token.
- The empty-account text and the address control-character wording: to come.
- `PimMailboxRole::Other` is not needed: the code system covers it.
- NOPERM and OVERQUOTA: not lost by design; io-imap's pim error maps every refused command's response code, the example's binding only reads the STATUS and SELECT codes so far. One helper used wherever a `NO` becomes a `PimError`.
- Encoded words (owner, later the same day): no copy of Himalaya's decoder into the contract; improve mime-rs's `decode_text` instead (adjacent words of one charset joined as bytes, the Windows-1252 fallback for raw 8-bit, malformed words as Himalaya reads them), as a separate change after this one. The two `-m Edge` parity differences stay until then.
- NOPERM and OVERQUOTA: to do in this change.

## 2026-12-15, closing the three commands

- NOPERM and OVERQUOTA: one helper `refusal_code` in the IMAP binding, used wherever a tagged `NO`/`BAD` becomes a `PimError` (LIST, SELECT, STATUS, FETCH, APPEND, UID SEARCH): TRYCREATE or NONEXISTENT `mailbox-not-found`, NOPERM `permission-denied`, OVERQUOTA `quota-exceeded` (`PimErrorCode` 11 and 12, Himalaya's names). io-imap's second OVERQUOTA branch (`Code::Other("OVERQUOTA")`) is dead: imap-codec reads it as `Code::OverQuota`.
- Storage opened before the command, as `Catalogue::new` does (src/unified/catalogue.rs:333-382): capability refusals first, then the IMAP session, then the command, `message send --no-save` included. `Storage::open` calls the binding's `session` (made `pub`, 7 lines; a contract `open` trait through `dispatch!` would be about 15).
- Parity: 24 of 24, 52 of 54 (the two `-m Edge`, deferred to mime-rs), 57 of 59 (the empty-account text and the control-character wording, to come). 56 tests. Production 2,043 lines, tests 1,815.
- A local Stalwart v0.16 container (scratch, `stalwart/` scripts: IMAP, SMTP and plain-HTTP JMAP on high ports, 19 seeded messages) runs both binaries on success paths; Himalaya's JMAP `mailbox list` order changes from one run to the next on the same data.

## 2026-12-15, IMAP success paths on Stalwart

62 of 62 cases identical between the binary and the example on the local Stalwart (parity/stalwart/: start, seed, stop, parity-imap.sh, config-imap.toml, msgs/): mailbox list with counts, envelope list across pages, page tokens, every mailbox and role name (nested `Archive/2024` included), `-r`, `--has-attachment`, missing mailboxes, a wrong password, and message send with and without the copy (`save-copy`, `--save Archive`, `--save sent`, `--no-save`, an unknown copy mailbox exit 3), a refused recipient and a half-refused send (both refuse it whole). Each send runs on a fresh seed and the script reads the store back with the reference. No normalization needed. One alignment: a STATUS refused with NOPERM stays `mailbox-unreadable` as io-imap's `imap_pim_status_refusal`; other commands keep `permission-denied`. Not covered by a server: NOPERM and OVERQUOTA (hand-driven tests only), STARTTLS and TLS (all cleartext).

## 2026-12-15, JMAP, the first HTTP backend

examples/flat/jmap.rs binds io-jmap for the three commands: the session (`jmap_session_get`, kept, a 401 forgets the secret, a failure closes the connection), header, bearer and basic auth on `PimSecret` (no SASL), mailboxes sorted by (sortOrder, name) and resolved by id, then name, then role with Himalaya's texts, Email/query chained to Email/get (sentAt descending, calculateTotal), submission (the submission capability checked, the configured or first identity, drafts and sent by config or role, upload then `jmap_email_send`), message add (upload then Email/import with lowercase IANA keywords, `alreadyExists` filed by Email/set), errors coded from the chain (403 or `forbidden` `permission-denied`, 429 or `rateLimit` `rate-limited`, `invalidRecipients` `recipient-refused`, `overQuota`).

The contract held with two changes: `pim_send(submitter, copy)` became `pim_file(copy)` called after `submit` (JMAP is both submitter and storage, two `&mut` on one value), and `PimErrorCode::RateLimited = 13`. App side: `Storage::Jmap`, one more `dispatch!` arm, `open` reads the JMAP session, the HTTP read buffer bound, a JMAP account sends without SMTP. 13 hand-driven tests, each seen failing when broken; 69 tests in all.

Parity on the local Stalwart (plain-HTTP JMAP): 78 of 78 identical, mailbox listings compared sorted (the only normalization). Earlier scripts unchanged: 24, 52 (+2 `-m Edge`), 57 (+2 known texts), 62.

Lines, production: 2,046 to 2,591 (jmap 461, main 820, pim 425); tests 2,311. Reference: io-jmap's pim layer 1,109 for the same behaviours (461 here, 42%); io-pim's share used by every backend 1,334 against pim.rs 425.

Reference bugs, for the owner (reproduced for parity, not fixed):
- Himalaya's JMAP `mailbox list` order follows the server's Mailbox/get order, which Stalwart changes at each restart (a seeded hash, stable within one process); io-jmap keeps the order and Himalaya does not sort. The example sorts by (sortOrder, name) per RFC 8621 §2.1, flat, ignoring the tree.
- With `save-copy` on JMAP, Himalaya files two copies in Sent: the sent email moved there by the submission's onSuccessUpdateEmail, and the imported copy. Fix: when the submitting storage files the copy, add the copy mailbox to the sent email (Email/set or onSuccessUpdateEmail) instead of importing it again.

## 2026-12-15, where the run stops

Not started: moving the example into the real crates. Done as planned (the contract into io-pim, the bindings in place of the libraries' `pim` modules, the app layer in place of Himalaya's catalogue), it breaks every command and backend still on the catalogue (about twenty commands; mbox, pimdir, Gmail, Graph, Sieve). Two paths for the owner: (1) port the rest into the example first, by repetition, with a parity script per command family, then swap Himalaya and the libraries in one go; (2) put the new contract beside the old one and move commands one by one, both living together until the catalogue is empty.

## 2026-12-16, migration path

The owner chose to migrate straight into the libraries and Himalaya, on their coroutine-v2 branches (io-pim on master), without a backup branch. The nine catalogue commits were dropped by a reset onto each upstream: io-pim af852be, io-imap 2c8b12b, io-jmap 020e5bb, io-maildir 86caeb9, io-mbox f79ea1b, io-smtp f1f9856, io-gmail f99a417, io-msgraph 69b522b, himalaya 673b7e8a (reachable from the reflogs only). Every crate is patched by path until the end, then pinned on git. Commits land as the slices go; tests and parity run at the end. The slices are listed in tasks.md section 7: each moves one command family onto the contract across every backend and deletes its part of src/unified.

## 2026-12-16, slice 0

The example went into io-pim (d3e4ba1), io-imap (f75711d), io-maildir (904f955), io-smtp (0948c92) and io-jmap (0ff6422), each binding behind a `pim` feature, and into Himalaya's src/pim.rs for the three commands. The modules kept their size (bindings within 6% of the example, the growth being docs and names); the helpers the example borrowed from the dropped catalogue commits came along: io-imap mailboxes.rs and messages (229 lines), io-maildir resolve.rs (185), io-jmap email submission send.rs (250). Open until slices 0b and 0c: mbox, pimdir, Gmail and Graph refuse the three commands. Changes to review at the end: the REPL and MCP open a storage per command instead of reusing the session's client; the JSON schemas of the three outputs carry roles and IANA flags as strings, not enums; compose, reply and forward send through Himalaya's own SMTP client and file the copy with message add.

## 2026-12-16, slice 0b

mbox (io-mbox, 287 code lines), Gmail (io-gmail, 488) and pimdir (Himalaya src/pimdir/pim.rs, 124) run the three commands on the contract; io-pim gained `pim_envelope`, the raw envelope parser io-maildir and io-mbox share. Gmail grows past the target because v3's behaviour lives in the binding: retried batches, label resolution, threading, filing by labelling the copy just sent. The Gmail module sits at src/pim.rs, beside v1, as in io-imap and io-jmap. Open: Himalaya codes a binding raises that the contract has no code for (pimdir's store-busy, item-duplicate, no-performer and the rest, mbox's store-busy, Gmail's message-not-found on a 400) print `null` until the owner rules; pimdir roles outside the registry print no role; the mbox binding scans the file on each listing, without the cache. Back to v3: an account with JMAP storage and an smtp block sends over JMAP again.

## 2026-12-16, slice 0c

Graph (io-msgraph src/pim.rs, 512 code lines) runs the three commands on the contract, past Gmail for what Gmail does not need: the nested folder walk, the three-step mailbox resolution with the well-known names, the role lookup and the per-folder count batches. Graph files the sent copy itself, so message add answers `None` for the message just sent and refuses any other. Not identical to v3, request order only: a folder level is read whole before its children; batch retries wait through the host's sleep. Pre-existing, outside the slice: io-msgraph `cargo clippy --all-targets --no-default-features` fails on a test module of src/v1/rest/users/todo/lists.rs that needs `#[cfg(all(test, feature = "client"))]`.

## 2026-12-16, slice 1, and the stop rule

mailbox create, rename and delete run on the contract over the seven backends (io-pim: three traits, `mailbox-duplicate` = 14, `PimError::wrapped`). Production lines of the slice, by prodcount's lexer on the changed files: libraries +859 (io-pim 46, io-imap 157, io-jmap 122, io-gmail 95, io-msgraph 101, io-maildir 144, io-mbox 194), Himalaya -579, so the slice costs about 150% of the code it replaced, against the yardstick's 50%. Whole run since the upstream: libraries +3,586, Himalaya -218. Causes seen: the bindings port v3's checks and texts line for line rather than rewriting them; Himalaya keeps the old per-backend code that unmigrated commands (the raw mbox and maildir commands, account check, compose) still call, so the same logic lives twice until the end. The stop rule (a slice past 70% of the reference) fired: the run stops here for the owner. Not identical to v3: the REPL drops its cached email client after a mailbox write; IMAP reads the delimiter with its own LIST; the mbox `.sbd` clean-up warns on failures other than not-found.

## 2026-12-16, reduction pass, and the stop rule recalibrated

A reduction pass moved what two bindings or more repeated into io-pim (mailbox resolution by id, name then role with its ambiguity texts, the duplicate and children refusals, lenient dates, In-Reply-To ids, in-memory paging, `PimError::wrap`): libraries -138 production lines net, every behaviour kept but Maildir's unreachable page 0. Declined as behaviour changes: Gmail envelopes through `pim_envelope` (double decoding, stricter dates, size and attachment flags change), Graph resolution through the shared helper (id first over an ambiguous path).

The stop rule was miscalibrated. The yardstick's 50% compared the example with the catalogue's bindings, not with v3's code; a slice's lines against Himalaya's deletions also reads wrong while Himalaya keeps the old shared layer that unmigrated commands use. Whole-repo production lines (prodcount) on 2026-12-16: libraries upstream 46,924, catalogue 60,800 (+13,876), now 50,171 (+3,247); Himalaya upstream 37,183, catalogue 29,847, now 36,965. The budget that matters: libraries within +5 to 7k at the end, Himalaya well under the catalogue's 29,847 once src/unified and the old backends go. Each slice now reports both totals, and deletes its family's old per-backend code unless an unmigrated command still calls it (listed).

## 2026-12-16, owner ruling on error codes

Codes a binding raises with no contract code printed `null`. Ruled: the contract gains the backend-neutral codes `MessageNotFound` and `Busy` (a store or mailbox held by someone else: the mbox and pimdir locks, IMAP's `INUSE` of RFC 5530; Himalaya keeps printing `store-busy`). pimdir's own codes (`store-*`, `index-*`, `item-duplicate`, `no-performer` and the rest) stay out of io-pim: the pimdir backend leaves the contract's traits and keeps methods of its own returning Himalaya's errors, which `dispatch!` passes through untouched while it reports the other arms' `PimError`. When pimdir moves into io-pimdir, its trait impls and codes come back to the table.

## 2026-12-16, slice 2 and the raw commands

The raw mbox and maildir commands now create and rename through io-mbox and io-maildir (Himalaya -74; kept: mbox delete for its store-busy code, the raw maildir path checks). flag add, remove and set run on the contract (io-pim: one PimFlagWrite impl serves three traits, PimFlagged, `message-not-found` = 15). The slice cost libraries +622 production lines against the ~250 budget, Himalaya -93: every binding checks that the ids belong to the mailbox, reports per-id errors and writes in batches (Graph +160, IMAP +98, Gmail +90). Himalaya's own flag writers it replaces weigh about 350 lines (imap 36, maildir 53, mbox 70, gmail 90, graph 74, pimdir 69) and stay until reply, forward and read migrate. So the bindings come out about 1.8 times v3's per-backend code for the same behaviour; the gain has to come from the shared layer. Not identical to v3: mailbox resolution texts come from the bindings; mbox's busy lock prints `null` until Busy lands; Maildir write failures print `null`; flag commands open their own storage in the REPL. v3 bug noticed: Gmail's label patch maps Draft although its doc drops it (unreachable, the capability table refuses it).

## 2026-12-16, the error-code ruling applied

`Busy` = 16 entered io-pim; io-mbox codes a held lock and io-imap an `INUSE` refusal with it, and Himalaya prints it `store-busy`. The raw `mbox delete` now goes through io-mbox like create and rename, and Himalaya's old mbox delete went with its tests. pimdir left the contract's traits: its backend keeps inherent methods of the same names returning Himalaya's errors, and `dispatch!` reports the other arms' `PimError` while passing pimdir's through, so its v3 codes print again on every migrated command. `Storage` no longer implements the traits, so `send` files the copy itself instead of `pim_file`. Himalaya -108 production lines, libraries +7.

## 2026-12-16, owner ruling: strict to v3

The bindings stay strictly faithful to v3's behaviour; no v3 behaviour is traded for lines. The per-slice budget becomes a measure reported, not an acceptance rule. Slice 3 splits in two: 3a message add, copy, move and delete; 3b message read with attachment list and download.

## 2026-12-16, slice 3a

message add, copy, move and delete run on the contract over the seven backends (io-pim: PimMessageCopy, PimMessageMove, PimMessageDelete served by PimMessageTrash with v3's trash flow, PimMessagesDone, PimMessagesDeleted; PimMessageAdd reused). Libraries +853, Himalaya -428 production lines. Old code kept for compose, reply, forward, read, search and the raw commands: add_message per backend, resolve_mailbox_id, the store_flags helpers.

Divergences from v3 to settle in the parity phase (strict ruling): Maildir failure texts now come from io-maildir's errors (slice 3a) and Maildir write failures print `null` (slice 2); IMAP and Maildir mailbox resolution texts come from the bindings (slice 2); the JSON schema titles of flag, copy and delete outputs. Request counts only, same output: JMAP, Gmail and Graph keep no mailbox cache (a JMAP delete may send five Mailbox/get where v3 sent one), the mbox binding keeps no envelope cache. For the owner, v3 behaviours the IMAP binding does not reproduce since slice 0: v3 trusted `APPENDUID 0` (printing "Message 0 successfully saved"), and v3 failed an add whose id lookup failed after a successful APPEND, so a retry stored a duplicate; the binding falls back to a search, then answers success with no id.

## 2026-12-16, owner ruling: v3 is the reference, bugs included

The migration does not fix or hunt bugs in v3: v3's behaviour is reproduced as is, and a suspected bug goes to v3-bugs.md for a later change. So the IMAP binding returns to v3 on `APPENDUID 0` and on a failed id lookup after APPEND, and every divergence listed in the slice entries goes back to v3 in a conformance pass after slice 3b.

## 2026-12-16, slice 3b

message read, attachment list and attachment download run on the contract (io-pim: PimMessageGet returning PimMessage { raw, flags }, marking seen per backend as v3 does). Libraries +381, Himalaya +30: every per-backend get_message and store_flags stays for reply and forward until slice 4. Rendering stays in Himalaya; the output types and schemas are unchanged.

## 2026-12-16, conformance pass

Every divergence the slices noted went back to v3: IMAP add trusts `APPENDUID 0` and fails on a failed id lookup while the sent copy stays lenient (`message_file`); only NOPERM and OVERQUOTA are coded on IMAP, as v3's refusal_code did (INUSE and TRYCREATE no longer); JMAP mailbox list keeps the server's order; roles outside the registry print raw (io-pim `PimMailboxRole::Other(String)`, which the strict ruling now requires, superseding the earlier "no Other" answer); Maildir keeps v3's texts, sources and per-id errors; pimdir names collections as v3; SMTP refuses control characters with v3's text first; the JSON schemas are v3's again; the REPL and MCP keep the opened storage between commands as v3 kept its client. Not undone, io-fs-std's limits: the mbox `.sbd` rename and remove texts (FsError kinds only), the dangling-symlink check (no lstat request), a parent that is a file (ENOTDIR read as not found). Request counts and caches differ without changing any output. The conformance agent deleted io-imap's messages/add.rs, which only examples/flat used; examples/flat was deleted with its Cargo.toml block and dev-dependencies, its role as yardstick over since v3 is the reference (its parity scripts in parity/ target it and will be pointed at the new binary). Breaking `examples/flat` was found by the gates.

## 2026-12-16, slice 4

message write, reply and forward compose app-side and go through the existing traits (message get, submit and file through deliver, message add, flag write); no contract change. With them went EmailClient's send, add, get and flag paths and every backend's send_message, add_message, get_message and store_flags with their helpers (Graph's whole batch write machinery, JMAP's identity and upload resolution, Gmail's reply threading, the mbox store fields): Himalaya -1,855 production lines, libraries 0. Kept for unmigrated callers: EmailClient with each backend's search_envelopes, resolve_mailbox_id and keep_alive (envelope search, session keep-alive); pimdir's client paths (raw pimdir commands, index); SmtpClient (raw smtp commands, account check); the raw mbox and maildir helpers. To settle before the end, against v3: `Session::keep_alive` NOOPs only the old client, not the kept storage; pimdir's per-id item codes other than message-not-found print `null`; the src/lib.rs architecture header is stale.

## 2026-12-16, slice 5

envelope search runs on the contract over the seven backends (io-pim: PimEnvelopeSearch, a serde-free PimSearch filter and sort tree, `search-unsupported` = 17, pim_envelopes_sort). Each remote binding translates the query as v3 did; Maildir and mbox evaluate locally. EmailClient and every backend's old list, search, resolve and keep-alive code went (nine files): libraries +1,170, Himalaya -2,955 production lines. The session keep-alive works on the kept storage again, and pimdir's per-id codes round-trip. Open for the owner: Maildir and mbox evaluate a query through `PimSearch.matcher`, a borrowed `Fn(&[u8], &[PimFlag]) -> bool` Himalaya passes in, because v3's local evaluator is io-pimdir's and io-pim cannot depend on it; a plug the library calls runs against the coroutine-over-trait rule. Request cost only: the mbox binding reads every message even without a query, where v3 used its envelope cache.

## 2026-12-16, the search matcher deferred

The owner deferred the `PimSearch.matcher` question to the end of the migration. Recommended then: a coroutine break the Maildir and mbox bindings yield per message (raw and flags) through their I/O vocabulary, answered by Himalaya's host with io-pimdir's evaluator, in place of the closure.

## 2026-12-16, slice 6

vacation get and set run on the contract (io-pim: PimVacationGet, PimVacationSet, PimVacation with v3's raw-or-RFC 3339 dates, PimVacationPatch, pim_vacation_date), served by JMAP and Gmail only, as in v3's capability table (Graph, IMAP, Maildir, mbox and pimdir refuse with v3's texts; io-managesieve untouched). Libraries +163, Himalaya -175 production lines (src/gmail/backend.rs deleted). Kept: the clap commands and output types in src/unified/vacation and src/unified/email/vacation.rs; the raw `jmap vacation-response` and `gmail settings vacation` commands on their own clients. Connection reuse only, same output: vacation keeps its own session slot instead of sharing the raw jmap and gmail clients, and a 401 makes the JMAP binding forget the secret.

## 2026-12-16, cleanup pass

Code the migration left without a caller went (Himalaya -213, io-pim -19 production lines; io-pim's `pim_file` and `PimSent` among it); the src/lib.rs header now describes the unified commands run through src/pim.rs onto the io-pim bindings and the raw commands on their own clients; the envelope list and search schemas point at `pim::EnvelopeListOutput`, and `himalaya json-schema --dir` prints the same 220 files byte for byte. The mbox cache file loses its unused `envelopes` key (VERSION stays 4: a new binary reads a v3 cache, a v3 binary rebuilds from a new one; no output changes). Found by the pass, a migration regression: the single-backend builds of CI's clippy matrix fail or warn in src/pim.rs (pimdir and smtp alone do not compile).

## 2026-12-16, single-backend builds and the search matcher

The single-backend clippy sets of CI pass again (src/pim.rs gated by feature, no behaviour change). The `PimSearch.matcher` closure is gone: the Maildir and mbox bindings yield io-pim's `PimSearchMatch` (raw bytes and flags in, a bool out) per message they read, and Himalaya's `app!` answers it with a `search` module holding the running query, evaluated by io-pimdir as before (set before the run, cleared after). io-pim +6, io-maildir +10, io-mbox +13, Himalaya +33 production lines.

## 2026-12-16, local parity against v3

Himalaya v3 (7f046588, default features, built from a `git archive` with its own lock file) against the io-pim binary (HEAD 8f1eb288, default features), on Maildir, mbox and pimdir: parity/parity-local.py with store-local.py, config-local.toml and a pimdir seeder (seed-pimdir.rs, .toml, .sh: io-pimdir 1.0.0 filling a store as a sync engine does, one copy declaring every mail capability, one declaring none, one message known by its summary alone). 955 cases (Maildir 331, mbox 312, pimdir 312) cover every unified command (mailbox list, create, rename, delete; envelope list and search; flag add, remove, set; message add, copy, move, delete, read, write, reply, forward, send, parse; attachment list and download; vacation), the REPL and MCP sessions, `-b`, write-then-read sequences, and the error paths (missing and unreadable stores, read-only files and folders, busy mbox locks, refused and partial pimdir capabilities, bad and empty accounts). Each binary runs on a fresh copy of the stores at the same path, HOME and XDG inside it; stdout, stderr, the exit status and the whole tree afterwards (SQLite as its dump) are compared, normalizing only what v3 draws anew too: Maildir unique names, today's time in mbox From lines, the Date and Message-ID of a composed message (and the mbox ids and pimdir object hashes they make), pimdir timestamps.

949 of 955 identical, no fix needed. The six differences are the malformed encoded words of the 2026-12-15 ruling (Maildir and mbox `envelope list` and `search`, left to mime-rs `decode_text`). Apart from the compared tree: the unified commands no longer write the mbox cache under ~/.cache/himalaya/mbox (206 cases), which the conformance pass took as a cache difference without output. parity.sh (24/24) and parity-envelope.sh (52/54, the same two `-m Edge`) now compare v3 with the new binary; parity-send.sh is retargeted, not run (SMTP is the next run's).

## 2026-12-16, Stalwart parity against v3

Himalaya v3 (7f046588, default features) against the io-pim binary (HEAD 8f1eb288, default features) on the local Stalwart v0.16 container: parity/stalwart/parity-stalwart.py, run per protocol by parity-imap.sh and parity-jmap.sh (which compared the deleted examples/flat before), with config-imap.toml and config-jmap.toml extended (an unreachable port, SMTP down or refusing the login, no SMTP, aliases, a JMAP account with an smtp block). 755 cases (IMAP and SMTP 376, JMAP 379) cover every unified command (mailbox list, create, rename, delete; envelope list and search with filters, sorts, pages, page tokens and JSON; flag add, remove, set; message add, copy, move, delete, read with `--seen`, `--raw` and JSON, write, reply, forward with `--save` and `--send`, send, parse; attachment list and download; vacation get and set, served over JMAP since Stalwart advertises `urn:ietf:params:jmap:vacationresponse`, refused over IMAP), SMTP and JMAP submission, the REPL and MCP sessions (read only, write, send, send without write), `-b`, the command aliases, write-then-read sequences, and the errors (missing mailbox and id, duplicate mailbox, wrong password, unreachable port, unknown account, refused and half-refused recipients, SMTP down, no submitter). v3 has no EDITOR path: compose, reply and forward run on their flags. A write case runs each binary on a container reset and seeded afresh (stop.sh, start.sh, seed.sh); every case compares stdout, stderr, the exit status, the downloads and the server state afterwards, read three ways: raw IMAP (LIST, STATUS, each message's UID, flags, INTERNALDATE and bytes), raw JMAP (mailboxes, emails with keywords and mailboxes, submissions, identities, the vacation response) and v3's own mailbox and envelope listings.

Normalized, each drawn anew by v3 too: the Date and Message-ID of composed mail, the time of what the run stored (INTERNALDATE, receivedAt, sendAt), the time and signatures of the two DKIM headers Stalwart adds (keys drawn per container) and the blob ids of content holding them, UIDVALIDITY; over JMAP the mailbox order after a restart (the 2026-12-15 v3 bug); over IMAP the UIDs a COPY or MOVE of several messages assigns, which Stalwart orders differently between two runs of v3 itself (four cases, compared sorted with those UIDs masked). For the comparison to hold across seeds, seed.py now writes fixed Message-IDs and MIME boundaries, and start.sh raises Stalwart's HTTP rate limits (the default 1,000 authenticated requests a minute answered 429 midway through the JMAP cases).

755 of 755 identical, no fix in Himalaya or the bindings, no contract change. The first runs' differences were the harness's own: the UID order above, the 429s, MCP input broken by the brace unescaping of case arguments, and a reply sent to its source's sender at example.org, which made Stalwart look the domain up (a DNS query outside the container, null MX, bounce); every send now goes to test@pimalaya.org or nobody@pimalaya.org. Not covered: STARTTLS and TLS (cleartext listeners), NOPERM and OVERQUOTA (no server path), IMAP without MOVE or UIDPLUS (Stalwart has both), request counts and connection reuse. One v3 bug noted (v3-bugs.md): JMAP copy onto the message's own mailbox reports a copy that does not happen.

## 2026-12-16, tests

The offline suites ran green after the migration: Himalaya 721 passed once seven module headers and 35 item docs written during the migration were cut to tests/docs.rs's limits; every library unchanged. The bindings and io-pim got their first unit tests, hand-driven where the vocabulary allows: io-pim 32, io-imap 22, io-jmap 12, io-gmail 11, io-msgraph 10, io-smtp 4, io-maildir 1 plus 8 in tests/pim.rs, io-mbox 3 plus 8 in tests/pim.rs. They pin error codes, v3 texts, search lowering, paging, sort, flags, roles, the trash flow and vacation dates, v3 bugs included; no production code changed. The `APPENDUID 0` entry of v3-bugs.md was wrong and is withdrawn. Not unit-tested: Maildir and mbox search (their scripted drivers cannot answer `PimSearchMatch`), Gmail and Graph batched writes, JMAP vacation set and send. Integration tests come later (owner, 2026-12-16).

## 2026-12-16, raw IMAP commands on the binding session

The raw `imap` commands and `account check`'s IMAP probe open their session through io-imap's binding, the code the unified commands use: `pim::imap_open` builds an `ImapPimBackend` with `imap_backend` (secrets resolved up front, the configuration converted by hand) and opens it with `ImapPimBackend::session`, its error passed through `report`. `ImapCommand::execute` takes the kept session from the binding and hands each subcommand an `ImapRaw` (the App, the binding's `ImapSession`, the sort fallback), on which it speaks IMAP through io-imap's `ImapRun` exactly as before. io-imap exposes one thing more, `imap_pim_sort_fallback` (the configured fallback, else iCloud or no `SORT`), the private helper its search used; no io-pim change. Himalaya's `ImapClient`, `build_imap_client` and their session code went with src/imap/client.rs, now unreferenced (to delete); `refusal_code` moved to src/imap/outcome.rs, `parse_imap_server` to src/pim.rs, the THREAD capability check to the thread command. `imap_backend` now converts the ID fields and the SASL before the transport, v3's order. Himalaya -77 production lines once client.rs is deleted (+68 on the changed files, client.rs 145), io-imap +3.

The REPL keeps the raw commands' session apart from the unified one (`session.imap`, the binding and its App), as v3 kept its client: a shared session would let a unified command change the mailbox `imap search --no-select` runs on. A failed raw command drops it, as before.

No error text needed mapping: the binding's session error keeps the library error's text and sources, which `report` turns back into the chain v3 printed, under the same `null` code. The one typed reading it loses is `refusal_code` on a login refused with `NOPERM` or `OVERQUOTA`, which no server path here shows.

parity-stalwart.py gained 224 IMAP cases: every raw subcommand (192, each output-changing flag, JSON, missing mailboxes, absent, zero and malformed UIDs, `--no-select` without a selection, a REPL session mixing raw and unified commands) and `account check` (32), over new config-imap.toml accounts for the session variants: LOGIN, PLAIN with an authzid, no SASL-IR, no SASL, ANONYMOUS, ID sent at login, a client-side sort, secret commands failing, missing, empty and working, TLS against the cleartext port, a bare host, STARTTLS refused, a missing CA file, a wrong scheme, a proxy down. 600 of 600 identical against v3, the 376 earlier IMAP and SMTP cases among them. Harness fixes only: the UIDVALIDITY Stalwart draws per reset in JSON and text, and the order of `imap id --json`'s parameters, a hash map in v3 (v3-bugs.md). Gates: Himalaya 719 tests (two of client.rs's four moved, its two sort-fallback tests replaced by io-imap's, extended to the configured cases), the 18 clippy sets; io-imap `cargo test --features pim` and clippy.

## 2026-12-16, raw JMAP and SMTP commands on the binding sessions

The raw `jmap` commands, `account check`'s JMAP probe and the JMAP `vacation` open their session through io-jmap's binding: `pim::jmap_open` builds a `JmapPimBackend` with `jmap_backend` (secrets resolved up front) and reads the session with `JmapPimBackend::session`, its error passed through `report`. `JmapCommand::execute` takes the kept `JmapClientState` from the binding and hands each subcommand a `JmapRaw` (the App and that state), on which it speaks JMAP through io-jmap's runs exactly as before; the subcommands changed only their type name. io-jmap's surface is unchanged (a test was added for Basic and ALPN, which client.rs's tests covered). src/jmap/backend.rs stays: the raw commands use all of it. `parse_jmap_server` moved to src/pim.rs.

The raw `smtp` commands and `account check`'s SMTP probe open theirs through io-smtp's binding: `pim::smtp_open` builds an `SmtpPimBackend` with `smtp_backend` and opens it with the new `SmtpPimBackend::session`, which `submit` now calls too and which returns the `SmtpSession` with its EHLO data; `SmtpRaw` holds the App, the session and its capabilities. That method is io-smtp's one addition, no io-pim change. `smtp_backend` now parses the server before resolving secrets and takes no SASL secret over `unix://`, v3's order; `parse_smtp_server` and `smtp_profile` moved to src/pim.rs. Himalaya's `JmapClient`, `SmtpClient` and their session code went with src/jmap/client.rs and src/smtp/client.rs, now unreferenced (to delete). Himalaya -91 production lines once both are deleted (+125 on the changed files, client.rs 98 and 118), io-smtp +12, io-jmap 0.

The REPL keeps each raw session apart from the unified one (`session.jmap`, `session.smtp`), as v3 kept its clients; a failed raw command drops its slot, as before. Sharing would tie a raw session's lifetime to the unified `Opened` and its failures, so nothing is shared. `vacation` on a JMAP account runs on the raw `jmap` slot again, as v3 did, through `SessionAccount::run`: a JMAP branch in `pim::vacation` and a `vacation_print` helper, the dead JMAP arms of `Storage::vacation` removed. Gmail keeps `session.vacation` until its raw commands move.

No error text needed mapping: the binding errors keep the library error's text and sources (`JmapClientError` and `SmtpClientError` are transparent), and the binding codes 403 and 429 as v3's `refusal_code` did.

parity-stalwart.py gained 196 JMAP cases (170 raw: every subcommand, its output-changing flags, JSON, missing ids, foreign accounts, bad tokens and dates, malformed requests, a REPL session mixing raw, vacation and unified commands; 26 `account check`) and 97 SMTP cases (75 raw: `raw` and `send` with every flag, refused recipients, empty input, a REPL session; 22 `account check`), over new accounts: in config-jmap.toml secret commands missing and empty, TLS on the cleartext port, a bare host, a missing CA file, a well-known URL, a proxy down, a failing proxy secret, ALPN, an account without JMAP; in config-imap.toml SMTP LOGIN, PLAIN with an authzid, no SASL, ANONYMOUS, SCRAM, XOAUTH2, OAUTHBEARER, secret commands working, missing and empty, TLS on cleartext, a bare host, STARTTLS refused, a missing CA file, a wrong scheme, a proxy down, a failing proxy secret, a unix socket. 1272 of 1272 identical against v3 (697 on the IMAP and SMTP config, 575 on the JMAP one), every earlier case among them; one SMTP `account check` saw a greeting EOF on v3's side during the full run, which both binaries hit at random while Stalwart is loaded, identical on rerun. No production divergence; harness fixes only: the `FUTURERELEASE` time in Stalwart's EHLO, the blob ids of an upload (Stalwart encodes the time in them), and the submission cases, which lacked the required `--mail-from`. One v3 bug noted: DSN read from the EHLO before AUTH (v3-bugs.md). Gates: Himalaya 717 tests (two of jmap/client.rs's four moved to src/pim.rs, Basic and ALPN covered by a new io-jmap test; smtp/client.rs had none), the 18 clippy sets; io-jmap and io-smtp `cargo test --features pim` and clippy (io-smtp gained a test for the opened session).
