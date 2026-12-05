---
cairn: log
change: imap-on-io-free
landed: 2026-12-05
---

# IMAP on io-free

io-imap's client moved onto io-free (io-imap cairn/changes/coroutine-v2); the IMAP adapter follows it on the `coroutine-v2` branch, io-imap taken by its git pin. The adapter changed in names only: `ImapCommandOutput` for `ImapOutput`, `imap_raw_tags` for `ImapRaw::new` in the check of `imap raw`, and the read timeout set to io-imap's default of 60 s, the deadline pimalaya-stream 0.4's default retry armed before. io-imap's TLS features are gone from the feature list: the provider is the one enabled on pimalaya-stream.

No requirement moved. Verified: the 900 tests of f677c382 pass, clippy is clean, `imap,rustls-ring`, `imap,native-tls` and `imap,smtp,rustls-aws` build without default features; the old and new binaries, each on a fresh user of a local Dovecot 2.4 and a local Stalwart 0.16, printed the same `--json` and exit codes through 57 commands, but for the `uidValidity` each server assigns and the key order of `imap id`, already shuffled from run to run on f677c382.

Send and file through io-pim, the second half of the change, stopped before any code and was dropped by the owner (ruling A): one host holds one TLS and one proxy for every backend, a second IMAP session would open per send, and Himalaya's own copy path cannot shrink while its other stores need it. Not run live.
