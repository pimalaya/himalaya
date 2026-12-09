---
cairn: delta
change: no-user-visible-change
---

## ADDED Requirements

None.

## MODIFIED Requirements

### Requirement: Himalaya declares one io-free catalogue
Himalaya SHALL run every coroutine of the io-free libraries (io-imap, io-smtp, io-managesieve, io-jmap, io-gmail, io-msgraph, io-maildir, io-mbox, io-pim) on one catalogue of its own, declared once with io-free's `app!` in src/app.rs: io-free-hosts' `env`, `process`, `random` and `time` modules, io-mbox's lock host as the filesystem module when mbox is built (io-free-hosts' `fs` otherwise), io-imap's tag module when IMAP is built, and as the net module io-free-hosts' own beside a second one for the profiles added once the `App` is built (src/app/late.rs), its streams marked in their handle. A client SHALL own its `App` and the library's session value, and call the libraries' extension traits on it; src/ SHALL write no host of its own but that net module, and pump no coroutine by hand. The `App` SHALL own the `NetView` of the backends the client connects, shared with its net module, leaking none, and SHALL lend the terminal to a secret command so that it can prompt. A client's secrets SHALL be resolved into pimalaya-config's `SecretResolver` before its sessions open, and the configuration SHALL load through pimalaya-config's loader on a catalogue of its own.

### Requirement: A proxy is set per account and per backend
An account's `proxy` SHALL apply to every network backend of that account (IMAP, SMTP, ManageSieve, JMAP, Gmail, Microsoft Graph) whose own block names no `proxy`, and a backend's own `proxy` SHALL win over it. With neither, the connection SHALL read the `all_proxy` and `https_proxy` environment variables (`all_proxy` first, lowercase before uppercase, an empty value unset), honouring `no_proxy`; only the first variable set SHALL be read, and one that is not a proxy URL SHALL fail the connection, naming the variable and never its credentials, rather than connect around it.

`proxy.url` SHALL take `socks5://`, `socks5h://` or `http://`, its user info percent-decoded; an `https://` proxy SHALL be refused, Himalaya speaking no TLS to a proxy. `proxy.username` and `proxy.password` SHALL override the URL's user info, the password being a secret like any credential; a password without a username SHALL be rejected. Credentials that could never authenticate SHALL be refused when the backend is built, the URL's and the overriding ones alike, the error never showing them: SOCKS5 ones outside 1 to 255 octets (RFC 1929), a username without a password included, and an HTTP username holding a colon (RFC 7617).

### Requirement: Sending transport
Backends that self-send (JMAP, Gmail, Graph) SHALL route `send_message` through their own API, and pimdir through its queue. Storage backends that cannot send (IMAP, Maildir, mbox) SHALL send through the account's SMTP transport, io-pim's `pim_mail_send` over io-smtp's `SmtpPimBackend` on the client's `App` (src/pim.rs), io-smtp parsing the RFC 5321 envelope from the raw message headers. With an IMAP store and a copy to save, the same run SHALL file the copy through io-imap's `ImapPimBackend` on the storage's own IMAP session, opening no second IMAP connection, SMTP connecting with its own block's TLS and proxy, which join the session's `App` at the send, so that the `smtp` proxy's password command runs then, never when the session opens; the checks a save makes (the capabilities, the mailbox) SHALL come before the send, a failing one sending without a copy. An envelope address holding a control character SHALL fail the send wherever the envelope is derived from the headers, the pimdir queue included, and an address io-smtp refuses as an RFC 5321 mailbox (a space, a line break, a second `@`) SHALL fail an SMTP send before `MAIL FROM`, the error naming the address with its control characters escaped. The transmitted message SHALL NOT carry the `Bcc:` field (RFC 5322 3.6.3), which io-smtp removes after the envelope is derived. The protocol-level `smtp send` SHALL transmit its message verbatim, its envelope being explicit, and SHALL refuse a `--mail-from` or `--rcpt-to` io-smtp refuses when the command line is read, a quoted local part and an address literal being taken. Its `--notify`, `--ret` and `--envid` SHALL request delivery status notifications (RFC 3461), `NOTIFY` going on every `RCPT TO` and `RET` and `ENVID` on `MAIL FROM`; the command SHALL fail before `MAIL FROM` when the server does not announce `DSN`, and SHALL refuse `never` combined with another condition and an `ENVID` needing xtext encoding or longer than 100 characters. The unified `message send` requests none.

## REMOVED Requirements

None.
