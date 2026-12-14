//! # Build script
//!
//! Sets the `backend` cfg when any backend exposing a mailbox is enabled
//! (every one but the send-only SMTP), collapsing the repeated feature list.
//! Code that also needs SMTP uses `any(backend, feature = "smtp")`.
//!
//! Sets the `network` cfg when any backend opening a connection is enabled
//! (IMAP, SMTP, JMAP, Gmail, Microsoft Graph, ManageSieve): only then does
//! the build carry the network host. Every build reads the `tls` and
//! `proxy` tables.

use std::env;

use pimalaya_cli::build::{features_env, git_envs, target_envs};

/// The backends exposing a mailbox.
const BACKEND: &[&str] = &[
    "IMAP", "JMAP", "GMAIL", "MSGRAPH", "MAILDIR", "MBOX", "PIMDIR",
];

/// The backends opening a connection.
const NETWORK: &[&str] = &["IMAP", "SMTP", "JMAP", "GMAIL", "MSGRAPH", "SIEVE"];

fn main() {
    features_env(include_str!("./Cargo.toml"));
    target_envs();
    git_envs();

    println!("cargo::rustc-check-cfg=cfg(backend)");
    println!("cargo::rustc-check-cfg=cfg(network)");

    let enabled = |feature: &&str| env::var_os(format!("CARGO_FEATURE_{feature}")).is_some();

    if BACKEND.iter().any(enabled) {
        println!("cargo::rustc-cfg=backend");
    }

    if NETWORK.iter().any(enabled) {
        println!("cargo::rustc-cfg=network");
    }
}
