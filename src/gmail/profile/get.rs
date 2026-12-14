//! # Gmail profile get
//!
//! The `gmail profile get` command, `users.getProfile`.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use pimalaya_cli::{fields::Fields, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::gmail::client::GmailClient;

/// Get the Gmail profile: email address, message/thread totals and the
/// current history id.
///
/// JSON output: the profile as Gmail sent it.
#[derive(Debug, Parser)]
pub struct GmailProfileGetCommand;

impl GmailProfileGetCommand {
    /// Fetches the profile and prints it.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let profile = client.raw_get(&["profile"])?;
        printer.out(GmailProfileOutput(Value::Object(profile)))
    }
}

/// The Gmail profile as Gmail sent it, every property kept.
#[derive(Serialize, JsonSchema)]
#[serde(transparent)]
pub(crate) struct GmailProfileOutput(#[schemars(with = "Map<String, Value>")] Value);

impl fmt::Display for GmailProfileOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut fields = Fields::default();
        let rows = [
            ("Email", "emailAddress"),
            ("Messages", "messagesTotal"),
            ("Threads", "threadsTotal"),
            ("History id", "historyId"),
        ];

        for (label, key) in rows {
            match self.0.get(key) {
                Some(Value::String(value)) => fields.push(label, sanitize::text(value)),
                Some(Value::Number(value)) => fields.push(label, value),
                _ => {}
            }
        }

        write!(f, "{fields}")
    }
}
