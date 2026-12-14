//! # Gmail thread get
//!
//! The `gmail threads get` command, `users.threads.get`.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::{rest::messages::GmailMessage, send::GmailSendError};
use pimalaya_cli::{fields::Fields, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value};
use url::Url;

use crate::gmail::{
    client::{GmailClient, raw_url},
    format::{FormatArg, snippet_text},
    messages::get::message_headers,
};

/// Get a single Gmail thread with all its messages
/// (users.threads.get).
///
/// JSON output: the thread as Gmail sent it, each message's MIME payload
/// included when Gmail supplies one, bodies and attachment metadata under
/// `--format full`. `--header` filters the headers of the text form, and
/// narrows the metadata request, never the JSON payload.
#[derive(Debug, Parser)]
pub struct GmailThreadGetCommand {
    /// The id of the thread to get.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The amount of message detail to return.
    #[arg(long, value_enum, default_value_t)]
    pub format: FormatArg,
    /// Only render the given header. Can be repeated, and matched
    /// case-insensitively.
    ///
    /// Under `--format metadata` it also narrows what Gmail sends back,
    /// since the API honours the filter for that format alone.
    #[arg(long = "header", value_name = "NAME")]
    pub headers: Vec<String>,
}

impl GmailThreadGetCommand {
    /// Fetches the thread and prints it.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let url = self.url(&client.session.user_id)?;
        let thread = client.raw_get_at(url)?;

        printer.out(GmailThreadGetOutput {
            thread: Value::Object(thread),
            headers: self.headers,
        })
    }

    /// The URL of the thread in the mailbox of `user`, at the format
    /// asked, narrowed to the headers asked under the metadata format.
    fn url(&self, user: &str) -> Result<Url, GmailSendError> {
        let query = self.format.query(&self.headers);
        raw_url(user, &["threads", &self.id], query)
    }
}

/// The `gmail threads get` output: the thread as Gmail sent it, every
/// property kept.
#[derive(Serialize, JsonSchema)]
#[serde(transparent)]
pub(crate) struct GmailThreadGetOutput {
    #[schemars(with = "Map<String, Value>")]
    thread: Value,
    /// The headers the text form shows, all of them when empty.
    #[serde(skip)]
    headers: Vec<String>,
}

impl fmt::Display for GmailThreadGetOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = self.thread.get("id").and_then(Value::as_str);
        let names: Vec<&str> = self.headers.iter().map(String::as_str).collect();
        let messages: Vec<GmailMessage> = self
            .thread
            .get("messages")
            .cloned()
            .and_then(|messages| serde_json::from_value(messages).ok())
            .unwrap_or_default();

        let mut thread = Fields::default();
        thread.push("Thread id", sanitize::text(id.unwrap_or_default()));
        write!(f, "{thread}")?;

        for message in &messages {
            let headers = message_headers(message.payload.clone(), &names);
            let labels: Vec<_> = headers
                .iter()
                .map(|header| sanitize::text(&header.name))
                .collect();

            let mut fields = Fields::default();
            fields.push("Message id", sanitize::text(&message.id));

            if let Some(snippet) = &message.snippet {
                fields.push("Snippet", sanitize::text(&snippet_text(snippet)));
            }

            for (label, header) in labels.iter().zip(&headers) {
                fields.push(label, sanitize::text(&header.value));
            }

            write!(f, "\n{fields}")?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::gmail::{format::FormatArg, threads::get::GmailThreadGetCommand};

    /// A thread is asked by its id at the format given, the headers left
    /// out of any format but metadata.
    #[test]
    fn a_thread_is_asked_at_its_format() {
        let command = GmailThreadGetCommand {
            id: "t1".into(),
            format: FormatArg::Minimal,
            headers: vec!["Subject".into()],
        };
        let url = command.url("me").unwrap();

        assert_eq!(url.path(), "/gmail/v1/users/me/threads/t1");
        assert_eq!(url.query(), Some("format=minimal"));
    }
}
