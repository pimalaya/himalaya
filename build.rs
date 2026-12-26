//! # Build script
//!
//! Sets the `backend` cfg when any backend exposing a mailbox is enabled
//! (every one but the send-only SMTP), collapsing the repeated feature list.
//!
//! Sets the `unified` cfg when any backend serving the unified commands is
//! enabled: those exposing a mailbox and SMTP.
//!
//! Sets the `network` cfg when any backend opening a connection is enabled
//! (IMAP, SMTP, JMAP, Gmail, Microsoft Graph, ManageSieve): only then does
//! the build carry the network host. Every build reads the `tls` and
//! `proxy` tables.
//!
//! Sets the `bindings` cfg when any backend of io-pim-backends is enabled,
//! ManageSieve among them, serving no capability: only then does a session
//! hold clients.

use std::env;

use pimalaya_cli::build::{features_env, git_envs, target_envs};

/// The backends exposing a mailbox.
const BACKEND: &[&str] = &[
    "IMAP", "JMAP", "GMAIL", "MSGRAPH", "MAILDIR", "MBOX", "PIMDIR",
];

/// The backends serving the unified commands: those exposing a mailbox
/// and SMTP.
const UNIFIED: &[&str] = &[
    "IMAP", "JMAP", "GMAIL", "MSGRAPH", "MAILDIR", "MBOX", "PIMDIR", "SMTP",
];

/// The backends opening a connection.
const NETWORK: &[&str] = &["IMAP", "SMTP", "JMAP", "GMAIL", "MSGRAPH", "SIEVE"];

/// The backends of io-pim-backends.
const BINDINGS: &[&str] = &[
    "IMAP", "SMTP", "JMAP", "GMAIL", "MSGRAPH", "MAILDIR", "MBOX", "PIMDIR", "SIEVE",
];

fn main() {
    features_env(include_str!("./Cargo.toml"));
    target_envs();
    git_envs();

    println!("cargo::rustc-check-cfg=cfg(backend)");
    println!("cargo::rustc-check-cfg=cfg(unified)");
    println!("cargo::rustc-check-cfg=cfg(network)");
    println!("cargo::rustc-check-cfg=cfg(bindings)");

    let enabled = |feature: &&str| env::var_os(format!("CARGO_FEATURE_{feature}")).is_some();

    if BACKEND.iter().any(enabled) {
        println!("cargo::rustc-cfg=backend");
    }

    if UNIFIED.iter().any(enabled) {
        println!("cargo::rustc-cfg=unified");
    }

    if NETWORK.iter().any(enabled) {
        println!("cargo::rustc-cfg=network");
    }

    if BINDINGS.iter().any(enabled) {
        println!("cargo::rustc-cfg=bindings");
    }
}
