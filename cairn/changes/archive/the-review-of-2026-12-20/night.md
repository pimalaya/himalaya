# Night of 2026-12-20

Owner rulings at the start of the night: commit unsigned (`git -c commit.gpgsign=false`), no push before the owner re-signs in the morning; the converters are included.

## Order

1. Layout moves (done by agent, reviewed; registry byte-identical).
2. Session and secrets: `SessionAccount` gone, `Kept<C>`, one `PimMemo` on `Session` (proxy secrets included), src/secret.rs gone; `account check` events, `account capability` backends; tests following the cut notes.
3. Converters: io-imap and io-jmap make their `PimEnvelope` conversions public; Himalaya keeps one `impl From<PimEnvelope> for Envelope` (and the mailbox one); src/imap/backend.rs and src/jmap/backend.rs go, src/pimdir/backend.rs becomes src/pimdir/store.rs.
4. Gates (himalaya-gates.sh), then parity against v3 (7f046588): local, HTTP, Stalwart IMAP, Stalwart JMAP, and a new sieve suite on Stalwart's ManageSieve. Accepted differences: the text of `account check` (events, count), `account capability` `backends`, the note and `capability-missing` texts.
5. Specs folded, logs, changelogs in every repo touched.
6. Unsigned local commits in: base64-codec, cli, io-pim, io-imap, io-smtp, io-jmap, io-gmail, io-msgraph, io-maildir, io-mbox, himalaya (only own paths; base64-codec's verify.sh and .claude/, io-pimdir's a-host-supplies-only-io stay untouched).

## Morning (with the owner)

Re-sign, push the libraries, repin Himalaya from path patches to git pins, relock, `cargo install --locked --path .`, push Himalaya, watch CI; then the manual tests on the test accounts.

## Stop rule

A parity difference outside the accepted list with no simple fix stops the step it belongs to; it is written below and nothing later builds on a red base.

## Disk

Before every build and parity run: `df -h /tmp /`. Below 15 GB free on /tmp or 50 GB on /, `cargo clean` the target of a repo already built and done with (io-imap 14 GB, io-maildir 8 GB, io-jmap 6 GB…), never a source tree. Scratch targets go once their run is over. At the start: / 285 GB free (himalaya/target 37 GB), /tmp 58 GB.

## Journal
- 22:35 layout moves reviewed; session/secrets/outputs agent running
- 22:37 disk rule written (owner asked); nostd-target removed
- 22:42 owner asked: targets removed in every repo not built tonight (server included, 127 GB); kept himalaya, io-imap, io-jmap; / now 478 GB free
- 22:49 session/secrets/outputs done and reviewed, gates green (fmt, tests, 18 clippy sets). Residue: config::net::endpoint passes the resolved proxy password as Secret::Raw to pimalaya-config's profile_view with an empty SecretResolver (profile_view still asks a resolver; a config change, left for the owner). Proxy secret failure text now io-pim's Secret error.
- 22:50 converters agent launched (io-imap, io-jmap public envelope conversions; Himalaya From<PimEnvelope>; imap/jmap backend.rs out; pimdir/backend.rs -> store.rs)
- 22:55 owner asked for several commits: libs one per subject; Himalaya five (layout, session and secrets, outputs, converters, docs), split by file, so commits 1 to 3 may not build alone, the last one passes the gates
- 23:05 converters done and reviewed (bindings keep the last flag spelling as v3 did; header decoding gap known since 2026-12-15 now also on raw imap thread)
- 23:06 parity agent launched (release build, local, HTTP, Stalwart IMAP and JMAP, new sieve suite)
- 23:06 Himalaya changelog and log written while parity runs (stale once-per-backend secret line rewritten)
- 00:18 machine cut (journal stops dead at 00:18:42; no thermal message; two fuzzers of another session ran beside the parity). /tmp wiped: parity binaries, outputs and gates script gone. Scores before the cut: local 1399 identical, 57 different; HTTP 285 identical, 47 different; the differences looked at are in the accepted list. Stalwart IMAP stopped near case 580; JMAP and sieve not run
- 2026-12-21 07:35 owner back, signed commits granted: ten libs committed, Himalaya in five commits (d05c9e2c to d944a301). Cargo.toml and Cargo.lock left out (path patches only, the repin replaces them), the sieve parity suite too until it has run
- to replay: `check smtp oauthbearer` and `check smtp secret command` (Stalwart cut the greeting, once on each side)
- 2026-12-21 07:22 owner: push and repin everything once the parity is OK (only accepted differences left). Order: base64-codec, cli, io-pim, then the bindings, then io-pim-backends if its lock moves, then Himalaya repinned to git and relocked, install check, push, CI. Not to push: the other session's files (io-pim plans, base64-codec cairn/verify.sh)
- 07:33 gates green on d944a301 (fmt, tests, clippy on the 18 CI sets plus the default one); both parity binaries rebuilt; five suites launched in a row (local, HTTP, sieve, JMAP, IMAP) (no temperature wait: owner says the machine sits at 90 to 95 C)
- 2026-12-21 07:51 owner: src/utils/receipt.rs -> id.rs, src/json_schema.rs -> schema.rs (173855fa; fmt, clippy, tests green). Parity on d944a301: local 1399/57, HTTP 285/47, sieve 124/40; every difference classified by rule as accepted, plus the six known malformed encoded words (local). JMAP and IMAP running
- 2026-12-21 08:10 outcome.rs of imap and sieve renamed output.rs, imap/error.rs added (575a1440); missing schema of the account check events added (c37b58c0). Next after the push: cairn/changes/two-clients-one-session (owner: yes)
- 2026-12-21 08:34 IMAP parity cut in three parallel shards, each on its own Stalwart; d944a301 done: IMAP 622/75, JMAP 545/30, all accepted but the six SMTP greetings Stalwart cut
- 2026-12-21 08:55 two clients in one session committed (b4345e7b); whole parity replayed on it: local, HTTP and sieve unchanged, JMAP 545/30, and every raw `smtp` command failing (`The session is not open`): io-pim closed at once the SMTP session it opened ahead. Fixed in io-pim (eed13e7), the raw SMTP cases, checks, REPL and MCP replayed after it: only accepted differences. The cases Stalwart cut were replayed with a pause between commands, nine JMAP cases spoiled by a port change mid-run too: identical
- 2026-12-21 10:22 pushed and repinned: base64-codec, cli, io-pim, io-pimdir, the eight bindings, io-pim-backends, then Himalaya
