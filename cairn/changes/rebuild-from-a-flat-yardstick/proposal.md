---
cairn: change
id: rebuild-from-a-flat-yardstick
status: active
created: 2026-12-15
---

# Rebuild the PIM catalogue from a flat yardstick

## Why

The catalogue change (backends-through-the-pim-catalogue, committed 2026-12-15, path patches in, not pushed) works and keeps every output, but it is too big to grasp: Himalaya lost 6,574 production lines while io-pim and seven libraries gained 14,049 (corrected counts). The growth is moved code, ~1,100 lines of imports from splitting each adapter into 7 to 16 modules, ~960 lines of typed error enums, ~1,900 lines of binding (io-pim macros included), ~1,400 lines kept twice, and async plumbing. Commenting the slice in place (three phases, 2026-12-15) was still too big to reason about.

examples/flat.rs holds the whole architecture flat for one capability, mailbox list on IMAP or Maildir: the `app!` host, a TOML config deserialized straight into the backends' configs, one trait with a default refusal, an IMAP backend keeping its session, a Maildir backend, a hand dispatch over optional backends, a secret command run through the host, and `main` calling `app.run(|io| backends.mailbox_list(io))`. 176 code lines, clippy clean, smoke-run on a scratch Maildir.

## What

Rebuild from flat.rs one concern at a time, each step with a test, a line measure (prodcount.py, corrected lexer) and a written decision; a line stays only if a real behaviour needs it.

0. Clean start: restore to HEAD what was edited since the commit (Himalaya's half-done slice phase 3, the commented slices of io-pim, io-imap, io-maildir), keep only flat.rs and its `[[example]]` entry. Needs the owner's git grant.
1. Fix the contract in the single file: (a) `io` passed to each method (flat) or stored in the backend (io-pim today); (b) `async fn` or `fn -> impl Future` (public trait, no `Send`); (c) the error; (d) `Vec` or `PimOutcome` with per-item errors.
2. Split flat.rs along the crate lines (contract in io-pim, bindings in io-imap and io-maildir), adding nothing: the overhead allowed is generic bounds and imports.
3. Add the real behaviours one by one with a test each: Maildir root check and the root named INBOX (flat.rs lists a missing root as empty and names the root ""), IMAP roles and STATUS counts, per-item errors, session loss and reopen, secret memo and forget, TLS/STARTTLS/SASL from config, the codes Himalaya prints.
4. Wire Himalaya's `mailbox list` on it, byte for byte (tests/): (e) library configs deserialized from the TOML or views by `AsRef`; (f) dispatch by hand or by macro (a macro only when it removes more lines than it costs, measured at three capabilities or more); (g) `app.run(|io| ...)` or a `PimRun` extension (`app.mail_mailbox_list(&mut backends, ...)`).
5. Widen one dimension at a time: envelope list (name resolution, paging), message send (storage plus SMTP, per-call session, copy, `Unfiled`), then the other capabilities and backends by repetition.

Guards: a line budget per layer set after step 2; macros, a proc-macro crate and an error derive decided only when the repetition is real (step 3 for errors, step 5 for macros); one commit per step on coroutine-v2 (master for io-pim), each with the owner's grant.

## Owner rulings

- 2026-12-15, step 0: everything edited since the commit restored to HEAD; the rebuild lives in examples/.
- 2026-12-15, (a): `io` is passed to each method; the backend stays a plain value (config and session handle) that outlives each `run`.
- 2026-12-15, (b): `async fn` in the trait, `#[allow(async_fn_in_trait)]` once on a public trait: `run` drives the future on the current thread, `Send` is useless.
- 2026-12-15, (c): no variant per error; one error struct holding a `#[repr(u16)]` enum of codes (stable number, kebab-case name, exhaustive match) and the text the user reads, built where the error happens.
- 2026-12-15, (d): `Result<Vec<T>>` by default, no generic outcome wrapper; a real partial success (send then copy, several ids, one failing STATUS) gets a type of its own, added with the behaviour.
- 2026-12-15, (e): no serde in the protocol libraries nor io-pim: one structure is written as kebab-case TOML and printed as camelCase JSON, a derive fixes only one; the app wraps the library types it reads or prints with its own serde types and converts by hand, shared wrappers may live in a shared crate such as pimalaya-cli.

## Open questions

None; (f) and (g) are decided at step 4.
