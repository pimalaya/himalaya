//! # Account capability
//!
//! `himalaya account capability` run as the built binary, asserting it
//! resolves each capability to the backend serving it without connecting:
//! the JMAP block points at a port nothing listens on and a credential
//! command that fails, so reaching the network would fail the command.

#![cfg(all(feature = "maildir", feature = "jmap"))]

use std::{
    fs,
    process::{Command, Output, Stdio},
};

use serde_json::{Value, json};
use tempfile::TempDir;

/// Runs `--json [args] account capability` for an account syncing a
/// Maildir from JMAP, its block extended with `extra`, returning the rows
/// by name.
fn capabilities(args: &[&str], extra: &str) -> Vec<Value> {
    let output = run(
        args,
        &format!(
            "maildir.root = \"root\"\njmap.server = \"https://127.0.0.1:1\"\njmap.auth.bearer.token.command = \"false\"\n{extra}"
        ),
    );

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );

    listed(&output)
}

/// Runs `--json [args] account capability` for an account of the backend
/// blocks `blocks`.
fn run(args: &[&str], blocks: &str) -> Output {
    let dir = TempDir::new().unwrap();
    let config = dir.path().join("config.toml");
    let account = "[accounts.a]\ndefault = true\nemail = \"a@example.org\"\n";
    fs::write(&config, format!("{account}{blocks}")).unwrap();

    Command::new(env!("CARGO_BIN_EXE_himalaya"))
        .args(["-c", config.to_str().unwrap(), "--json"])
        .args(args)
        .args(["account", "capability"])
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", dir.path())
        .env_remove("XDG_CONFIG_DIRS")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// The rows `output` lists.
fn listed(output: &Output) -> Vec<Value> {
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    json["capabilities"].as_array().unwrap().clone()
}

fn row<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter().find(|row| row["name"] == name).unwrap()
}

#[test]
fn each_capability_names_the_backend_serving_it() {
    let rows = capabilities(&[], "");

    assert_eq!(row(&rows, "mailbox.list")["backends"][0], "maildir");
    assert_eq!(row(&rows, "flags.important")["level"], "none");
    assert_eq!(row(&rows, "vacation")["backends"][0], "jmap");
    assert_eq!(row(&rows, "vacation")["level"], "server");
    assert_eq!(row(&rows, "submit")["backends"][0], "jmap");
    assert_eq!(row(&rows, "submit.copy")["backends"], json!(["jmap"]));
}

/// A send over SMTP keeping its copy with no storage `--backend` allows
/// names the sender alone, no backend filing the copy.
#[cfg(feature = "smtp")]
#[test]
fn a_sent_copy_with_no_storage_names_the_sender_alone() {
    let rows = capabilities(&["--backend", "smtp"], "smtp.server = \"127.0.0.1:1\"\n");
    assert_eq!(row(&rows, "submit.copy")["backends"], json!(["smtp"]));
    assert_eq!(row(&rows, "mailbox.list")["backends"], json!([]));
}

/// A store that cannot be read costs the rows it runs alone, coded none
/// with the reason, when another backend holds the mail.
#[cfg(feature = "pimdir")]
#[test]
fn a_store_unread_leaves_the_rows_of_the_other_backends() {
    let extra = "pimdir.root = \"/nonexistent/store\"\n";
    let rows = capabilities(&["--backend", "maildir"], extra);
    assert_eq!(row(&rows, "submit")["backends"], json!([]));

    let account = "maildir.root = \"/nonexistent/maildir\"\n";
    let output = run(&[], &format!("{account}{extra}"));
    assert!(output.status.success(), "{output:?}");
    let rows = listed(&output);
    assert_eq!(row(&rows, "mailbox.list")["backends"], json!(["maildir"]));
    assert_eq!(row(&rows, "mailbox.list")["level"], "full");
    assert_eq!(row(&rows, "submit")["backends"], json!(["pimdir"]));
    assert_eq!(row(&rows, "submit")["level"], "none");
    let detail = row(&rows, "submit")["detail"].as_str().unwrap();
    assert!(detail.starts_with("No pimdir store at `/nonexistent/store`"));
}

/// A store holding the mail that cannot be read fails the command.
#[cfg(feature = "pimdir")]
#[test]
fn a_store_unread_holding_the_mail_fails() {
    let output = run(&[], "pimdir.root = \"/nonexistent/store\"\n");
    assert_eq!(Some(1), output.status.code());
    let err: Value = serde_json::from_slice(&output.stdout).unwrap();
    let text = err["error"].as_str().unwrap();
    assert!(text.starts_with("No pimdir store at `/nonexistent/store`"));
}

#[test]
fn a_backend_filter_shows_the_account_under_it() {
    let rows = capabilities(&["--backend", "jmap"], "");

    assert_eq!(row(&rows, "mailbox.list")["backends"][0], "jmap");
    assert_eq!(row(&rows, "mailbox.delete")["level"], "partial");
    assert_eq!(row(&rows, "submit")["backends"][0], "jmap");
}

#[test]
fn a_maildir_keeps_keywords_only_with_dovecot_keywords_on() {
    let rows = capabilities(&[], "maildir.keywords.header = \"x-keywords\"\n");
    assert_eq!(row(&rows, "flags.junk")["level"], "none");

    let rows = capabilities(&[], "maildir.keywords.dovecot = true\n");
    assert_eq!(row(&rows, "flags.important")["level"], "partial");
    assert_eq!(row(&rows, "flags.junk")["level"], "partial");
}
