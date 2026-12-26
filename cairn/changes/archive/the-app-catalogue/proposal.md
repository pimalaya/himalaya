---
cairn: change
id: the-app-catalogue
status: landed
created: 2026-12-09
---

# The app catalogue

Phase 6 of io-free's change the-app-catalogue (io-free cairn/changes/the-app-catalogue): Himalaya is the reference application of the plan, rewritten once onto the catalogue its libraries now extend.

## Why

Himalaya ran each library on a host of its own: src/imap/host.rs, src/smtp/host.rs, src/sieve/host.rs, src/http.rs, src/maildir/host.rs, src/mbox/host.rs and src/pim.rs each built pimalaya-stream's `NetHost`, `FsHost` or `ProcessHost`, pumped the coroutines in a hand-written loop and implemented the library's client trait. src/proxy.rs, src/tls.rs, src/config/proxy.rs and src/config/tls.rs repeated the family's TLS and proxy tables and turned them into pimalaya-stream's types. The libraries dropped their client traits for extension traits over io-free's `Run`, pimalaya-stream became io-free-hosts' modules, and pimalaya-config took the tables, the loader and the secret resolver.

## What

- One catalogue, src/app.rs: io-free's `app!` naming io-free-hosts' net, env, process, random and time modules, the filesystem module (io-mbox's lock host when mbox is built, io-free-hosts' otherwise) and io-imap's tag module when IMAP is built. `App::open(&view)` builds it, lending the terminal to a secret command.
- A client owns its `App` and the library's session value (`ImapSession`, `SmtpSession`, `ManagesieveSession`, `JmapClientState`, `GmailSession`, `MsgraphSession`, `MaildirSession`, `MboxSession`); commands call the libraries' extension traits on it (`app.imap_mailbox_select(&mut session, ..)`).
- The configuration projects the net module's view: src/net.rs builds a `NetView` per client from pimalaya-config's `profile_view`, one profile per backend (the storage on the default profile, SMTP on `net::SMTP`), every socket operation bounded by `NET_TIMEOUT`. The session keeps each view (`NetViews`) for its clients' life, so a client built again after a failure takes its configuration anew.
- Secrets are resolved into pimalaya-config's `SecretResolver` before a client's sessions open (src/secret.rs), then read without I/O; io-pim takes them as raw values, its memo bridge gone.
- The configuration loads through `pimalaya_config::toml::load` on a catalogue of its own, its paths expanded by `shell::expanded`.
- Removed: every host, the pump loops, the proxy and TLS glue and the duplicated tables; pimalaya-stream and io-proxy leave the manifest, io-free-hosts and io-socks join it.

Behaviour stays, but for the proxy a backend takes from the environment, now io-free-hosts' decision (see the delta), and a password command of an `smtp` proxy running when a unified client over IMAP is built.
