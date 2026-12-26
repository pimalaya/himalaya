---
cairn: change
id: rebuild-from-a-flat-yardstick
part: live
---

# Live parity of the raw Gmail and Graph commands

parity-live.py compares Himalaya v3 and the new binary on the raw `gmail` and `msgraph` commands, `vacation` and `account check`, against the live test accounts: the Google Workspace mailbox google@pimalaya.org (user id `me`) and the Microsoft mailbox microsoft@pimalaya.onmicrosoft.com (delegated token, user id `me`). It needs the owner's grant for each run.

Tokens never pass through the script: the configuration it writes (live.toml in the scratchpad live folder) reads them with `cat` from google.token and graph.token, which refresh-tokens.sh in that folder mints. The script runs refresh-tokens.sh before each phase and again on a 401. Copy refresh-tokens.sh and mint-google.py from this directory into the scratchpad live folder before a run (or call this copy with that folder as its argument): the Gmail token is minted from the service-account key with google-auth as a delegated token for google@pimalaya.org (ortie's stored Google token was stale on 2026-12-17), the Graph token comes from `ortie token show -a microsoft-graph`. Both files are written mode 600 and never printed.

Run each phase from this directory, in this order: `nix-shell -p python3 --run 'python3 -I parity-live.py counts-before'`, then `reads`, `gmail-writes`, `graph-writes`, `cleanup`, `counts-after`. Each run phase ends with `compare`, which can also be run alone to normalize and compare the kept raw outputs again without touching the accounts. Extra arguments after a run phase keep only the cases whose arguments hold one of them.

Each case runs v3 first, then the new binary, on the same state; stdout, stderr, the exit status and the files a case writes (size and SHA-256) are kept raw under out/ in the scratchpad live folder, then normalized and compared byte for byte; summary.txt lists every case. A read case that differs is rerun once after 3 seconds (mail arriving between the two runs); a run refused with a 429 is retried once.

Reads touch the corpus read-only. Writes stay in a Gmail label and a Graph folder each binary creates (`parity-v3`, `parity-new`) and on items the run created; no send of any kind. The Gmail vacation settings are saved to vacation-original.json before the writes, written back with a raw PUT after them and read back to check they match; `--enable` is only used with a window in 2099. On the 2026-12-17 run, Graph's `DELETE` on a message or a folder did not land in Deleted Items (its counts stayed put); should a tenant move them there, `cleanup` purges the run's own (`permanentDelete`), found by name (`parity-*`) and by the Message-ID the run gave them.

The Gmail settings writes (`settings vacation set`, the unified `vacation set`, `settings filters create`) need the scope https://www.googleapis.com/auth/gmail.settings.basic, which the delegated token (https://mail.google.com/ only) lacks: on the 2026-12-17 run they were refused with a 403 in both binaries, so only their refusal path is compared. Their success paths need a token minted with that scope too, granted to the service account in the Workspace domain-wide delegation.

`cleanup` also cleans an interrupted run: it deletes the drafts and messages recorded in state.json, every Gmail label named `parity-*` with the messages it holds, the filters matching nobody@pimalaya.org, restores the vacation settings, and deletes then purges every Graph folder named `parity-*`; it ends by listing what is left.

The normalizations, each a value drawn anew by every run, are listed in the script's header.
