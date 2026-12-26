---
cairn: delta
change: pre-merge-review
---

## ADDED Requirements

### Requirement: The JMAP URL templates are filled encoded
JMAP SHALL fill the session's `downloadUrl` and `uploadUrl` templates (RFC 8620 sections 6.1 and 6.2) through io-jmap's `JmapSession::resolve_download_url` and `resolve_upload_url`, each variable percent-encoded, so a blob or account id the server gives stays one component of the URL, a `/`, `?` or `#` in it never changing the resource fetched. An error about such a URL SHALL NOT print it, as it may carry an access token in its query, and a URL a JMAP, Gmail or Graph error names (an unexpected redirect, a refused `msgraph` page token) SHALL go through io-http's `HttpUrlLog`, its query values redacted and its userinfo marked.

#### Scenario: A blob id holding a slash
- GIVEN a JMAP email whose `blobId` is `B/1?x#y`, the session's `downloadUrl` being `<origin>/download/{accountId}/{blobId}`
- WHEN `message read` downloads it
- THEN the request goes to `/download/A/B%2F1%3Fx%23y`

### Requirement: A lost connection ends a session
Once a command of an IMAP, SMTP or ManageSieve session lost its connection (an end of stream, a network failure, a timeout, an answer cut short), the host SHALL refuse every later command of that session without writing it, failing as the connection lost. SMTP and ManageSieve do not tag their replies, so a reply arriving late would otherwise answer the next command, and the late untagged data of an IMAP command would land in the next command's result. A sent message's copy losing the connection of the storage's IMAP session it is filed on SHALL leave that session lost too, and a send asked on a lost session SHALL fail before anything is sent.

#### Scenario: A late IMAP answer
- GIVEN an IMAP session whose `NOOP` timed out, the server answering it late with an untagged `LIST` line
- WHEN the next command runs on that session
- THEN it fails with `IMAP connection lost: reconnect before sending a command`, nothing written to the server

### Requirement: Minimum Rust version
Himalaya SHALL build with Rust 1.92 or later, the version Cargo.toml's `rust-version` and the README's build instructions name: the first one compiling the client macros of io-imap and io-smtp its default backends use.

## MODIFIED Requirements

### Requirement: Network deadlines
Every network host (IMAP, SMTP, ManageSieve, the HTTP host of JMAP, Gmail and Microsoft Graph, and the host a send runs on) SHALL bound the connect to each address the server's name resolves to, the TLS handshake, each read and each write at one minute, the one constant `net::NET_TIMEOUT`, each socket operation its own budget, so a slow but progressing transfer never runs out of it and a server going silent on an otherwise healthy connection ends the command instead of blocking for ever. The name resolution itself has no deadline of Himalaya's (pimalaya-stream asks the system resolver, which cannot be bounded), and a name resolving to several addresses may take a minute for each of them. A socket reporting its deadline passed (`EAGAIN` on Unix, the Windows spelling of an expired deadline) SHALL fail its request with the network's timeout (`Network request timed out`), never a raw errno. The transport SHALL retry no call the system interrupts (`EINTR`), which fails its request.

#### Scenario: A silent SMTP server
- GIVEN an SMTP server accepting the connection and never writing
- WHEN `message send` runs, with or without `--save`, or `account check`
- THEN each send exits 1 after about a minute with `SMTP greeting failed`, `Network request timed out` among its sources, and `account check` exits 3, its `smtp` row `ok: false` with the same error

### Requirement: mbox writes lock and rewrite in place
Every mbox write SHALL go through io-mbox under the dotlock and the fcntl lock, each one skippable through `mbox.lock.dotlock` and `mbox.lock.fcntl`, waiting `mbox.lock.timeout` seconds for a busy one. Flag changes and removals SHALL rewrite the file in place, the whole set of messages a command names in one rewrite. A move SHALL copy then remove, so an interruption leaves the messages in both files. A rewrite's temporary file SHALL be created beside the mbox, sharing its filesystem and outliving a reboot, and in the system's temporary directory only when the mbox's directory refuses it (a spool directory the user cannot write to), as io-mbox's own client does: the alternative is no flag change nor removal on such a spool at all. A copy back failing there keeps the only intact tail of the file in that directory, named in the error, to recover before the system clears it. A lock another process holds past the timeout SHALL fail with `store-busy`, and a dotlock the user may not create SHALL fail naming `mbox.lock.dotlock = false`. A `Content-Length` (mboxcl, mboxcl2) SHALL be trusted only when its range ends on a message boundary, a blank line then a `From_` line or the end of the file.

### Requirement: mbox reads go through a cache
The mbox backend SHALL keep, per file, the io-mbox scan index and the envelope of every message already parsed, or that it holds no header field, under `<XDG cache>/himalaya/mbox/`, a directory created and kept at mode 0700, each file written at 0600 whatever the umask, the cache holding the subject, sender, recipients and Message-ID of every message. Every operation SHALL sync the index first, so an unchanged file is not scanned and a delivery is scanned alone, and a listing SHALL parse only the messages the cache lacks. Saving it SHALL take one pass over the index and one over the envelopes, whatever their number. Each save SHALL write a temporary file of its own beside the cache (a random name, created exclusively, removed when the save fails) and rename it over the cache, so two runs saving at once never install a torn cache nor remove each other's file. The cache SHALL be disposable: a missing, stale or unreadable one is rebuilt, failing to write one is not an error, and a read, a listing or a search finding an entry stale SHALL rebuild the index and retry once. A flag change or a removal the file refuses as stale, before anything is written, SHALL rebuild the index, plan its edits again from it and write once more, the file then being scanned whole under the lock.

### Requirement: pimdir is a reader and a producer, never the owner
The pimdir backend SHALL treat the store as a possibly-partial cache owned by the sync engine. `get_message` on an item whose body is not local (`level < Full`, no stored object, or a stored object whose blob file is gone, pimdir GUIDE §14) SHALL fail with the code `body-pending` (commands, "A JSON error carries a stable code"), the cue to sync, not a data-loss error; the item still lists.

Reads SHALL go through `PimdirReader`, the role that takes no lock (pimdir STORAGE §8) and carries no write at all, so a sync in flight neither blocks Himalaya nor is blocked by it, and the backend cannot drain the queue or sweep the store even by mistake.

The store's search index (index.db) SHALL be opened read-only, never created, rebuilt nor refreshed: the sync engine owning the store builds and refreshes it (search, "pimdir searches through the store's index").

An envelope SHALL be built from the item's typed mail summary and the addresses joined to it (pimdir STORAGE Annex A.1, A.6): every `From` and `To` address with its display name, the `In-Reply-To` list, the date, the size and the attachment mark as stored, with no body read. `hasAttachment` SHALL be `true` or `false` as the store marks it, and `null` on a row that holds no mark. A listing SHALL take the store's own order, newest first, the mail sort key being the date.

The reader SHALL overlay the queue (pimdir STORAGE §15.4), so an action this client staged is visible on the next read rather than on the next sync: a staged `set-flags`, `update`, `remove`, `move` or `copy` changes what a listing shows. A row the owner would park folds into nothing: a `remove` or a `move` staged on a message a sync left in conflict leaves it listed where it was, and a `move` brings it into no other mailbox; so does a `move` into a mailbox no source syncs (pimdir SYNC §7), which the owner parks. Each addresses a message that already exists and keeps its public id, so a staged write never changes how a message is addressed.

A write SHALL be staged as a queued `PimdirAction` through a producer handle (`store_flags`→`SetFlags`, `add_message`→`Add`, `copy_messages`→`Copy`, `move_messages`→`Move`, `delete_messages`→`Remove`), addressed by the public `seq`, for the store's owner to apply and push. The backend SHALL NOT write the index, load a collection, or run the owner's object sweep: a sweep run beside a sync destroys the bodies it has streamed but not yet attached, which STORAGE §14 explicitly invites it to leave pending. A body an action references SHALL be written to the blob store in the transaction appending the action, the queue row being what pins it. The rows one flag change, copy, move or delete stages SHALL be appended as one batch (pimdir STORAGE §15.1, io-pimdir `enqueue_batch`), each passing the capability gate (§15.6) once: an id the gate refuses, or the store failing, leaves none of them staged, the failure naming the id the gate refuses, so a rerun stages each row once.

`SetFlags` carries the whole set the message is left with. An add or a remove, the `\Seen` a read stages included, SHALL also state as `base` the set it was read from (pimdir STORAGE §15.3), so the owner applies the change alone to the set the message holds by then and a flag a sync landed or removed while the row waited survives; a `set` SHALL state none, replacing whatever the message holds. A `Remove` SHALL name no body it read (`if_match`) and resolve no conflict (`resolves`): it deletes whatever the message holds, and the owner parks it over a message a sync left in conflict, Himalaya deciding no conflict. A `Move` states no resolution either (pimdir SYNC §7), so the owner parks it over such a message too, the move `message delete` makes to the trash included, nothing staged in either mailbox: its row reads `parked` in `pimdir queue show` and in the `pimdir queue list` of the mailbox the message stays in, its error naming the diverging body. A `Copy` meets no conflict. An add or a remove on a set the store reports as unknown SHALL be refused, saying the message's flags were never synced: it has no markers to build on, and the replacement would erase whatever the server holds. A `set` replaces the whole set, so it SHALL stage one regardless. A change whose replacement set equals the set the message shows SHALL stage nothing for it, the message still counting as found. pimdir has no native trash.

An added message SHALL derive its link id through io-pimdir's mail derivation (`summary::mail::derive`), the one implementation of STORAGE Annex A.1, which is the bare `Message-ID` with nothing prepended, and SHALL name it on the queued `Add`. The action carries no summary: the owner derives the summary and the sort key from the body when it applies the action, through the same call, so the two never disagree. An `Add` whose link id the mailbox already holds live, or has an `add` queued under, SHALL be refused with the code `item-duplicate` through io-pimdir's `enqueue_with_body`, and nothing SHALL be queued nor written: the owner would park such a row (pimdir STORAGE §15.3) rather than deduplicate against the stored copy or mint a second key. Minting is the store's answer to what a source hands over; refusing is its answer to a producer authoring a message the collection already has. An `add` still parks when the source lists the same `Message-ID` after it was staged.

#### Scenario: A move over a message in conflict
- GIVEN a pimdir draft a sync left in conflict
- WHEN `himalaya message move` queues it to another mailbox, and the sync engine then drains the queue
- THEN the draft stays listed in its mailbox and the other mailbox never lists it, before the drain and after
- AND `pimdir queue list` on its mailbox and `pimdir queue show` on its row read `parked`, the error naming the diverging body

#### Scenario: An add on flags never synced is refused
- GIVEN a pimdir message whose flags the sync engine never read
- WHEN `himalaya flag add -m imap/INBOX -f flagged 42` runs
- THEN the command fails saying the flags of `42` were never synced, and nothing is queued

#### Scenario: A flag the message carries already
- GIVEN a pimdir message showing `\Seen`
- WHEN `himalaya flag add -m imap/INBOX -f seen 6` runs
- THEN no row is queued, and the command reports one message found

#### Scenario: A body purged under a held item
- GIVEN a pimdir item whose stored object's blob file is gone
- WHEN `message read` runs on it
- THEN the command fails with the code `body-pending`

### Requirement: A pimdir body is written under the staging lock
A pimdir write carrying a body (`add_message`, `send_message`) SHALL hand the body to its producer with the action in one step (`enqueue_with_body`): the capability gate and, for an add, the duplicate check run on the bytes in hand, then the body is written inside the producer's staging window (pimdir STORAGE §8) and the row pinning it appended, in one transaction. A write refused by the gate or the duplicate check SHALL leave no body in the blob tree. No body SHALL reach the blob tree while a collector holds the lock: the write waits for it. The gate reads a collection's own row before its source's (pimdir STORAGE §15.6): a source declaring `mail.message.add` `none` and `full` on the folder of its drafts role, as neverest declares a Graph source, SHALL see an add to any other mailbox refused with `unsupported`, naming the mailbox and the declared detail, nothing queued, rather than queued for every sync to reject.

#### Scenario: A collector running beside a staged add
- GIVEN a pimdir store whose collector holds `objects.lock` exclusively
- WHEN a message is added to a mailbox
- THEN no body is written until the collector releases the lock, and then the body lands and its `add` is queued

#### Scenario: A refused add
- GIVEN a pimdir mailbox holding a message whose `Message-ID` is `d1@x.org`
- WHEN another body with that `Message-ID` is added to it
- THEN the add fails with `item-duplicate` and its body is not in the blob tree

#### Scenario: An add where the source adds nothing
- GIVEN a pimdir account whose `msgraph` source declares `mail.message.add` `none` with the detail `Drafts only`, and `full` on `msgraph/Drafts`
- WHEN `himalaya message add -m msgraph/Archive` stages a message
- THEN the command fails with the code `unsupported`, naming `msgraph/Archive` and `Drafts only`, and neither a row nor a body is left; the same add to `msgraph/Drafts` is queued

### Requirement: Graph batches four requests at a time
Graph SHALL send its `$batch` requests (the well-known folder lookup, the folder check of message ids, the `PATCH`, copy, move and `DELETE` of a write) at most four sub-requests to a batch, Graph serving at most four concurrent requests per mailbox and throttling the others. A sub-request answered 429, whatever its method, or 500, 502, 503 or 504 to a safe method (`GET`, `HEAD`, `OPTIONS`, `TRACE`) SHALL be sent again, up to three times, after the longest `Retry-After` its round asked for (1 second without one, 10 at most); one still failing SHALL keep its last status.

### Requirement: Gmail batches fifty calls at a time
Gmail SHALL send its batched calls (the `messages.get` of a listing or of an id lookup, the `messages.modify` and `messages.delete` of a write) at most 50 to a batch, as Google advises for Gmail. A call answered 429 or 403 for a rate limit (`rateLimitExceeded`, `userRateLimitExceeded`, `quotaExceeded`), whatever its method, or 500, 502, 503 or 504 to a safe method (`GET`, `HEAD`, `OPTIONS`, `TRACE`, a `messages.get`), SHALL be sent again, up to three times, after the longest `Retry-After` its round asked for (1 second without one, 10 at most); one still failing SHALL keep its last answer. A call the batch answer left unanswered SHALL NOT be sent again.

#### Scenario: A throttled part
- GIVEN a write of 52 messages, Gmail answering the second call of the first batch 429 once
- WHEN the write runs
- THEN it sends a batch of 50 calls and one of 2, then the second call alone, and every message is written

#### Scenario: A write answered 5xx
- GIVEN a `messages.delete` Gmail answers 503 in a batch, the delete having possibly landed
- WHEN the write runs
- THEN the call is not sent again, and the message is reported failed with that answer rather than as not found on a second attempt

### Requirement: Multi-account schema
The config SHALL be multi-account: a top-level block holding shared defaults, plus `[accounts.<name>]` blocks. Each account carries at most one storage backend sub-block (`imap`, `jmap`, `gmail`, `msgraph`, `maildir`, `mbox`, `pimdir`) and optional service sub-blocks for `smtp` and `sieve`.

The `sieve` block SHALL accept `sieve://`, `sieves://`, and `unix://` servers, and SHALL expose the shared TLS and SASL vocabulary, every mechanism the other backends accept reaching ManageSieve too.

A bare authority SHALL resolve to `sieve://`, where the `imap` and `smtp` blocks resolve theirs to the implicit-TLS scheme: RFC 5804 registers one port, 4190, and defines STARTTLS as the way to TLS on it, so an implicit-TLS default would reach nothing on a stock server. `sieves://` SHALL stay accepted for the deployments listening for a TLS handshake straight away. `sieve.starttls` left unset SHALL follow the scheme, on for `sieve://` and off for the other two, and setting it on a `sieves://` server SHALL be an error.

A mechanism disclosing a reusable credential (`plain`, `login`, `oauthbearer`, `xoauth2`, and IMAP's `LOGIN` command) SHALL be refused over a cleartext connection (an `imap://`, `smtp://` or `sieve://` server without STARTTLS) unless the block's `allow-cleartext-auth` is set (`imap.allow-cleartext-auth`, `smtp.allow-cleartext-auth`, `sieve.allow-cleartext-auth`, off by default), the configuration RFC 5804 section 5 asks of ManageSieve, applied to IMAP and SMTP alike, before the credential is sent: the failure names the mechanism (`PLAIN SASL mechanism refuses to travel over a cleartext connection`), uncoded, exit 1, and `account check` reports it on the backend's row. `scram-sha-256`, which discloses no password, `anonymous` and a `unix://` socket are not refused.

#### Scenario: A password over a cleartext IMAP server
- GIVEN an account whose `imap.server` is `imap://mail.example.org` without `imap.starttls`, signing in with `imap.sasl.plain`
- WHEN a command connects
- THEN it fails before sending the password, unless `imap.allow-cleartext-auth = true`

### Requirement: Himalaya is an io-free host
Himalaya SHALL run every coroutine of the io-free libraries (io-imap, io-smtp, io-managesieve, io-jmap, io-gmail, io-msgraph, io-maildir, io-mbox, io-pim) on a host of its own implementing the library's client trait (`ImapClient`, `SmtpClient`, `ManagesieveClient`, `JmapClient`, `GmailClient`, `MsgraphClient`, `MaildirClient`, `MboxClient`) over pimalaya-stream's `NetHost`, `FsHost`, `ProcessHost` and `TimeHost` (the mbox host answering its locks with io-mbox's `MboxLockHost` besides), and send through io-pim's `pim_mail_send` on such a host. src/ SHALL use no std client of a family crate (`*ClientStd`); io-oauth's stays in the live suites alone.

### Requirement: A session connects once
Every command SHALL run over a session holding one optional client per kind: a client SHALL be built the first time a command needs it and kept for the commands after it. A command that fails SHALL drop the client it ran on, so the next command builds it again; the failed command SHALL NOT be retried. A unified client a command left with its IMAP connection lost (a sent message's copy failing on it, a filed copy's UID lookup, both reported without failing the command) SHALL be dropped as well. A one-shot run SHALL use a fresh session for its single command.

## REMOVED Requirements

### Requirement: A lost connection ends an SMTP or ManageSieve session
Replaced by *A lost connection ends a session*, which adds IMAP.
