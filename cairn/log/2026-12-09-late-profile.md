---
cairn: log
change: no-user-visible-change
landed: 2026-12-09
---

# The SMTP profile joins io-free-hosts' net module

A follow-up of [no-user-visible-change](2026-12-09-no-user-visible-change.md), under the owner's rule that an application only declares its catalogue and writes no host. io-free-hosts now adds a profile to a built net module (`NetHostStd::profile_add`, its change app-port-follow-ups), so Himalaya's own net module goes.

## What landed

- src/app/late.rs is deleted (its `NetHost`, the second `NetHostStd` and the `LATE` handle bit). The catalogue names `io_free_hosts::net::std` (src/app.rs), the tests' `http_script` still swapping a script in beside it.
- At a send filing its copy on the storage's IMAP session, `smtp_profile` (src/smtp/client.rs) resolves the SMTP secrets and builds the `net::SMTP` profile as before, the view's deadlines (`NET_TIMEOUT`) copied onto the profile so that its streams wait as on a host of their own, and the send adds it to the session's `App` with `profile_add`. The `smtp` proxy's password command still runs at the send, never when the session opens. A second send on the same `App` keeps the profile the first added (`NetProfileAddError::Exists`, logged at debug), where the late host was built again: the account's SMTP block is the same for the client's life.
- The SMTP streams now live in the one handle table of the session's net module, unmarked.

Built on io-free-hosts, io-free and pimalaya-config by path, the lock untouched. Nothing a user sees changes; no CHANGELOG entry.

Tests: 939 passed and 25 ignored with all features, as before, `the_smtp_proxy_password_command_runs_at_the_send` and the send tests over loopback IMAP and SMTP servers among them; `--no-default-features --features rustls-ring,maildir` 342 passed; clippy clean over every CI feature set. Nothing ran against a real account.

## Capabilities moved

- [packaging](../spec/packaging.md): *Himalaya declares one io-free catalogue*, io-free-hosts' net module alone, the SMTP profile added through `profile_add`.
