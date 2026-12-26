//! # Himalaya
//!
//! A CLI to manage emails, and the crate architecture (header-001): the
//! behavioural contract lives in cairn/spec/, the manual provider test
//! reports in cairn/spec/testing/, the history in cairn/log/, the unified
//! conventions in the [Pimalaya ARCHITECTURE][pimalaya].
//!
//! [pimalaya]: https://github.com/pimalaya/.github/blob/master/ARCHITECTURE.md
//!
//! ## Place in the stack
//!
//! The top of the Pimalaya stack: no protocol logic of its own, a thin
//! shell over the io-* libraries, every one but io-pimdir run on one
//! catalogue ([`app`]); the pimdir store glue is the one backend it holds.
//!
//! The library exists for himalaya-tui alone, pinned by git revision: no
//! semver promise beyond the CLI and `--json`.
//!
//! ## Backends and plumbing
//!
//! The network backends are io-imap, io-jmap, io-gmail, io-msgraph,
//! io-smtp and io-managesieve, the local ones io-maildir, io-mbox and
//! io-pimdir.
//!
//! The CLI plumbing and TOML loading come from pimalaya-cli and
//! pimalaya-config, the modules of the catalogue from the std host crates
//! (io-net-std, io-fs-std, ...). Every backend sits behind its own cargo
//! feature, so a build ships only the protocols it needs.
//!
//! The network host comes with the network backends alone (the `network`
//! cfg of build.rs): a build of local backends opens no socket.
//!
//! ## Catalogue
//!
//! [`app`] declares Himalaya's `App` with io-free's `app!`, which owns the
//! network settings of the backends it connects (`config::net`).
//!
//! The unified commands run io-pim's capabilities on it (`PimRun`), the
//! protocol-specific ones the libraries' extension traits.
//!
//! ## Command families
//!
//! The command tree ([`cli`], `Command`) splits in three. The unified API
//! ([`unified`]) is the cross-protocol surface, the union of what the
//! backends serve, each verb meaning one thing wherever it runs.
//!
//! The crate root holds the code every family shares: the errors
//! ([`error`]), the raw protocol input and output (`raw`) and the small
//! helpers ([`utils`]).
//!
//! The protocol-specific APIs (imap, jmap, gmail, msgraph, maildir, mbox,
//! pimdir, smtp, sieve) each expose one backend's full surface, including
//! what the unified API cannot model.
//!
//! The meta commands cover accounts, sessions (repl, mcp), completions,
//! man pages and JSON Schemas, each namespace registering the schemas of
//! its own commands (its `schema` module), [`schema`] assembling them.
//!
//! ## Unified commands
//!
//! [`unified`] holds the unified commands' clap definitions, their runs
//! and their outputs. Each command checks its own input, runs its
//! capability on the account's backends ([`unified::run`]) and converts
//! the answer next to itself.
//!
//! The backends are io-pim-backends' `Backend` enum in io-pim's
//! `PimBackends`: the bindings the build compiles, the pimdir store among
//!
//! [`config::pim`] translates an account's blocks into them, in v3's
//! order: the storage backend, SMTP, then the other storage backends, a
//! capability running on the first serving it.
//!
//! Himalaya's routing ([`unified::capability`]) runs a verb on the first
//! of them serving it, checks its arguments against that backend, and
//! refuses a verb no backend serves before connecting.
//!
//! The declarations also write each unified command's `--help` footer
//! and filter the MCP tool list, so all three agree.
//!
//! `vacation` runs on the first storage backend keeping the auto-reply.
//!
//! ## Protocol-specific commands
//!
//! Each protocol module ignores `--backend`. Subcommands are clap structs
//! the module's command enum dispatches to.
//!
//! They run on the session their binding opens, on a client apart from the
//! unified one ([`session`]); maildir, mbox and pimdir on the store the
//! binding reads.
//!
//! An envelope or a mailbox they print goes through the binding's io-pim
//! conversion, then the `From` impls of [`unified::email`] the unified
//! commands share, so no protocol conversion is written twice.
//!
//! The imap command mirrors IMAP's flat command list, gmail and msgraph
//! track their REST resource domains one-to-one, and the filesystem
//! backends expose only what maps to their on-disk layout, leaving MIME
//! rendering to the unified commands.
//!
//! ## Sessions
//!
//! Every command runs over a [`session`] `Session`, which opens the
//! account for the unified commands and builds each protocol client on
//! first use, keeps them, and drops one once a command failed on it.
//!
//! io-pim drops a backend's session after a failure and closes SMTP's
//! after each call; the sessions kept are closed at exit.
//!
//! The [`repl`] and the [`mcp`] server keep one session across their
//! calls, so each connects once.
//!
//! Both run on pimalaya-cli's shared core, which claims stdin, so a command
//! reading its input there is refused under `stdin-taken`.
//!
//! ## Configuration and output
//!
//! pimalaya-config loads every existing canonical path (the rc file last),
//! or the `-c` paths, later ones deep-merged on top, and picks the `-a`
//! account or the default one. The schema ([`config`]) is multi-account:
//! a top-level block plus account blocks with per-backend sub-blocks.
//!
//! Himalaya never writes a configuration on its own. A person running it
//! without one meets the welcome ([`cli::welcome`]), which creates it from
//! the shipped sample or downloads it; a script or a JSON caller gets the
//! error instead.
//!
//! Data and errors go to stdout through the printer (`--json` switching to
//! JSON), logs, prompts and the MCP server's failures to stderr. Text is
//! plain, with no border, colour or terminal sizing: lists in pimalaya-cli's
//! listing frame, records as aligned `Label: value` lines.
//!
//! Each command's doc comment is its `--help`, so `himalaya <command>
//! --help` is the canonical usage reference.

#![forbid(unsafe_code)]

pub mod account;
pub mod app;
pub mod cli;
#[cfg(bindings)]
pub mod client;
pub mod config;
pub mod error;
#[cfg(feature = "gmail")]
pub mod gmail;
#[cfg(feature = "imap")]
pub mod imap;
#[cfg(feature = "jmap")]
pub mod jmap;
#[cfg(feature = "maildir")]
pub mod maildir;
#[cfg(feature = "mbox")]
pub mod mbox;
pub mod mcp;
#[cfg(feature = "msgraph")]
pub mod msgraph;
#[cfg(feature = "pimdir")]
pub mod pimdir;
#[cfg(network)]
pub mod raw;
pub mod repl;
pub mod schema;
pub mod session;
#[cfg(feature = "sieve")]
pub mod sieve;
#[cfg(feature = "smtp")]
pub mod smtp;
pub mod unified;
pub mod utils;
