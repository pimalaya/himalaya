---
cairn: delta
change: the-app-catalogue
---

# Delta

## ADDED Requirements

In packaging.md:

### Requirement: Himalaya declares one io-free catalogue
Himalaya SHALL run every coroutine of the io-free libraries (io-imap, io-smtp, io-managesieve, io-jmap, io-gmail, io-msgraph, io-maildir, io-mbox, io-pim) on one catalogue of its own, declared once with io-free's `app!` in src/app.rs: io-free-hosts' `net`, `env`, `process`, `random` and `time` modules, io-mbox's lock host as the filesystem module when mbox is built (io-free-hosts' `fs` otherwise), and io-imap's tag module when IMAP is built. A client SHALL own its `App` and the library's session value, and call the libraries' extension traits on it; src/ SHALL build no host and pump no coroutine by hand. The `App` SHALL be built from the `NetView` of the backends the client connects, which the session keeps, and SHALL lend the terminal to a secret command so that it can prompt. A client's secrets SHALL be resolved into pimalaya-config's `SecretResolver` before its sessions open, and the configuration SHALL load through pimalaya-config's loader on a catalogue of its own.

In backends.md:

### Requirement: The HTTP layer follows the session's origins
JMAP, Gmail and Microsoft Graph SHALL each keep one io-http `HttpLayer` on their client's `App`, keeping one connection per origin. JMAP SHALL send each request to the origin the session names for it (`apiUrl`, `downloadUrl`, `uploadUrl`, RFC 8620 section 2), whatever the configured server's host, so a server SHALL announce URLs Himalaya can reach. Gmail and Graph SHALL connect at their first request, not when their client is built.

The layer SHALL follow no redirect itself: a 3xx SHALL come back to its coroutine unchanged, and a redirect a coroutine asks about (io-http's `HttpRedirectDecide`) SHALL be decided as the coroutine proposes, so JMAP's session discovery follows a redirect within its origin with the credential and stops at another origin with `unexpected redirect`. A `GET` lost with a reused connection before any byte of its answer SHALL be sent once more on a new connection; a write (`POST`, `PUT`, `PATCH`, `DELETE`) SHALL never be sent twice, failing with the lost connection, its first attempt possibly landed.

The layer SHALL offer the ALPN identifiers of the backend's `alpn` list and no other: a list left out of the configuration defaults to `["http/1.1"]`, and an empty list offers none.

## MODIFIED Requirements

In packaging.md (and its introduction: one catalogue, the modules from io-free-hosts):

### Requirement: TLS provider features
The TLS providers SHALL be cargo features forwarded to io-free-hosts alone, the io-* libraries declaring none: `rustls-ring` (default), `rustls-aws`, `native-tls`.

In backends.md (and its introduction: a client owns its `App` and the library's session value):

### Requirement: Network deadlines
Every network session (IMAP, SMTP, ManageSieve, the HTTP connections of JMAP, Gmail and Microsoft Graph, and the SMTP session of a send) SHALL bound the connect to each address the server's name resolves to, the TLS handshake, each read and each write at one minute, the one constant `net::NET_TIMEOUT` given to the net module's view (`NetView`), each socket operation its own budget, so a slow but progressing transfer never runs out of it and a server going silent on an otherwise healthy connection ends the command instead of blocking for ever. The name resolution itself has no deadline of Himalaya's (io-free-hosts asks the system resolver, which cannot be bounded), and a name resolving to several addresses may take a minute for each of them. A socket operation the system interrupts (`EINTR`, a signal the process handles) SHALL run again, and a socket answering not ready before its deadline (`EAGAIN` on Unix, the Windows spelling of an expired deadline) SHALL be asked again for the time left, as io-free-hosts' net module does: neither fails the command. Once its deadline passed, the request SHALL fail with the network's timeout (`Network request timed out`), never a raw errno. Under `native-tls` a write on a socket not ready and a handshake are not run again, and fail as they came.

#### Scenario: A silent SMTP server
- GIVEN an SMTP server accepting the connection and never writing
- WHEN `message send` runs, with or without `--save`, or `account check`
- THEN each send exits 1 after about a minute with `SMTP greeting failed`, `Network request timed out` among its sources, and `account check` exits 3, its `smtp` row `ok: false` with the same error

### Requirement: A lost connection ends a session
Once a command of an IMAP, SMTP or ManageSieve session lost its connection (an end of stream, a network failure, a timeout, an answer cut short), the session (io-imap's, io-smtp's or io-managesieve's session value) SHALL refuse every later command without writing it, failing as the connection lost. SMTP and ManageSieve do not tag their replies, so a reply arriving late would otherwise answer the next command, and the late untagged data of an IMAP command would land in the next command's result. A sent message's copy losing the connection of the storage's IMAP session it is filed on SHALL leave that session lost too, and a send asked on a lost session SHALL fail before anything is sent.

#### Scenario: A late IMAP answer
- GIVEN an IMAP session whose `NOOP` timed out, the server answering it late with an untagged `LIST` line
- WHEN the next command runs on that session
- THEN it fails with `IMAP connection lost: reconnect before sending a command`, nothing written to the server

### Requirement: A send lends its message
A send SHALL hold the message once on Himalaya's side: the shared `send_message`, the send through io-pim (`PimSend::send_message`, `PimSend::send_and_file`) and the send and file on an IMAP session SHALL borrow its bytes (`&[u8]`), io-pim's params borrowing them in turn, and the caller SHALL give the same bytes to the save that follows, cloning none. The Gmail and Graph adapters SHALL read the message where it is, encoding it in a body of their own. The JMAP and pimdir adapters SHALL be handed a copy, JMAP's upload being the body of an HTTP request its layer is handed whole.

#### Scenario: A send with its copy over SMTP and IMAP
- GIVEN an IMAP store, an `smtp` block and a message to send and save
- WHEN `message send --save` runs
- THEN the message is held twice at most: by Himalaya throughout, by io-smtp during the SMTP transaction when it carries a `Bcc` field, then by the IMAP encoder while the copy is appended

### Requirement: Sending transport
Backends that self-send (JMAP, Gmail, Graph) SHALL route `send_message` through their own API, and pimdir through its queue. Storage backends that cannot send (IMAP, Maildir, mbox) SHALL send through the account's SMTP transport, io-pim's `pim_mail_send` over io-smtp's `SmtpPimBackend` on the client's `App` (src/pim.rs), io-smtp parsing the RFC 5321 envelope from the raw message headers. With an IMAP store and a copy to save, the same run SHALL file the copy through io-imap's `ImapPimBackend` on the storage's own IMAP session, opening no second IMAP connection, SMTP connecting with its own block's TLS and proxy; the checks a save makes (the capabilities, the mailbox) SHALL come before the send, a failing one sending without a copy. An envelope address holding a control character SHALL fail the send wherever the envelope is derived from the headers, the pimdir queue included, and an address io-smtp refuses as an RFC 5321 mailbox (a space, a line break, a second `@`) SHALL fail an SMTP send before `MAIL FROM`, the error naming the address with its control characters escaped. The transmitted message SHALL NOT carry the `Bcc:` field (RFC 5322 3.6.3), which io-smtp removes after the envelope is derived. The protocol-level `smtp send` SHALL transmit its message verbatim, its envelope being explicit, and SHALL refuse a `--mail-from` or `--rcpt-to` io-smtp refuses when the command line is read, a quoted local part and an address literal being taken. Its `--notify`, `--ret` and `--envid` SHALL request delivery status notifications (RFC 3461), `NOTIFY` going on every `RCPT TO` and `RET` and `ENVID` on `MAIL FROM`; the command SHALL fail before `MAIL FROM` when the server does not announce `DSN`, and SHALL refuse `never` combined with another condition and an `ENVID` needing xtext encoding or longer than 100 characters. The unified `message send` requests none.

In commands.md:

### Requirement: ManageSieve commands

When built with the `sieve` feature, the protocol-specific API SHALL expose `sieve capability`, `list`, `get`, `put`, `check`, `activate`, `deactivate`, `rename`, `delete`, and `raw`. Every command SHALL print a dedicated serializable output type: `activate`, `rename` and `delete` the receipt `{id}` naming the script, `activate` refusing an empty name as a usage error, exit 2, before connecting (RFC 5804 reads `SETACTIVE ""` as a deactivation), `deactivate` `{id}` naming the script active before it, `null` when none was, `check` and `put` `{name, warnings}`, `warnings` being the lines of the text a server attaches to an accepted script, one entry per line, `[]` when it sends none, and `name` `null` for a check. `put` and `check` SHALL accept script bytes from a file, inline arguments, or stdin.

The protocol SHALL live in io-managesieve, so this repository holds a `SieveClient` owning its `App` and io-managesieve's `ManagesieveSession`, one file per subcommand calling io-managesieve's `ManagesieveRun` on it, and its own serializable output types, exactly as the other protocol modules do.

In config.md:

### Requirement: A proxy is set per account and per backend
An account's `proxy` SHALL apply to every network backend of that account (IMAP, SMTP, ManageSieve, JMAP, Gmail, Microsoft Graph) whose own block names no `proxy`, and a backend's own `proxy` SHALL win over it. With neither, the connection SHALL take the proxy io-free-hosts' net module reads from the environment, honouring `no_proxy` and always reaching a loopback server directly: IMAP, SMTP and ManageSieve SHALL read `all_proxy` then `ALL_PROXY`, JMAP, Gmail and Microsoft Graph, offering an HTTP protocol by ALPN, `https_proxy` and `HTTPS_PROXY` before them, an empty value unset; only the first variable set SHALL be read, and one that is not a proxy URL SHALL fail the connection, naming the variable and never its credentials, rather than connect around it.

`proxy.url` SHALL take `socks5://`, `socks5h://` or `http://`, its user info percent-decoded; an `https://` proxy SHALL be refused, Himalaya speaking no TLS to a proxy. `proxy.username` and `proxy.password` SHALL override the URL's user info, the password being a secret like any credential; a password without a username SHALL be rejected. Credentials that could never authenticate SHALL be refused when the backend is built, the URL's and the overriding ones alike, the error never showing them: SOCKS5 ones outside 1 to 255 octets (RFC 1929), a username without a password included, and an HTTP username holding a colon (RFC 7617).

## REMOVED Requirements

In packaging.md: *Himalaya is an io-free host* (a host of its own per library over pimalaya-stream's `NetHost`, `FsHost`, `ProcessHost`, `TimeHost` and `RandomHost`), replaced by *Himalaya declares one io-free catalogue*.

In backends.md: *The HTTP host follows the session's origins*, replaced by *The HTTP layer follows the session's origins*.
