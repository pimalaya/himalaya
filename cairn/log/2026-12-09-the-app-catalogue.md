---
cairn: log
change: the-app-catalogue
landed: 2026-12-09
---

# The app catalogue

Phase 6 of io-free's change the-app-catalogue (io-free cairn/changes/the-app-catalogue), Himalaya being its reference application: every library runs on one io-free catalogue, src/app.rs, and the hosts, pump loops, proxy glue and duplicated TLS and proxy tables are gone. Libraries taken from local commits: io-imap 469f2f4, io-smtp f965807, io-managesieve f58331f, io-jmap 93ef78e, io-msgraph 128061c, io-gmail 36dfa67, io-oauth 8b3e4f7 (live suites), io-maildir 722c118, io-mbox 43ab795, io-http 3f87dde, io-free-hosts 72cda6c, pimalaya-config 26c6d69, io-free 162a51c; the lock holds their path entries until the lead relocks on the pushed revisions.

## What landed

- src/app.rs: one `app!` (two invocations, with and without io-imap's tag module, since `app!` takes no `cfg`): io-free-hosts' `net`, `env`, `process`, `random` and `time`, the `fs` slot being io-mbox's lock host when mbox is built and io-free-hosts' otherwise, through a one-line re-export module; under test the net slot is the HTTP script beside io-free-hosts' module (src/http_script.rs). `App::open(&view)` lends the terminal to a secret command, as pimalaya-config 0.6 did.
- src/net.rs: the `NetView` of a client from pimalaya-config's `profile_view`, the storage or protocol backend on the default profile (io-imap and io-http ask no other), SMTP on `net::SMTP`, every socket operation bounded by `NET_TIMEOUT`, a certificate or key file that cannot be read refused before any connection. src/session.rs `NetViews` keeps each view for the session's life, an append-only list of `OnceCell`s, so a client's `App` borrows it and a client built again after a failure takes its configuration anew.
- src/secret.rs: a client's secrets resolved into a `SecretResolver` before its sessions open, on a catalogue of its own, then read with `get`. `SaslConfig::secret` names each block's credential; io-pim takes raw values, the memo bridge to pimalaya-config gone.
- Every client owns its `App` and the library's session value: `ImapClient` (`ImapSession`), `SmtpClient` (`SmtpSession`), `SieveClient` (`ManagesieveSession`), `JmapClient` (`JmapClientState`), `GmailClient` (`GmailSession`), `MsgraphClient` (`MsgraphSession`), `MaildirClient` (`MaildirSession`, a `MaildirUnique::draw()` per write), `MboxClient` (`MboxSession`, `now` for by-name writes). Commands call the libraries' extension traits on it.
- The send (src/pim.rs `PimSend`) runs `pim_mail_send` on the IMAP client's `App` when the store is IMAP, whose view also holds the SMTP profile (left out when the SMTP settings cannot be projected, the send projecting them again and failing with their error), and on an `App` of its own otherwise. A copy losing the session's connection marks the `ImapSession` lost through `ImapSession::run`, io-imap giving no other way.
- The configuration loads through `pimalaya_config::toml::load`, its paths expanded by `shell::expanded`; the TLS and proxy tables are pimalaya-config's.
- Removed: src/http.rs (376 lines), src/imap/host.rs (361), src/smtp/host.rs (365), src/sieve/host.rs (323), src/maildir/host.rs (89), src/mbox/host.rs (198), src/proxy.rs (133), src/tls.rs (54), src/config/proxy.rs (22), src/config/tls.rs (109), 2,030 lines; src/pim.rs from 548 to 302 lines. pimalaya-stream and io-proxy left the manifest and the lock, io-free-hosts and io-socks joined it, and io-pim lost its `std` feature (the secret memo). build.rs sets `app_backend` beside `backend`, for a build whose storages all run without an `App` (pimdir alone or none).
- CHANGELOG `[Unreleased]`: the TLS features forwarded to io-free-hosts, the proxy read from the environment (**BREAKING**), the catalogue and the `smtp` proxy password resolved at build, the proxy table's refusal message.

Verified: `cargo test --all-features` 937 passed, 25 ignored (944 and 25 before, the ignored ones the live suites and the 50,000-mail pimdir seed). Seven tests went with what they tested, each covered by its library: `a_failed_run_releases_the_locks_it_took` (io-mbox's `a_failed_write_command_drops_the_locks_it_left`), `an_https_proxy_is_refused` and `credentials_that_could_never_authenticate_are_refused_unshown` (pimalaya-config's tests of the same names), `optional_paths_expand_the_leading_tilde_and_stay_absent` (pimalaya-config's shell tests; `local_roots_expand_the_leading_tilde` now loads through the loader), `a_redirect_comes_back_unfollowed` and `a_redirect_is_decided_as_the_coroutine_proposes` (io-http's layer), `the_host_answers_the_random_bytes_asked` (io-free-hosts' random module). The deadline and lost-connection tests of the IMAP, SMTP, ManageSieve and HTTP hosts run on an `App` over `net::view_with` with a 200 ms deadline. `cargo test --no-default-features --features rustls-ring,maildir` 342 passed (343 before, the tilde test of src/config/tls.rs). `cargo clippy --all-targets -- -D warnings` clean over the 14 sets of the CI `features` job; `cargo fmt --check`. `cargo doc` keeps its one warning of before (src/gmail/backend.rs links the private `Self::page_ids`). Nothing ran against a real account or the user's configuration.

## Capabilities moved

- [packaging](../spec/packaging.md): the introduction; *Himalaya is an io-free host* replaced by *Himalaya declares one io-free catalogue*; *TLS provider features* forwarded to io-free-hosts.
- [backends](../spec/backends.md): the introduction; *Network deadlines*, *A lost connection ends a session*, *A send lends its message* and *Sending transport* name the sessions and the `App`; *The HTTP host follows the session's origins* replaced by *The HTTP layer follows the session's origins*.
- [commands](../spec/commands.md): *ManageSieve commands*, the `SieveClient` over its `App` and `ManagesieveSession`.
- [config](../spec/config.md): *A proxy is set per account and per backend*, the environment's proxy as io-free-hosts reads it.

## Left open

- The proxy read from the environment changed with io-free-hosts' decision (CHANGELOG, **BREAKING**): a user relying on `https_proxy` alone for IMAP, SMTP or ManageSieve now connects directly. Keeping the old order needs a net module of Himalaya's own or a rule in io-free-hosts; the owner rules.
- io-imap gives no way to mark an `ImapSession` lost from outside a command; `PimSend` runs a failing future through `ImapSession::run` to do it.
- `app!` takes no `cfg` on a line, so src/app.rs repeats its list for the IMAP tag module.
- Live provider suites (tests/google.rs, tests/microsoft.rs) compile on the catalogue and were not run.
