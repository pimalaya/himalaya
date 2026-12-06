---
cairn: change
id: one-io-free-host
status: active
created: 2026-12-05
---

# One io-free host

## Why

The owner ruled on 2026-12-05 (io-pim cairn/changes/backends-with-their-own-network) that an application is an io-free host and uses no std client: those stay in the libraries, behind their features, for users wanting a client ready to use. Himalaya ran its IMAP session on io-imap's `ImapClientStd`, beside the io-pim host it sends through, so a send filing its copy through io-pim would open a second IMAP session.

## What

1. IMAP on Himalaya's own host: src/imap/host.rs answers the network with pimalaya-stream's `NetHost` and the tags with its own generator, and implements io-imap's `ImapClient`, so the adapter keeps its calls. The SCRAM client nonce, drawn by the std client before, is drawn where the credentials are built (src/sasl.rs).
2. Network settings per profile (io-free `NetProfile`), each block of the account its own.
3. Send and file through `pim_mail_send` on that one host, `ImapPimBackend` taking the session the host opened; the copy path of the other stores unchanged until they serve `mail.message.add`.
4. JMAP, Gmail and Microsoft Graph on Himalaya's own HTTP host: src/http.rs `HttpHost` runs io-http's `HttpLayer` over pimalaya-stream's `NetHost`, one connection per origin, a read, connect and write waiting one minute at most, and implements io-jmap's `JmapClient`, io-gmail's `GmailClient` and io-msgraph's `MsgraphClient` over the context each backend gives it (credential, session, mailbox owner), so the adapters keep their calls. `JmapClientStd`, `GmailClientStd` and `MsgraphClientStd` go unused; io-oauth's std client stays in the live tests only.

5. SMTP on Himalaya's own host: src/smtp/host.rs `SmtpHost` implements io-smtp's `SmtpClient` for `smtp send`, `smtp raw` and `account check`, with the lost flag of the ManageSieve host, so no std client of a family crate remains in src/. Every host takes its read deadline from pimalaya-stream's `NetHost::set_read_timeout` beside the connect and write ones, all set from one constant, `net::NET_TIMEOUT`, the one-minute budget of cairn/spec/backends.md; `PimHost::new`, which sent with no deadline at all, takes it too.

Each step keeps the suite, the `--json` outputs and the exit codes of the `coroutine-v2` head before it.
