---
cairn: log
change: no-user-visible-change
landed: 2026-12-09
---

# No user-visible change

The owner's ruling of 2026-12-09 on the app catalogue (cairn/log/2026-12-09-the-app-catalogue.md): it is internal machinery, nothing a user sees changes. Built on io-free 84df986, io-free-hosts fe5300a and pimalaya-config 1db01d3 by path, the lock untouched.

## What landed

- The environment's proxy is read as before the catalogue by io-free-hosts again (the first set of `all_proxy`, `ALL_PROXY`, `https_proxy`, `HTTPS_PROXY`, the old `no_proxy` and loopback rules): the **BREAKING** CHANGELOG entry and the spec text announcing another order go. The "Left open" item of the-app-catalogue log on it is closed.
- The `smtp` proxy's password command runs at the send again, never when the IMAP session opens. io-free-hosts' net module takes no profile once built, so Himalaya's net module (src/app/late.rs) holds it beside a second one, built at the send from the SMTP profile (`NetHost::add_profiles`), whose streams carry the bit `LATE` in their handle. `ImapClient::with_smtp` goes.
- A refused `proxy.url` reads as the URL's own error again (`Proxy url https://... asks for TLS to the proxy, ...`), not `Invalid proxy url`. The wording of that error is io-free-hosts' (capitalised, its own URL parser) where pimalaya-stream's was lowercase over the url crate, a difference io-free-hosts left to the owner.
- Kept by ruling: a Basic user-id holding a colon is refused (RFC 7617).
- The core's owned views: `App::open(NetView)` builds an `App<'static>`, the clients lose their lifetime, `NetViews`, the `app_backend` cfg and every `Box::leak` go; the configuration loads with exact `FsPath`s.
- CHANGELOG `[Unreleased]`: the proxy order, the catalogue and the proxy message entries go.

Tests: 939 passed and 25 ignored with all features (937 and 25 at the-app-catalogue, whose code does not build on the new core). New: `the_smtp_proxy_password_command_runs_at_the_send` and `a_refused_proxy_url_reads_as_its_own_error`, each red with the old behaviour put back. `--no-default-features --features rustls-ring,maildir` 342 passed. Nothing ran against a real account or the user's configuration.

## Capabilities moved

- [config](../spec/config.md): *A proxy is set per account and per backend*, the environment's proxy as before.
- [packaging](../spec/packaging.md): *Himalaya declares one io-free catalogue*, the net module and the owned view.
- [backends](../spec/backends.md): *Sending transport*, the SMTP profile joining the session's `App` at the send.
