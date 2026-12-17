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
//! [`net`] settings of the backends it connects; their secrets are
//! resolved before ([`secret`]).
//!
//! The unified commands run the io-pim bindings on it, the
//! protocol-specific ones the libraries' extension traits.
//!
//! ## Command families
//!
//! The command tree ([`cli`], `Command`) splits in three. The unified API
//! ([`unified`]) is the cross-protocol surface, the union of what the
//! backends serve, each verb meaning one thing wherever it runs. The crate
//! root holds the code every family shares.
//!
//! The protocol-specific APIs (imap, jmap, gmail, msgraph, maildir, mbox,
//! pimdir, smtp, sieve) each expose one backend's full surface, including
//! what the unified API cannot model. The meta commands cover accounts,
//! sessions (repl, mcp), completions, man pages and JSON Schemas.
//!
//! ## Unified commands
//!
//! [`unified`] holds the unified commands' clap definitions, their outputs
//! and their rendering; [`pim`] runs them over io-pim's contract.
//!
//! The backends are declared once, one line each under its cargo feature
//! (`pim::backend::Backends`, io-pim's `pim_backends!`): each library's
//! own binding behind its `pim` feature, and pimdir's in Himalaya
//! ([`pimdir::pim`]).
//!
//! Each binding declares what it serves, with the level and note of each
//! capability; the enum hands every capability to the binding it holds,
//! and gathers the declarations of the backends the build compiles.
//!
//! Himalaya's resolver ([`unified::capability`]) picks the first
//! configured storage backend `--backend` allows, local before network,
//! plus SMTP for those that cannot send, and refuses a verb the backend
//! does not serve before connecting.
//!
//! The declarations also write each unified command's `--help` footer,
//! which names the backends the build leaves out, and filter the MCP tool
//! list, so all three agree.
//!
//! [`pim`] converts each configuration block into its binding, runs the
//! commands on the App through io-pim's `PimRun`, reports the contract's
//! errors as Himalaya's (pimdir's given back whole) and converts the
//! answers into Himalaya's output ([`pim::output`]).
//!
//! ## Protocol-specific commands
//!
//! Each protocol module ignores `--backend`. Subcommands are clap structs
//! the module's command enum dispatches to.
//!
//! The imap, jmap, smtp, gmail, msgraph, maildir, mbox and pimdir commands
//! have no client of their own: they work on the session or store the
//! binding opens, as the unified commands do (`pim::imap::imap_open`,
//! ..., `PimdirPimBackend::new`), each kept apart from the unified one.
//!
//! Only sieve, which no unified command uses, keeps its own client:
//! `build_sieve_client` gives a `SieveClient` holding its `App` and the
//! ManageSieve session.
//!
//! `vacation` runs on the jmap or gmail one, as v3 shared its client.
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
//! first use, keeps them, and drops one once a command failed on it or
//! lost its connection (the unified one through io-pim's `PimKept`).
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
#[cfg(any(backend, feature = "smtp"))]
pub mod base64;
pub mod cli;
pub mod config;
#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
pub mod crlf;
pub mod error;
#[cfg(feature = "gmail")]
pub mod gmail;
#[cfg(feature = "imap")]
pub mod imap;
#[cfg(feature = "jmap")]
pub mod jmap;
pub mod json_schema;
pub mod listing;
#[cfg(feature = "maildir")]
pub mod maildir;
#[cfg(feature = "mbox")]
pub mod mbox;
pub mod mcp;
#[cfg(feature = "msgraph")]
pub mod msgraph;
#[cfg(network)]
pub mod net;
#[cfg(any(feature = "gmail", feature = "msgraph"))]
pub mod output;
#[cfg(any(backend, feature = "smtp"))]
pub mod pim;
#[cfg(feature = "pimdir")]
pub mod pimdir;
#[cfg(any(feature = "imap", feature = "smtp", feature = "sieve"))]
pub mod raw;
#[cfg(any(feature = "gmail", feature = "jmap", feature = "msgraph"))]
pub mod raw_json;
#[cfg(any(
    feature = "gmail",
    feature = "msgraph",
    feature = "jmap",
    feature = "maildir",
    feature = "mbox",
    feature = "sieve"
))]
pub mod receipt;
#[cfg(any(feature = "gmail", feature = "jmap", feature = "msgraph"))]
pub mod refusal;
pub mod repl;
#[cfg(any(feature = "imap", feature = "smtp", feature = "sieve"))]
pub mod sasl;
#[cfg(network)]
pub mod secret;
#[cfg(any(
    feature = "imap",
    feature = "smtp",
    feature = "jmap",
    feature = "sieve"
))]
pub mod server;
pub mod session;
#[cfg(feature = "sieve")]
pub mod sieve;
#[cfg(feature = "smtp")]
pub mod smtp;
pub mod unified;
