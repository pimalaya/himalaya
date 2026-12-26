---
cairn: delta
change: rebuild-from-a-flat-yardstick
---

## ADDED Requirements

### Requirement: Raw mbox writes keep a cache
The raw `mbox` message commands (add, copy, move) and flag commands SHALL keep, per file, the io-mbox scan index under `<XDG cache>/himalaya/mbox/`, a directory created and kept at mode 0700, each file written at 0600 whatever the umask, and SHALL sync it first, so an unchanged file is not scanned and a delivery is scanned alone. The envelopes an earlier version kept there SHALL be read and pruned to the index on save, no command adding one. The unified commands and the raw `mbox` create, rename, delete and list SHALL read and write no cache.

Saving it SHALL take one pass over the index and one over the envelopes, whatever their number. Each save SHALL write a temporary file of its own beside the cache (a random name, created exclusively, removed when the save fails) and rename it over the cache, so two runs saving at once never install a torn cache nor remove each other's file.

The cache SHALL be disposable: a missing, stale or unreadable one is rebuilt, and failing to write one is not an error. A flag change or a removal the file refuses as stale, before anything is written, SHALL rebuild the index, plan its edits again from it and write once more, the file then being scanned whole under the lock.

## MODIFIED Requirements

### Requirement: Unified operation set
Each backend's binding SHALL implement the io-pim capabilities it serves: mailbox list, create, rename and delete, envelope list and search, flag write, message get, add, copy, move and delete, submit, and, on JMAP and Gmail, vacation get and set. A backend that cannot model an operation opts out of it rather than emulating it, declaring the capability `none` in its rows (cairn/spec/commands.md, "Capability registry"), so the resolver refuses it before connecting.

### Requirement: IMAP move without the MOVE extension
The IMAP binding's `message_move` SHALL use `UID MOVE` (RFC 6851) when the server advertises `MOVE`. Otherwise it SHALL `UID COPY` the set to the target, then flag `\Deleted` the source UIDs really copied and, when the server advertises `UIDPLUS` (RFC 4315), `UID EXPUNGE` them. Without `UIDPLUS` it SHALL skip the expunge, leave the messages flagged in the source, and log that at debug. Nothing is flagged or expunged when the copy affected nothing. A plain `EXPUNGE` SHALL NOT be issued, so unrelated `\Deleted` messages stay.

### Requirement: An IMAP trash delete says how the trash deletes
The IMAP binding's `message_expunge`, which a delete in the trash runs, SHALL flag `\Deleted` the given UIDs and, when the server advertises `UIDPLUS`, `UID EXPUNGE` those it found, sending no expunge when it found none. `message delete` in the trash SHALL report `deleted` when the server advertises `UIDPLUS` and `flagged` otherwise, whatever it found, so a delete that found nothing never reads as flagged. Its text SHALL advise an expunge only when it flagged messages: an expunge removes every `\Deleted` message of the trash, those other clients flagged included.

#### Scenario: An unknown id in a UIDPLUS trash
- GIVEN a trash on a server advertising `UIDPLUS`
- WHEN `message delete -m Trash 999999` names no message it holds
- THEN it prints `deleted` with `count` 0 and a `message-not-found` entry, sends no `UID EXPUNGE`, advises no expunge, and exits 3

### Requirement: IMAP copy and move counts
The IMAP binding's `message_copy` and `message_move` SHALL count the source UIDs a `COPYUID` reports, a `COPYUID` whose UIDVALIDITY is `0` (forbidden by RFC 4315, sent by Mailo) included. Without a readable `COPYUID` (none sent, as by a server without `UIDPLUS` or a `UIDPLUS` server when nothing matched, or one malformed beyond that UIDVALIDITY) they SHALL count the requested UIDs a `UID SEARCH UID` finds in the source: after the `UID COPY`, which leaves the source untouched, or before a `UID MOVE`, which then moves only those and is not sent when none is present. A tagged `OK` alone SHALL NOT count as a message copied or moved. A `COPYUID` counting more messages than UIDs were asked SHALL be read as none sent, its two sets being ranges a server is free to announce in the billions.

### Requirement: IMAP flag counts
The IMAP binding's `flag_write` SHALL return how many of the given UIDs exist in the mailbox. A `UID STORE` echoing as many messages as UIDs given counts them all; one echoing fewer, which a server may do for a message whose flags did not change, SHALL be followed by a `UID SEARCH UID <set>` whose matches are the count. A removal from the trash, flagging `\Deleted`, SHALL count the same way, and SHALL `UID EXPUNGE` only when it found one.

### Requirement: A local listing holds a few messages at a time
A Maildir listing or search SHALL read its message files 64 at a time, building each one's envelope, and matching it against the filter, before the next files are read, so it holds the envelopes of the mailbox and the bytes of 64 messages at most, never every file. An mbox listing or search SHALL read its messages one at a time, building each one's envelope and handing its bytes to the filter, and drop them before the next message is read. A unified read, listing or search finding an mbox entry stale SHALL scan the file again and retry once.

### Requirement: Append gap
Graph SHALL add no message: a MIME message it creates stays a draft, so it declares `message.add` `none`, and a `message add`, or a save asked of a composer or of `message send`, is refused before connecting. Gmail SHALL add one through `messages.insert`, the mailbox and the flags becoming labels and the `Date:` header dating the message, without sending it or running filters. Every backend serves `envelope search` (see the search capability).

The `message_add` result SHALL carry an optional id, absent only when an IMAP or JMAP server acknowledges the write without reporting one. An IMAP `APPEND` acknowledged by the server SHALL stay a success when neither `APPENDUID` (RFC 4315) nor the fallback `Message-ID` search yields a UID, and a requested send SHALL go on. A send's copy acknowledged without `APPENDUID` SHALL stay saved under a `null` id when that search fails, so a retry never files it twice. An `APPEND` rejected by the server SHALL stay an error.

### Requirement: Sending transport
Backends that self-send (JMAP, Gmail, Graph) SHALL submit through their own API, and pimdir through its queue. Storage backends that cannot send (IMAP, Maildir, mbox) SHALL send through the account's SMTP transport, io-pim's `pim_message_send` over io-smtp's `SmtpPimBackend` on the storage's `App` (src/pim.rs), io-smtp parsing the RFC 5321 envelope from the raw message headers. With an IMAP store and a copy to save, the same run SHALL file the copy through io-imap's `ImapPimBackend` on the storage's own IMAP session, opening no second IMAP connection, SMTP connecting with its own block's TLS and proxy, which join the storage's `App` at the send, so that the `smtp` proxy's password command runs then, never when the session opens; the checks a save makes (the capabilities, the mailbox) SHALL come before the send, a failing one sending without a copy. An envelope address holding a control character SHALL fail the send wherever the envelope is derived from the headers, the pimdir queue included, and an address io-smtp refuses as an RFC 5321 mailbox (a space, a line break, a second `@`) SHALL fail an SMTP send before `MAIL FROM`, the error naming the address with its control characters escaped. The transmitted message SHALL NOT carry the `Bcc:` field (RFC 5322 3.6.3), which io-smtp removes after the envelope is derived. The protocol-level `smtp send` SHALL transmit its message verbatim, its envelope being explicit, and SHALL refuse a `--mail-from` or `--rcpt-to` io-smtp refuses when the command line is read, a quoted local part and an address literal being taken. Its `--notify`, `--ret` and `--envid` SHALL request delivery status notifications (RFC 3461), `NOTIFY` going on every `RCPT TO` and `RET` and `ENVID` on `MAIL FROM`; the command SHALL fail before `MAIL FROM` when the server does not announce `DSN`, and SHALL refuse `never` combined with another condition and an `ENVID` needing xtext encoding or longer than 100 characters. The unified `message send` requests none.

### Requirement: A send lends its message
A send SHALL hold the message once on Himalaya's side: io-pim's `pim_message_send` and each binding's `submit`, `message_add` and `message_file` SHALL borrow its bytes (`&[u8]`), and the caller SHALL give the same bytes to the save that follows, cloning none. The Gmail and Graph bindings SHALL read the message where it is, encoding it in a body of their own. The JMAP and pimdir bindings SHALL copy it themselves, JMAP's upload being the body of an HTTP request its layer is handed whole.

#### Scenario: A send with its copy over SMTP and IMAP
- GIVEN an IMAP store, an `smtp` block and a message to send and save
- WHEN `message send --save` runs
- THEN the message is held twice at most: by Himalaya throughout, by io-smtp during the SMTP transaction when it carries a `Bcc` field, then by the IMAP encoder while the copy is appended

### Requirement: Unified commands over a resolved transport
The unified commands SHALL run over the account's storage, one of Himalaya's backends (io-pim's `pim_backends!`, one variant per compiled-in backend), opened before the command, each verb resolved to a configured transport and run as its io-pim capability on the backend held. The verbs exchanging ids resolve to the storage backend: the first configured one the global `--backend` flag allows, local before network (Maildir, mbox, pimdir, JMAP, Gmail, Graph, IMAP). Sending resolves to the storage backend when it declares `submit` (JMAP, Gmail, Graph, pimdir), else to the SMTP transport, which SHALL connect for each send and close after it. `--backend` SHALL filter the resolution.

### Requirement: Capability registry
Each backend SHALL declare the unified capabilities it serves as `const` rows of its binding (io-pim's `PimCapabilities`, pimdir's in src/pimdir/pim.rs), compiled only with that backend, named in pimdir STORAGE Annex B's grammar without the domain word (`message.move`, `flags.answered`, `submit`, and `envelope.search.<option>` for each clause and sort key of the query), at a level: `full`; `partial`, with a detail saying what differs; `server`, with a detail saying what the server must advertise; or `none`, with a detail saying why and what serves it instead.

A backend SHALL declare a capability served only when its result is the one every other declarer gives, and declare `none` otherwise; a capability it declares no row for is `none`. Himalaya's resolver (src/unified/capability.rs) SHALL read these rows and add only its own policy: the storage order, the Maildir keyword rows read from the account, the sent copy Graph files itself, and what each unified leaf and argument reaches.

### Requirement: The unified command tree is the same in every build
The unified command tree SHALL be compiled in every build carrying a mail transport (any storage backend, or SMTP alone), whichever backends it compiles, dispatch alone being gated; a verb no compiled backend serves parses and fails with `capability-missing`. The unified commands' `json-schema` output and the error code vocabulary SHALL be identical across such builds. A protocol namespace exists with its feature.

Each unified leaf's `--help` SHALL end with a `Backends:` footer generated from the rows of the backends the build compiles, listing per capability it reaches the backends at each level and the details, then the capabilities only an argument reaches, each once, naming the arguments (`submit (with --send, --no-save)` on the composers). A build leaving backends out SHALL end the footer with a line naming them and the features that build them; the full build prints no such line.

#### Scenario: A build of the local backends
- GIVEN `--no-default-features --features maildir,mbox,pimdir`
- WHEN `himalaya envelope list --help` runs
- THEN the footer lists the Maildir, mbox and pimdir rows alone and ends with ``Left out of this build: imap, jmap, gmail, msgraph, smtp (rebuild with `--features imap,jmap,gmail,msgraph,smtp`)``

### Requirement: Protocol commands ignore backend selection
Each protocol command SHALL open its session or store through its backend's binding, the one the unified commands open (the `sieve` commands through their `SieveClient`), and run against that backend directly, ignoring `--backend`. The imap command mirrors IMAP's flat command list; gmail and msgraph track their REST resource domains; the filesystem backends expose only operations that map to their on-disk layout, leaving MIME rendering to the unified commands.

### Requirement: ManageSieve commands

When built with the `sieve` feature, the protocol-specific API SHALL expose `sieve capability`, `list`, `get`, `put`, `check`, `activate`, `deactivate`, `rename`, `delete`, and `raw`. Every command SHALL print a dedicated serializable output type: `activate`, `rename` and `delete` the receipt `{id}` naming the script, `activate` refusing an empty name as a usage error, exit 2, before connecting (RFC 5804 reads `SETACTIVE ""` as a deactivation), `deactivate` `{id}` naming the script active before it, `null` when none was, `check` and `put` `{name, warnings}`, `warnings` being the lines of the text a server attaches to an accepted script, one entry per line, `[]` when it sends none, and `name` `null` for a check. `put` and `check` SHALL accept script bytes from a file, inline arguments, or stdin.

The protocol SHALL live in io-managesieve, so this repository holds a `SieveClient` owning its `App` and io-managesieve's `ManagesieveSession`, one file per subcommand calling io-managesieve's `ManagesieveRun` on it, and its own serializable output types, as the other protocol modules hold their `App` and their binding's session.

### Requirement: A credential command is spawned once per run
A command backing a secret SHALL be spawned once per command run, when a session first needs its value, however many blocks of the account name it, and its value SHALL be handed to every field naming it. A run that reaches IMAP, SMTP and ManageSieve therefore unlocks a `pass` or `gpg` entry once rather than three times. A value an IMAP, SMTP or JMAP server refused SHALL be forgotten, so the next session needing it spawns the command again. A send through io-pim SHALL resolve its credentials through the same resolver, and a command failing there SHALL fail with the resolver's error.

Two commands SHALL count as one only where the configuration wrote them identically: the shell-string form and the argv-array form are distinct even when they run the same program.

The resolved value SHALL live no longer than the run that resolved it, and SHALL never be written to a config file, a log line or a cache.

#### Scenario: A send saving its copy
- GIVEN an account whose IMAP and SMTP blocks name one password command
- WHEN `message send` sends over SMTP and saves the copy over IMAP
- THEN the command runs once, the SMTP transport connecting on the send with the value the IMAP session resolved

#### Scenario: A refused password
- GIVEN an account whose IMAP and SMTP blocks name one password command, the IMAP server refusing the login
- WHEN `account check` runs
- THEN the command runs twice, the SMTP probe spawning it again after the IMAP refusal

### Requirement: Himalaya declares one io-free catalogue
Himalaya SHALL run every coroutine of the io-free libraries (io-imap, io-smtp, io-managesieve, io-jmap, io-gmail, io-msgraph, io-maildir, io-mbox, io-pim) on one catalogue of its own, declared with io-free's `app!` in src/app.rs, once per build: io-env-std, io-process-std and io-time-std, io-random-std when IMAP, SMTP or ManageSieve is built (the libraries asking it), io-mbox's lock host as the filesystem module when mbox is built (io-fs-std otherwise), a search module answering io-pim's `PimSearchMatch` with io-pimdir's evaluator when Maildir or mbox is built, and, when a network backend is built, io-net-std as the net module and a secret module answering io-pim's `PimSecretGet` and `PimSecretForget`. A send on the `App` of an IMAP session SHALL add the SMTP profile to it then (`NetHostStd::profile_add`), the profile an earlier send added being kept.

The unified commands SHALL run the bindings through io-pim's `PimRun` on the `App` of the account opened; a raw protocol command SHALL hold an `App` and its binding's session (the ManageSieve commands their `SieveClient`) and call the libraries' extension traits on it. An orchestration of src/ whose command order matters (`sieve deactivate`) SHALL be an io-free coroutine composing the libraries' coroutines, run with `Run::run` on that `App`. src/ SHALL write no host of its own, and its production code SHALL pump no coroutine by hand.

The `App` SHALL own the `NetView` of the backends it connects, shared with its net module, leaking none, and SHALL lend the terminal to a secret command so that it can prompt. A binding SHALL ask a secret of the `App`'s secret module when its session opens, which resolves it through pimalaya-config's `SecretResolver` and forgets a value a server refused; the proxy passwords, which the `NetView` needs, and the ManageSieve secrets SHALL be resolved into that resolver before the session opens. The configuration SHALL load through pimalaya-config's loader on a catalogue of its own. What reaches no network (the configuration loader, the secret commands, the Maildir and mbox stores) SHALL run on `App::local`, a catalogue with no network settings.

## REMOVED Requirements

### Requirement: mbox reads go through a cache
