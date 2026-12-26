---
cairn: log
change: rebuild-from-a-flat-yardstick
landed: 2026-12-18
---

# Rebuild from a flat yardstick

The PIM catalogue was rebuilt from examples/flat.rs, one concern at a time, then migrated straight into the libraries and Himalaya with v3 (7f046588) as the reference, its bugs included (v3-bugs.md in the change, for a later change). The journal of the change holds every step and measure.

- Contract (io-pim, master): `io` passed to each method, `async fn` traits, one `PimError` holding a `#[repr(u16)]` code and its text, `Result<Vec<T>>` with a partial-success type per capability where one is real; no serde in io-pim nor in the bindings, Himalaya converting configuration and output by hand.
- Bindings: io-imap, io-smtp, io-jmap, io-gmail, io-msgraph, io-maildir and io-mbox each carry an io-pim binding behind their `pim` feature, pimdir's staying in Himalaya (src/pimdir/pim.rs); every unified command (mailbox, envelope list and search, flag, message, attachment, vacation) runs on them, slice by slice (tasks section 7), and Himalaya's `EmailClient`, the per-backend adapters and their clients are gone.
- Raw commands: the `imap`, `jmap`, `smtp`, `gmail`, `msgraph`, `maildir`, `mbox` and `pimdir` commands and `account check` open their session or store through the binding the unified commands use; the REPL keeps each apart from the unified one, as v3 kept its clients. `sieve` keeps its own client.
- Secrets asked of the host (io-pim secrets-asked-of-the-host): a binding asks `PimSecretGet` when its session opens and `PimSecretForget` after a refused authentication, answered by the App's `secret` module through pimalaya-config's `SecretResolver`; io-pim is no_std.
- Apps only declare (io-pim apps-only-declare): each binding declares its capability rows as `const` data, `pim_backends!` gives Himalaya's backends enum, `PimKept` keeps the session, `pim_message_send` sends and files; src/pim.rs split into src/pim/, src/unified/capability.rs reduced to app policy; a partial build names in each `--help` footer the backends it leaves out.
- Git pins of 2026-12-17, pushed with CI green: io-pim 48871cd, io-imap e18b001, io-smtp 1367068, io-jmap db1cd3f, io-gmail aace845, io-msgraph 0f21022, io-maildir 45e6ab6, io-mbox d70edbc, Himalaya 437b1e70; apps-only-declare landed after them (Himalaya cbe28534, pinned in fef34a93).

Final parity against v3, as last run: local (Maildir, mbox, pimdir, raw commands included) 1450 of 1456, the six differences being malformed encoded words in Maildir and mbox listings; offline HTTP (Gmail, Graph) 332 of 332; Stalwart (IMAP, SMTP, JMAP) 1272 of 1272 on 2026-12-16, then partial passes of 1230 identical after the secrets and 1079 identical plus one harness-only difference after apps-only-declare, stopped by the owner; live Gmail and Graph raw commands 347 of 347; the help, `account capability` and MCP surface 168 files identical. Himalaya 719 tests and the 18 clippy sets.

The unified commands no longer read nor write the mbox cache, which only the raw `mbox` message and flag commands keep, and a refused credential is now forgotten, so a later session spawns its command again.

Capabilities moved: backends (overview edited in place; "Unified operation set", the four IMAP requirements naming the binding's methods, "A local listing holds a few messages at a time", "Append gap", "Sending transport" and "A send lends its message" rewritten; "mbox reads go through a cache" removed for "Raw mbox writes keep a cache"), commands ("Unified commands over a resolved transport", "Capability registry", "The unified command tree is the same in every build", "Protocol commands ignore backend selection", "ManageSieve commands"), config ("A credential command is spawned once per run"), packaging ("Himalaya declares one io-free catalogue").

Left open, no other plan taking them (owner, 2026-12-18):
- mime-rs `decode_text` reading malformed encoded words as v3 did: a later mime-rs change (owner ruling 2026-12-15), the six local parity differences until then.
- Tests and parity at the end, then src/unified deleted: obsolete, io-pim's the-account-layer keeps src/unified/<domain>/ for the commands and runs the final parity gate.
- The mbox cache for the unified commands: deferred by the owner.
- The Gmail settings writes on their success path: they wait on the owner granting https://www.googleapis.com/auth/gmail.settings.basic to the service account.

Next: io-pim's the-account-layer (2026-12-18) supersedes src/pim.rs, src/pim/ and the resolver of src/unified/capability.rs with io-pim-account.
