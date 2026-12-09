---
cairn: tasks
change: no-user-visible-change
---

- [x] Followed the core: `App::open(view: NetView) -> App<'static>` over a private `AppConfig(Arc<NetView>)` (src/app.rs); every client (`ImapClient`, `SmtpClient`, `SieveClient`, `JmapClient`, `GmailClient`, `MsgraphClient`, `MaildirClient`, `MboxClient`, `EmailClient`, `PimSend`, `VacationClient`) loses the lifetime of its view; `NetViews`, `SessionAccount::views`, the `app_backend` cfg of build.rs and the `Unbuilt` variant of `BackendClient` go; no `Box::leak` remains in src/ or tests/
- [x] `Config::load` hands pimalaya-config's loader `FsPath`s built by `io_free_hosts::fs::std::fs_path_from_std`
- [x] Nothing to follow for `EnvGet`, `NotifySendParams` and SCRAM: Himalaya serves no environment request of its own, sends no notification, and its catalogue already holds io-free-hosts' `random` module
- [x] The `smtp` proxy password at the send: `ImapClient::with_smtp` goes, the IMAP client opens with `ImapClient::new`, and `EmailClient::send_and_file_over_imap` hands the `smtp_view` it builds at the send to `NetHost::add_profiles` (src/app/late.rs), whose late host serves the streams of that profile, their handles marked with the bit `LATE`
- [x] Test `unified::client::tests::the_smtp_proxy_password_command_runs_at_the_send`: no run after `EmailClient::new`, one after the send. Red with the build-time resolution of `with_smtp` put back
- [x] A refused proxy URL: `net::view_with` maps `ProxyConfigError::Url` to the URL's own error (`proxy_error`, src/net.rs)
- [x] Test `net::tests::a_refused_proxy_url_reads_as_its_own_error`. Red without the mapping (`Invalid proxy url`)
- [x] CHANGELOG `[Unreleased]`: the **BREAKING** proxy entry, the catalogue entry and the proxy message entry go
- [x] Spec: config.md *A proxy is set per account and per backend* as before the catalogue; packaging.md *Himalaya declares one io-free catalogue*, the net module and the owned view; backends.md *Sending transport*, the SMTP profile joining the session's `App` at the send
- [x] Checks: `cargo fmt --check`; clippy `--all-targets -D warnings` over the 14 sets of the CI `features` job and `rustls-ring,imap,smtp`; `cargo test --all-features` 939 passed, 25 ignored; `cargo test --no-default-features --features rustls-ring,maildir` 342 passed; `cargo doc` with its one warning of before
