---
cairn: tasks
change: the-app-catalogue
---

# Tasks

- [x] Manifest: pimalaya-stream and io-proxy dropped, io-free-hosts (env, fs, net, process, random, std, time) and io-socks pinned, the libraries without their removed `std` client features, pimalaya-config with `net`
- [x] src/app.rs, the one `app!`, and `App::open`
- [x] src/net.rs builds each client's `NetView` from pimalaya-config's `profile_view`; src/proxy.rs, src/tls.rs, src/config/proxy.rs and src/config/tls.rs removed
- [x] src/secret.rs resolves a client's secrets before its sessions; `SaslConfig::try_into_sasl` reads the resolver
- [x] Configuration loaded through `toml::load`, `shell::expanded` on the expanded fields
- [x] IMAP, SMTP, ManageSieve, JMAP, Gmail, Microsoft Graph, Maildir and mbox clients on their `App`, every host removed
- [x] The send through io-pim on an `App` (`PimSend`), the IMAP copy on the storage's session
- [x] The session keeps the views (`NetViews`), every client lent its views by `SessionAccount::run`
- [x] Tests: the deadline and lost-connection tests of the hosts ported onto `App` over `net::view_with`, the HTTP script a test net module
- [x] fmt, clippy over the CI feature sets, tests, doc
- [x] CONTRIBUTING, CHANGELOG, src/lib.rs header, spec folded, log written, change archived
