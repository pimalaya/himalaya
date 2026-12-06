---
cairn: log
change: one-io-free-host
landed: 2026-12-06
---

# One io-free host

Himalaya is an io-free host: every coroutine of io-imap, io-smtp, io-managesieve, io-jmap, io-gmail, io-msgraph, io-maildir, io-mbox and io-pim runs on a host of its own over pimalaya-stream's `NetHost`, `FsHost` and `ProcessHost` (src/imap/host.rs, src/smtp/host.rs, src/sieve/host.rs, src/http.rs, src/maildir/host.rs, src/mbox/host.rs, src/pim.rs), each implementing the library's client trait, so the adapters kept their calls. No std client of a family crate is left in src/; io-oauth's stays in the live suites. The family crates are taken from their `coroutine-v2` branches (io-pim from master) by `[patch.crates-io]` git pins, io-proxy among them.

## What landed

- IMAP, ManageSieve and SMTP on their own hosts, the network settings per profile (SMTP its own block's TLS and proxy), the SCRAM nonce drawn where the credentials are built.
- `message send` over SMTP through io-pim's `pim_mail_send`; with an IMAP store the copy is filed on the storage's session (`ImapPimBackend`), no second IMAP connection. A copy filed without `APPENDUID` whose `Message-ID` lookup fails is saved under a `null` id.
- JMAP, Gmail and Graph on one HTTP host, io-http's `HttpLayer`: one connection per origin, JMAP following the session's origins (RFC 8620), redirects decided as the coroutine proposes, `http/1.1` offered by ALPN on an empty `alpn` list, Gmail and Graph connecting at their first request.
- Maildir and mbox on their own hosts; an mbox replaced under a write or kept rewriting through an index scan is `store-busy`.
- One deadline, `net::NET_TIMEOUT` (one minute), bounding the connect, the TLS handshake, each read and each write on every network host; SMTP and ManageSieve refuse every command after a lost connection.
- The re-lock of 2026-12-06 onto every family head (io-free fa6d477, pimalaya-stream 842893a, io-proxy 14c92a2, io-http a9cc39d, io-imap ce800e6, io-smtp b5256d4, io-jmap d6c4f45, io-gmail 2a34ae2, io-msgraph f929198, io-maildir df1ae57, io-mbox 96eed86): io-http resends only a safe method, pimalaya-stream refuses an `https` proxy and an invalid proxy variable and percent-decodes a proxy URL's credentials, io-gmail traces no request body. src/proxy.rs refuses `proxy.username` and `proxy.password` that could never authenticate by the URL's rule.
- The owner's rulings of 2026-12-06, written as requirements: a credential goes only to the configured origin and the session's (held by JMAP's session discovery and templates, Gmail's constant endpoints and `api_url`, Graph's `msgraph_page_get`; two Graph sites in src/msgraph/backend.rs followed an `@odata.nextLink` unchecked, a defect this change's HTTP host introduced and fixed before any release, now through `page_get`, with two tests failing on the code before); the HTTP host follows the session's origins and decides redirects as the coroutine proposes; every network host bounds connect, read and write at one minute; the SMTP and ManageSieve hosts refuse every command after a lost connection.
- CHANGELOG `[Unreleased]`: the deadlines, the JMAP origins, Gmail and Graph connecting late, the error chain, the copy on the storage's session, the TLS features, `account check`'s SMTP session, the ALPN default, the filesystem wording, the mbox `store-busy` cases, the `GET` resend, the proxy refusals (three **BREAKING**), the proxy credentials decoded, the Gmail trace.

Verified: 930 tests pass, 25 ignored (the live suites); clippy clean over the CI `features` sets; the live comparisons the tasks list (IMAP and ManageSieve on Dovecot and Stalwart, JMAP on Stalwart, Maildir and mbox scratch stores, a silent SMTP server) ran on the steps before the re-lock, not after it.

## Capabilities moved

- [packaging](../spec/packaging.md): the introduction (io-free hosts, not blocking `*Std` clients); added *Himalaya is an io-free host*; *TLS provider features* forwarded to pimalaya-stream alone.
- [backends](../spec/backends.md): the introduction (a wrapper over Himalaya's host); *Network transport resilience* replaced by *Network deadlines* (connect, handshake, read and write at one minute, no `EINTR` retry, a silent SMTP server scenario); added *A lost connection ends an SMTP or ManageSieve session*, *The HTTP host follows the session's origins* (one connection per origin, redirects as the coroutine proposes, the `GET` resend, the ALPN default) and *A credential stays on its server's origins* (with the Graph next-link scenario); *Sending transport* through io-pim, the copy on the storage's session; the send's copy saved under a `null` id when its lookup fails.
- [commands](../spec/commands.md): the ManageSieve module over `SieveHost`; `store-busy` covers an mbox replaced under a write or rewritten through an index scan.
- [config](../spec/config.md): *A proxy is set per account and per backend*: the first proxy variable alone, an invalid one failing; `https` refused; credentials decoded, and refused when they could never authenticate.
- [provider-quirks](../spec/provider-quirks.md): *JMAP download host may differ* follows the session's `downloadUrl` and `uploadUrl` origins, one connection per origin.

## Left open

- The owner's redirect policy of Himalaya's own (origins trusted from the configuration, answered in the HTTP host before the layer): until ruled, the coroutines' proposals stand, so a cross-origin JMAP discovery (`https://fastmail.com/.well-known/jmap` answering 302 to `https://www.fastmail.com/...`, not checked live) fails with `unexpected redirect`.
- Defect 2 of cairn/changes/adapter-defects-from-the-io-pim-trial (IMAP's `add_message` reporting a failed `Message-ID` lookup as a failed add) stays there.
- The three **BREAKING** proxy entries of `[Unreleased]` make the next release a major unless the owner rules otherwise.
