//! # Build script
//!
//! Sets the `backend` cfg when any backend exposing a mailbox is enabled
//! (every one but the send-only SMTP), collapsing the repeated feature list.
//! Code that also needs SMTP uses `any(backend, feature = "smtp")`.
//!
//! Sets the `app_backend` cfg when any of those runs on an `App` (every one
//! but pimdir), its client then borrowing the session's network settings.

use std::env;

use pimalaya_cli::build::{features_env, git_envs, target_envs};

fn main() {
    features_env(include_str!("./Cargo.toml"));
    target_envs();
    git_envs();

    println!("cargo::rustc-check-cfg=cfg(backend)");
    println!("cargo::rustc-check-cfg=cfg(app_backend)");

    let enabled = |features: &[&str]| {
        features
            .iter()
            .any(|feature| env::var_os(format!("CARGO_FEATURE_{feature}")).is_some())
    };

    let app_backend = ["IMAP", "JMAP", "GMAIL", "MSGRAPH", "MAILDIR", "MBOX"];

    if enabled(&app_backend) || enabled(&["PIMDIR"]) {
        println!("cargo::rustc-cfg=backend");
    }

    if enabled(&app_backend) {
        println!("cargo::rustc-cfg=app_backend");
    }
}
