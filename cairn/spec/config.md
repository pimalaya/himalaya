---
cairn: spec
capability: config
status: current
---

# Config

Himalaya is configured through TOML: a top-level block plus named account blocks, one table per account under `[accounts.<name>]`, each carrying optional per-backend sub-blocks. The config schema is a set of pure DTOs (`*Config` types) mirroring the nested TOML shape; the selected account is flattened into a runtime `Account` view that commands consume. Config files stay user-owned: Himalaya never writes them.

### Requirement: Multi-account schema
The config SHALL be multi-account: a top-level block holding shared defaults, plus `[accounts.<name>]` blocks. Each account carries at most one storage backend sub-block (`imap`, `jmap`, `gmail`, `msgraph`, `maildir`, `mbox`, `pimdir`) and optional service sub-blocks for `smtp` and `sieve`.

The `sieve` block SHALL accept `sieve://`, `sieves://`, and `unix://` servers, and SHALL expose the shared TLS and SASL vocabulary, every mechanism the other backends accept reaching ManageSieve too.

A bare authority SHALL resolve to `sieve://`, where the `imap` and `smtp` blocks resolve theirs to the implicit-TLS scheme: RFC 5804 registers one port, 4190, and defines STARTTLS as the way to TLS on it, so an implicit-TLS default would reach nothing on a stock server. `sieves://` SHALL stay accepted for the deployments listening for a TLS handshake straight away. `sieve.starttls` left unset SHALL follow the scheme, on for `sieve://` and off for the other two, and setting it on a `sieves://` server SHALL be an error.

A mechanism disclosing a reusable credential SHALL be refused over a cleartext connection unless `sieve.allow-cleartext-auth` is set, which is the configuration RFC 5804 section 5 asks for.

### Requirement: Config loading and merge
Without `-c/--config`, the config SHALL load every existing canonical path as a layer, in this order: `$XDG_CONFIG_HOME/himalaya/config.toml`, `$HOME/.config/himalaya/config.toml`, `$HOME/.himalayarc`. Each layer SHALL be deep-merged on top of the ones before, so `$HOME/.himalayarc` overrides. Paths naming the same file SHALL be read once.

`-c/--config` SHALL replace the canonical paths entirely. It MAY be repeated: the first path is the base and the next ones are deep-merged on top, in order. Each occurrence SHALL be one path, never split on a delimiter, and no environment variable SHALL be read for it.

#### Scenario: A Windows path is read whole
- GIVEN `-c C:\Users\me\config.toml`
- WHEN the configuration is loaded
- THEN it is read from that one path, not from `C` and `\Users\me\config.toml`

### Requirement: Missing account is an error
When the config exists but lacks the requested account, the command SHALL fail naming it and listing the accounts the configuration holds, sorted. When no account is named and none is marked default, it SHALL fail naming both ways of picking one. `-a default` SHALL name an account called `default`, a name like any other, the refusal of a missing one adding that leaving `-a` out takes the account marked default. These refusals SHALL be coded `account-missing`, `account-default-missing` and `account-default-several` (several marked default, see below). When no configuration is found at all, a command needing one SHALL fail naming the path it looked at (the first `-c` path, else the default location) and pointing at the documented sample, unless a person meets the welcome instead. Himalaya SHALL NOT prompt to create a configuration.

### Requirement: A missing configuration meets a person with the welcome
When no configuration exists at the first `-c` path or the default location, and stderr is a terminal with `--json` off, a bare `himalaya`, every command resolving an account (`repl` and `mcp` included) and `account list` SHALL print the welcome on stderr and exit 1, printing nothing on stdout. The welcome SHALL frame Himalaya in one sentence, name the missing path, give the commands creating it from config.sample.toml, invite the reader to edit it and uncomment the options they need, and give the `envelope list` command carrying the `-c` paths. When share/doc/himalaya/config.sample.toml exists under the prefix holding the binary's directory or under that directory itself, symlinks resolved, the commands SHALL copy it there with a writable mode, after creating the missing directory; otherwise they SHALL download the raw config.sample.toml with `curl --create-dirs`. Every path SHALL be quoted for the platform's shells, so each command runs as printed. Otherwise the missing-configuration error SHALL stand, as the failure object under `--json`.

#### Scenario: A first run
- GIVEN no file at $XDG_CONFIG_HOME/himalaya/config.toml, $HOME/.config/himalaya/config.toml or $HOME/.himalayarc
- WHEN `himalaya envelope list` runs in a terminal
- THEN the welcome names $XDG_CONFIG_HOME/himalaya/config.toml, the `curl` command downloading config.sample.toml there and `himalaya envelope list`, and the exit status is 1

#### Scenario: A script
- GIVEN no configuration
- WHEN `himalaya --json envelope list` runs
- THEN stdout carries the failure object naming the path looked at and the sample, stderr carries no welcome, and the exit status is 1

### Requirement: A bare invocation shows the help
A bare `himalaya` SHALL print the help when a configuration exists, a broken one included, its error left to the first command reading it. Without one it SHALL fail as a command resolving an account does, the welcome or the error. Nothing prompts.

### Requirement: One default account
Resolving the default account SHALL fail, naming them, when several accounts are marked `default = true` once the configuration is loaded, layers and `-c` files merged. An account named with `-a` SHALL still resolve.

### Requirement: Account identity
An account MAY declare the address it sends as, `email`, and the name that address carries, `display-name`. `display-name` MAY also be declared at the top level, where it applies to every account that does not override it. Neither is required, and neither is validated as an addr-spec: an account that never composes has no use for them.

Both keys SHALL also be accepted under the spellings himalaya-tui writes, `from` and `from-name`, and himalaya-tui SHALL accept `email` and `display-name` in turn, the two binaries sharing one configuration file.

### Requirement: Account signature
An account MAY declare a `signature` and the `signature-delim` introducing it, and both MAY also be declared at the top level, where they apply to every account that does not override them.

`signature` SHALL be the signature alone. `signature-delim` SHALL default to the RFC 3676 §4.3 `"-- \n"` and SHALL be written verbatim, its own trailing newline included, so a delimiter meant to stand on its own line says so rather than relying on a rule. Both binaries SHALL assemble the block from the same two keys, so one configured value reads the same whichever composes.

### Requirement: Mailbox aliases
An account MAY map friendly mailbox names to backend-native ids under `[accounts.<name>.mailbox.alias]`. Alias names are case-insensitive on lookup and on storage. `-m/--mailbox` resolves an alias first, then a mailbox role, then passes the value verbatim; a role matching several mailboxes is an error. A unified command that omits `-m/--mailbox` resolves the `inbox` alias, else the `inbox` role. Account-level entries override same-named global entries, and ids are stored verbatim.

### Requirement: Config never written
Himalaya SHALL NOT write a configuration file: the user writes it, from the documented sample.

### Requirement: The Maildir block
A `maildir` block SHALL name `root`, and MAY name `keywords.dovecot`, `keywords.header` (`x-keywords` or `x-label`) and `layout`: `fs` by default, a directory per Maildir nested as the hierarchy is, or `maildir++`, the root being the inbox and the others dot-named beside it (Dovecot, Courier). Any other `layout` SHALL fail the load.

### Requirement: The mbox block
An `mbox` block SHALL name `root`, the directory of mbox files, and MAY name `inbox` (the spool), `format` (`mboxo`, `mboxrd` by default, `mboxcl`, `mboxcl2`, which also decides whether `Content-Length` is trusted on read), `thunderbird` (the `.sbd` layout, off by default) and `lock.dotlock`, `lock.fcntl` (both on by default) and `lock.timeout`.

### Requirement: A client certificate per backend
Every network backend's `tls` block MAY name a `client` table holding `cert` and `key`, the PEM certificate (optionally followed by its intermediates) and its private key, presented when the server asks for a client certificate. Both keys SHALL be required once the table is present.

### Requirement: Path keys expand as the configuration is read
Every path-valued key SHALL expand `~` and environment variables while the configuration is deserialized, not where it is read. This covers `maildir.root`, `mbox.root`, `mbox.inbox`, `pimdir.root`, the global and per-account `downloads-dir`, and the `tls.cert`, `tls.client.cert` and `tls.client.key` of the account and of every backend.

An expansion that fails, an undefined variable being the case, SHALL leave the raw value untouched rather than fail the load.

A reader SHALL therefore receive an already-expanded path and SHALL NOT expand again: expansion at a call site holds only where somebody remembered it, which is how `maildir.root = "~/Mail"` came to open a literal `./~/Mail`.

### Requirement: A credential command is spawned once per account
A backend's secret SHALL be a pimalaya-config `Secret`, held by the backend's io-pim endpoint, and a command backing it SHALL be spawned once per session of an account, when the first session needing it opens, the value kept in the account's memo (io-pim's `PimMemo`, owned by Himalaya's `Session` alone and lent to the unified client and the raw clients) for every later session, unified or raw. Two backends naming one command SHALL share its value: a send over SMTP saving its copy over IMAP runs it once. A value an IMAP, SMTP or JMAP server refused SHALL be forgotten, so the next session spawns the command again, and a command that fails SHALL fail the command reaching the backend with its error. Any failed command SHALL forget every value of the memo, so the next command spawns them again.

A proxy password command SHALL go through the same memo, spawned when a command first reaches a backend naming it, its value shared with every backend and every account secret naming the same command, and forgotten with the others when a command fails. In the memo, two commands SHALL count as one only where the configuration wrote them identically: the shell-string form and the argv-array form are distinct even when they run the same program.

The resolved value SHALL live no longer than the client that resolved it, and SHALL never be written to a config file, a log line or a cache.

#### Scenario: A send saving its copy
- GIVEN an account whose IMAP and SMTP blocks name one password command
- WHEN `message send` sends over SMTP and saves the copy over IMAP
- THEN the command runs once, when the first of the two sessions opens

#### Scenario: A failed command in a REPL
- GIVEN a REPL over an account whose password is a command
- WHEN a command fails, then another command runs
- THEN the password command runs again for the second command

#### Scenario: A refused password
- GIVEN an account whose IMAP and SMTP blocks name one password command, the IMAP server refusing the login
- WHEN `account check` runs
- THEN the command runs twice, once for each backend checked

### Requirement: A proxy is set per account and per backend
An account's `proxy` SHALL apply to every network backend of that account (IMAP, SMTP, ManageSieve, JMAP, Gmail, Microsoft Graph) whose own block names no `proxy`, and a backend's own `proxy` SHALL win over it. With neither, the connection SHALL read the `all_proxy` and `https_proxy` environment variables (`all_proxy` first, lowercase before uppercase, an empty value unset), honouring `no_proxy`; only the first variable set SHALL be read, and one that is not a proxy URL SHALL fail the connection, naming the variable and never its credentials, rather than connect around it.

`proxy.url` SHALL take `socks5://`, `socks5h://` or `http://`, its user info percent-decoded; an `https://` proxy SHALL be refused, Himalaya speaking no TLS to a proxy. `proxy.username` and `proxy.password` SHALL override the URL's user info, the password being a secret like any credential; a password without a username SHALL be rejected. Credentials that could never authenticate SHALL be refused when the backend is built, the URL's and the overriding ones alike, the error never showing them: SOCKS5 ones outside 1 to 255 octets (RFC 1929), a username without a password included, and an HTTP username holding a colon (RFC 7617).

### Requirement: One TLS policy per account
An account's `tls` table SHALL apply to every network backend of that account (IMAP, SMTP, ManageSieve, JMAP, Gmail, Microsoft Graph), field by field: each of `provider`, `rustls.crypto`, `cert` and `client` a backend's own `tls` leaves unset SHALL take the account's, and one it sets SHALL win. A certificate an account trusts is so trusted on every transport, a JMAP download host and an SMTP submission after IMAP alike. The account table SHALL take the keys a backend's does, unknown ones refused. A `cert`, `client.cert` or `client.key` file, the account's or a backend's, that cannot be opened SHALL fail the command before it connects, the message naming the file and its path.

#### Scenario: One certificate for every transport
- GIVEN an account setting `tls.cert = "/etc/ca.pem"`, an `imap` block and an `smtp` block setting `smtp.tls.provider = "native-tls"`
- WHEN a command connects over IMAP, then over SMTP
- THEN both trust `/etc/ca.pem`, SMTP through native-tls

### Requirement: Unknown keys are refused
Every table of the configuration SHALL refuse a key it does not know, the top level and the account blocks included, the error naming the key and the line. The one exception SHALL be the `tui` table, at the top level and in an account, which holds himalaya-tui's own keys: Himalaya SHALL load it whatever it holds and read none of it. A key or a table an earlier version read SHALL be refused as any unknown key is, through serde's `deny_unknown_fields` alone, never by name: the v2 `table`, `attachment`, top-level `account` and `envelope.list.table`, v1's `folder` and `backend`, and the `m2dir` block among them; MIGRATION.md says what replaced each.

#### Scenario: A typo at the top level
- GIVEN a configuration setting `downloads-dri` at the top level
- WHEN any command reads it
- THEN it is refused naming `downloads-dri` and its line

#### Scenario: A v1 folder alias
- GIVEN an account setting `folder.alias.inbox = "INBOX"`
- WHEN any command reads it
- THEN it is refused naming the unknown field `folder` and its line

#### Scenario: An m2dir block
- GIVEN an account setting `maildir.root` and `m2dir.root = "~/Mail"`
- WHEN any command reads it
- THEN it is refused naming the unknown field `m2dir`, rather than loading as if the block were absent

#### Scenario: himalaya-tui keys
- GIVEN a configuration holding `[tui]` with `keybinds`, `contact-command`, `contact-complete-key` and `theme`, and `[accounts.work.tui]` with `contact-command`
- WHEN any command reads it
- THEN it loads, and the same keys outside a `tui` table are refused

### Requirement: A missing backend is named
When no configured backend matches `--backend`, the error SHALL name the account and, when `--backend` is left out (or given the hidden `auto`), the backends the command supports in this build; under a named backend, the missing block, or that the backend is unsupported.

### Requirement: No m2dir store is read
Himalaya SHALL NOT read m2dir stores: an `m2dir` block is an unknown key (*Unknown keys are refused*), and `m2dir` SHALL NOT be a `--backend` value, clap refusing it as any unknown value.

### Requirement: Sent copies are configured per account
`message.send.save-copy`, global or per account, SHALL be the mailbox a sending command (`message send`, and `message compose`, `message reply` and `message forward` with `--send`) appends a copy to when `--save` is not passed. It takes a mailbox name, alias or role, resolved as `--save` is; `true` SHALL stand for `sent` and `false` for no copy. `--no-save` SHALL skip it for one call and conflict with `--save`. The `message` table SHALL refuse an unknown key as every table does, the rest of a v1 `[message]` table (`read`, `write`, `send.backend`) included.

### Requirement: Posting styles are configured per account
`message.reply.posting-style` and `message.forward.posting-style`, global or per account, SHALL take `top`, `bottom` or `none` and SHALL be the posting style `message reply` and `message forward` use when `--posting-style` is not passed. With neither, the style SHALL be `top`.

### Requirement: No colour is configured
The configuration SHALL hold no colour, no table shape and no glyph. The v2 blocks holding them SHALL be refused as unknown keys, as "Unknown keys are refused" says: `table` (`table.preset`, `table.arrangement`) and `attachment` at the top level and the account level, `account` at the top level, and `envelope.list.table`, whatever they hold; `mailbox.list` is an unknown key of `mailbox`. `envelope.list` SHALL keep refusing an unknown key of its own.

#### Scenario: A v2 glyph key
- GIVEN an account setting `envelope.list.table.unseen-char = "N"`
- WHEN any command reads the configuration
- THEN it is refused naming the unknown field `table` and its line

#### Scenario: A typo under envelope.list
- GIVEN an account setting `envelope.list.datetime-fnt`
- WHEN any command reads the configuration
- THEN it is refused naming `datetime-fnt`

### Requirement: One sample configuration, with a section per backend
The repository SHALL ship config.sample.toml holding one `[accounts.example]` table with dotted keys and no other table header, every line of code ending in one tab-aligned comment, every password or token command a failing `exit 127` placeholder, and no OAuth broker nor sync engine named. Every line SHALL be commented but `default = true`: a key with a default showing it, a key without one an example, the blocks of every backend (IMAP, SMTP, ManageSieve, JMAP, Gmail, Microsoft Graph, Maildir, mbox, pimdir) included, each headed by its name. The other values of a key that is neither a boolean nor free text SHALL end its comment in brackets (`[bottom, none]`). A structural variant SHALL be one more commented line setting the same field (`password.raw` after `password.command`), and a paragraph setting keys under the same two-segment table as the paragraph above SHALL replace it (XOAUTH2 for PLAIN). No line SHALL be commented twice, and the TLS, proxy and ALPN keys SHALL be written once. The test suite SHALL parse config.sample.toml through the loader `-c` uses as written, then once per rank with every line uncommented, each field set to its value of that rank (the lines setting it in their order, each followed by its bracketed values, the last when it has fewer), a replacing paragraph left out at rank 1 and in place of the one above from rank 2, resolving `example` as the default account each time, so a configuration change breaking one fails the build.

#### Scenario: A field is renamed
- GIVEN config.sample.toml, whose commented `#imap.starttls = false` line names a field
- WHEN the field is renamed in the configuration types and the sample is not updated
- THEN the test suite fails parsing the first variant
