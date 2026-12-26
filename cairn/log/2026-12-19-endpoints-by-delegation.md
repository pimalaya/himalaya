---
cairn: log
change: endpoints-by-delegation
landed: 2026-12-19
---

# Endpoints by delegation

Himalaya runs its unified commands on io-pim's endpoints, the shape io-pim's endpoints-by-delegation (io-pim cairn/changes/endpoints-by-delegation) built from the owner's sandbox, in commit 2695bc42 "refactor: run the unified commands on io-pim endpoints". io-pim's the-account-layer, which the rebuild-from-a-flat-yardstick log named as next, never landed here: its migration was kept on a local branch (`the-account-layer`) and master restarted from 99333a33.

- Backends: `HimalayaBackend` (src/backends.rs), declared with io-pim's `pim_backend!`, wraps the bindings of the new io-pim-backends crate (one feature per binding) and Himalaya's pimdir store, each a `PimEndpoint` holding the binding's configuration, its secret and its session.
- Configuration: src/config/pim.rs maps an account's v3 blocks into an ordered `PimBackends`, each keyed by its kind's name: the storage first in v3's storage order, then SMTP, then the other storages, `--backend` honoured. A capability runs on the first backend serving it; v3's refusals are kept by checking v3's routing (`Resolution`) before running. A block that cannot be translated keeps its place and fails the command reaching it; a network backend's `tls` and `proxy` become a profile added to the `App` when a command first reaches it.
- Commands: each unified command checks its input, builds io-pim's params and calls its `PimRun` method (src/unified/run.rs); the storage still connects before the message is parsed in send, add, compose, reply and forward (`PimRun::open`).
- Sessions: io-pim's, kept across REPL and MCP commands, closed after a failed call, SMTP's closed after each call; every kept session is closed politely at exit (`LOGOUT`, `QUIT`), and the keep-alive touches every open backend (`PimRun::keep`).
- Secrets: pimalaya-config's `Secret`, resolved by each endpoint once and forgotten when refused; the App's secret module is gone.
- Raw commands: the `imap`, `jmap`, `gmail` and `msgraph` commands run on their own client (`RawClient`, src/session.rs) over a `PimEndpoint`; `smtp` and `sieve` keep theirs.
- Removed: src/pim.rs, src/pim/ (its output moved to src/unified/envelope/output.rs) and the app's secret module.

Gates of 2026-12-19 against v3 (7f046588, default features, release builds):
- Parity local: 1450 of 1456, the six malformed encoded-word cases accepted on 2026-12-15.
- Parity HTTP (Gmail, Graph): 329 of 332, the three differences only counting secret command runs, one per backend instead of one per account.
- Parity Stalwart: IMAP 688 of 697 and JMAP 574 of 575. The differences are Stalwart refusing SMTP greetings to connections in quick succession, on both binaries, and a one-byte size difference that matched on a rerun; both binaries pass the same cases when spaced.
- 31 test binaries and the 18 clippy sets.

Known differences from v3:
- A secret command two backends of one account share runs once per backend instead of once per account (a send over SMTP saving its copy over IMAP runs it twice).
- The sessions kept are closed politely at exit, where v3 dropped them.

Capabilities moved:
- [backends](../spec/backends.md): overview rewritten; "An account's blocks become ordered backends" added; "Sending transport" and "A send lends its message" name `PimRun::send` and the profile added at the send.
- [commands](../spec/commands.md): "Unified commands over a resolved transport" runs on the first backend serving the capability, the storage opened first for the five composing verbs.
- [config](../spec/config.md): "A credential command is spawned once per run" replaced by "A credential command is spawned once per backend", its scenarios rewritten.
- [packaging](../spec/packaging.md): "Himalaya declares one io-free catalogue" without the secret module, with io-pim-backends, the read buffers, the per-backend profiles and `RawClient`.
- [repl](../spec/repl.md): "A session connects once" with the per-backend session lifetime and the polite close at exit; "A session can be kept alive" over every open backend.

Left open: the git pins of io-pim, io-pim-backends and the bindings, which 2695bc42 patches by path, and the push, both waiting on the owner's grant.
