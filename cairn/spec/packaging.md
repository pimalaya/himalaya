---
cairn: spec
capability: packaging
status: current
---

# Packaging

Himalaya is an application, the top layer of the Pimalaya stack. It writes no protocol or storage logic of its own: it is a thin shell driving the io-* libraries below it, running the coroutines of the I/O-free ones on one catalogue of its own, and orchestrating and rendering the results. The CLI plumbing (clap args, printer, logger) and the TOML config loading come from pimalaya-cli and pimalaya-config, the network, filesystem, environment, process, clock and random modules of the catalogue from the std host crate of each domain (io-net-std, io-fs-std, io-env-std, io-process-std, io-time-std, io-random-std).

### Requirement: A binary, and a library for himalaya-tui
Himalaya SHALL build as a binary, and as a library whose only consumer is himalaya-tui: src/lib.rs declaring the modules, src/main.rs holding `main` alone over it. The library SHALL carry no semver promise of its own, the contract being the CLI's grammar and its versioned `--json` output, and a consumer SHALL pin it by git revision. A user needing the protocol or storage logic still reaches for the io-* library that owns it (io-imap, io-jmap, io-gmail, io-msgraph, io-smtp, io-managesieve, io-maildir, io-mbox, io-pimdir).

### Requirement: Feature-gated backends
Every backend SHALL sit behind its own cargo feature (`imap`, `smtp`, `jmap`, `gmail`, `msgraph`, `maildir`, `mbox`, `pimdir`), so a build ships only the protocols it needs. A protocol command and its backend adapter compile only when its feature is on. The `imap`, `smtp` and `sieve` features SHALL enable the `scram` feature of io-imap, io-smtp and io-managesieve, so `scram-sha-256` runs wherever the configuration takes it.

### Requirement: The network host is built only with a network backend
The network host (io-net and io-net-std, and io-http and io-socks under it) and what only the network backends use (io-random-std, io-sasl, secrecy, url and its `idna_adapter` pin, pimalaya-config's `net-std` feature) SHALL be optional dependencies, turned on by the network backend features (`imap`, `smtp`, `jmap`, `gmail`, `msgraph`, `sieve`) alone, and `vendored` SHALL reach io-net-std only when one of them built it (`io-net-std?/vendored`). The code using them SHALL be gated on the `network` cfg build.rs sets when any network backend feature is on (src/config/net.rs, the net module of the catalogue), or on the features of the backends using it. A build with no network backend (`--no-default-features --features maildir`, `mbox`, `pimdir`, or the three, with or without a TLS provider feature) SHALL compile none of io-net, io-net-std, io-http, io-socks, rustls and native-tls, and open no socket; such a build SHALL still read the `tls` and `proxy` tables of the account and of every backend block, pimalaya-config's `net` feature, which models them with no network crate, being on in every build. The `features` job of .github/workflows/tests.yml SHALL fail when a build of the local backends with a TLS provider (`rustls-ring,maildir`, `rustls-ring,mbox`, `rustls-ring,pimdir`, `rustls-ring,maildir,mbox,pimdir`) has io-net-std, io-http, io-socks, rustls or native-tls among its normal dependencies.

#### Scenario: A Maildir-only build
- GIVEN `cargo tree -e normal --no-default-features --features rustls-ring,maildir`
- WHEN its crates are listed
- THEN none of io-net, io-net-std, io-http, io-socks, rustls and native-tls is among them

### Requirement: Himalaya declares one io-free catalogue
Himalaya SHALL run every coroutine of the io-free libraries (io-imap, io-smtp, io-managesieve, io-jmap, io-gmail, io-msgraph, io-maildir, io-mbox, io-pim, io-pim-backends) on one catalogue of its own, declared with io-free's `app!` in src/app.rs, once per build: io-env-std, io-process-std and io-time-std, io-random-std when IMAP, SMTP or ManageSieve is built (the libraries asking it), io-mbox's lock host as the filesystem module when mbox is built (io-fs-std otherwise), and, when a network backend is built, io-net-std as the net module. Its read buffers SHALL start at 16 KiB and grow up to what the most demanding backend of the build reads at once. Each network backend of the unified client SHALL be a network profile of the `App`, added the first time a command reaches the backend (`NetHostStd::profile_add`) and kept after.

The unified commands SHALL run the account's `PimBackends` through io-pim's `PimRun` on the `App` of the account opened; a raw command SHALL run on the `App` of the raw client and the session of its backend's `PimEndpoint`, and call the libraries' extension traits on it. An orchestration of src/ whose command order matters (`sieve deactivate`) SHALL be an io-free coroutine composing the libraries' coroutines, run with `Run::run` on that `App`. src/ SHALL write no host of its own, and its production code SHALL pump no coroutine by hand.

The `App` SHALL own the `NetView` of the backends it connects, shared with its net module, leaking none, and SHALL lend the terminal to a secret command so that it can prompt. A binding's secret SHALL be resolved by its io-pim endpoint when its session opens, a pimalaya-config `Secret` running its command on the `App`, and forgotten when a server refused it (config: "A credential command is spawned once per backend"); a proxy password, which the `NetView` needs, SHALL be resolved the same way, through io-pim's `pim_secret_resolve` on the `App` and the session's memo, when a command first reaches its backend, before the session opens, its profile then added to the `App`. The configuration SHALL load through pimalaya-config's loader on a catalogue of its own. What reaches no network (the configuration loader, the secret commands, the Maildir and mbox stores) SHALL run on `App::local`, a catalogue with no network settings.

### Requirement: TLS provider features
The TLS providers SHALL be cargo features forwarded to io-net-std alone, the io-* libraries declaring none: `rustls-ring` (default), `rustls-aws`, `native-tls`. They SHALL forward weakly (`io-net-std?/<provider>`): a provider selects the TLS of a build with a network backend and builds nothing in one without.

### Requirement: Minimum Rust version
Himalaya SHALL build with Rust 1.92 or later, the version Cargo.toml's `rust-version` and the README's build instructions name: the first one compiling the client macros of io-imap and io-smtp its default backends use.

### Requirement: Release profile
The binary manifest SHALL carry the shared release profile (`lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"`) and omit the library-only manifest fields (the docs.rs metadata block, the documentation field, the no-std category).

### Requirement: Licence
Himalaya SHALL be dual-licensed MIT OR Apache-2.0, with no per-file headers.

### Requirement: The sample ships beside the binary
The Nix package SHALL install config.sample.toml as share/doc/himalaya/config.sample.toml, the release archives SHALL carry it with the share/ of the build they come from, and install.sh SHALL copy it to the same path under its prefix when the downloaded archive holds it, so the first-run welcome copies it rather than downloading it.

### Requirement: The Nix package lives in the repository
default.nix SHALL build Himalaya from package.nix, the derivation the repository keeps as a replacement for the nixpkgs one, as cardamum and ortie do: it SHALL link the system SQLite only with the defaults off, `pimdir` asked for by name and `vendored` left out, and install the shell completions, the manual pages, the JSON Schemas and the sample.

### Requirement: Hosts are ASCII
Himalaya SHALL build url's IDNA without a Unicode back end, `idna_adapter` being pinned to 1.0.0 in Cargo.toml. A host SHALL be written in ASCII, an internationalised one in its Punycode form (`xn--…`), and an `http` or `https` URL with a non-ASCII host (a JMAP server, an HTTP proxy) SHALL be refused when parsed. IMAP, SMTP and ManageSieve servers are URLs of schemes url keeps opaque, which never reach IDNA: their host is written in ASCII as well.

#### Scenario: An internationalised JMAP server
- GIVEN `jmap.server = "https://bücher.example/jmap"`
- WHEN the account connects
- THEN the server is refused before any connection, and the same account connects with `jmap.server = "https://xn--bcher-kva.example/jmap"`

### Requirement: Dependencies name their features
Every dependency, build and dev ones included, SHALL be declared with `default-features = false` and the features Himalaya uses, so a default turned on upstream never reaches the binary. A feature only one backend needs SHALL be turned on by that backend's cargo feature: pimalaya-cli's `prompt`, which `pimdir queue cancel` alone asks through, by `pimdir`. A dependency nothing uses SHALL be removed, and a crate the tests alone use SHALL be a dev-dependency.

### Requirement: Dependency checks pass clean
`cargo deny check` SHALL pass over the targets deny.toml lists, which are the release targets and the ones people build from source, allowing only the licences the tree carries. A duplicate the tree cannot avoid stays a visible warning rather than a skip: today getrandom 0.2 (ring 0.17), syn 2 (bounded-static-derive under io-imap and io-smtp, windows-core under chrono on Windows), and hashbrown 0.15 with foldhash 0.1 (chumsky 0.13).

### Requirement: Live provider suites
The binary SHALL carry one ignored integration suite per provider under tests/ (google.rs, microsoft.rs, fastmail.rs), run with `--ignored`, each carrying the helpers it uses (no module shared between test binaries). Each SHALL hold an `anonymous` module that runs every backend the provider's sample offers on a made-up token and touches no account, its accounts taken from the provider sections of config.sample.toml where one fits so a provider drifting from the sample fails it, the accounts it writes checked to load offline by a test that is not ignored, and asserting the exit code of the output contract (3 with the `account check` report, 1 with the failure object) and a message naming the refusal in Himalaya's words. It MAY hold a `credentialed` module that mints its own token from `HIMALAYA_`-prefixed variables and only reads (`account check`, `mailbox list`, `envelope list`, and the read commands of the provider's protocol group printing the provider's answer as sent), failing naming the variables it misses, which CI runs in the upstream repository only and once its secrets exist. A token SHALL reach the binary through a token command reading its environment, never argv nor the configuration, and no assertion SHALL print a token or secret. CI SHALL run each suite in its own job at `RUST_LOG=debug` at most, weekly (Mondays at 01:00 UTC, a slot of its own among the family's suites) and by hand (`workflow_dispatch`, `gh workflow run tests.yml`), never on a push, the offline jobs alone running on every push; a release SHALL run them by hand on the commit it tags.

### Requirement: Tests on two levels
The tests SHALL follow GUIDELINES tests-002. Unit tests SHALL live in src/, in the test modules of each file, and touch no network: they test the file's pure functions, and drive an orchestration coroutine of src/ by hand, each yield answered in process. Integration tests SHALL live in tests/ and run the built binary against real implementations: local files (Maildir, mbox, a pimdir store, a configuration, stdin), the operating system, and the test accounts of the live provider suites. Production code SHALL hold no test code: no scripted net module, no test-only constructor, no `#[cfg(test)]` item outside a test module. A helper several test modules need SHALL be copied into each of them, never shared through a test-only module. The loopback peers still serving the tests the owner questions of cairn/changes/two-level-tests hold (the IMAP move, copy, delete and send orchestrations, the IMAP refusals per command, the missing-mailbox codes, the secret-command timing) are the one exception until those are ruled.

### Requirement: The installer ends on its outcome
install.sh SHALL fail on an HTTP error of its download (`curl -fsSLo`) rather than hand an error page to `tar`, and SHALL end a successful install printing the installed binary's `--version` and exiting 0, so `curl ... | sh && himalaya ...` goes on.
