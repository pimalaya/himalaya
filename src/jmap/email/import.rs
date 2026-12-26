//! # JMAP email import
//!
//! The `jmap email import` command, a blob upload then an RFC 8621
//! `Email/import`.

use std::{collections::BTreeMap, fmt};

use anyhow::{Context, Result};
use clap::Parser;
use io_jmap::{
    client::JmapRun,
    rfc8621::{JMAP_MAIL_CAPABILITY, email::import::JmapEmailImportArgs},
};
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    jmap::{
        cli::JmapRaw,
        error::{format_set_error, set_error},
    },
    unified::message::arg::MessageArg,
};

/// Import an RFC 5322 message into a mailbox (upload, then Email/import).
///
/// The message comes from a file path, an inline string or piped standard
/// input. `--upload-only` stops after the upload and prints the blob id.
#[derive(Debug, Parser)]
pub struct JmapEmailImportCommand {
    /// Mailbox ID(s) to place the imported email in.
    #[arg(long, value_name = "MAILBOX-ID")]
    pub mailbox_id: Vec<String>,
    /// Keywords to set on the imported email (e.g. `$seen`).
    #[arg(long, value_name = "KEYWORD")]
    pub keyword: Vec<String>,
    /// Override the `receivedAt` timestamp (RFC 3339).
    #[arg(long, value_name = "DATE")]
    pub received_at: Option<String>,
    /// Only upload the blob and print the blobId; skip Email/import.
    #[arg(long)]
    pub upload_only: bool,
    #[command(flatten)]
    pub message: MessageArg,
}

impl JmapEmailImportCommand {
    /// Uploads the message as a blob, then imports it.
    pub fn execute(self, printer: &mut impl Printer, client: &mut JmapRaw<'_>) -> Result<()> {
        let data = self.message.parse()?;

        let session = client
            .state
            .session
            .as_ref()
            .expect("session read on opening");
        let account_id = session
            .primary_accounts
            .get(JMAP_MAIL_CAPABILITY)
            .map(|s| s.as_str())
            .unwrap_or("");
        let upload_url = session
            .resolve_upload_url(account_id)
            .context("Resolved JMAP upload URL is invalid")?;

        let blob_id = client
            .app
            .jmap_blob_upload(client.state, &upload_url, "message/rfc822", data)?
            .blob_id;

        if self.upload_only {
            return printer.out(JmapEmailImportOutput { id: None, blob_id });
        }

        let mailbox_ids: BTreeMap<String, bool> =
            self.mailbox_id.into_iter().map(|m| (m, true)).collect();

        let keywords = if self.keyword.is_empty() {
            None
        } else {
            Some(self.keyword.iter().map(|kw| (kw.clone(), true)).collect())
        };

        let import = JmapEmailImportArgs {
            blob_id: blob_id.clone(),
            mailbox_ids,
            keywords,
            received_at: self.received_at,
        };

        let mut emails = BTreeMap::new();
        emails.insert(blob_id.clone(), import);

        let output = client.app.jmap_email_import(client.state, emails)?;

        if let Some(err) = output.not_created.get(&blob_id) {
            let mut msg = format!("Import JMAP email from blob `{blob_id}` error");
            msg.push_str(&format_set_error(err));
            return Err(set_error(msg, err));
        }

        let id = output
            .created
            .get(&blob_id)
            .and_then(|email| email.id.clone());

        printer.out(JmapEmailImportOutput { id, blob_id })
    }
}

/// The `jmap email import` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JmapEmailImportOutput {
    /// The id of the imported email, `null` with `--upload-only` or when
    /// the server returns none.
    id: Option<String>,
    /// The id of the uploaded blob.
    blob_id: String,
}

impl fmt::Display for JmapEmailImportOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.id {
            Some(id) => {
                let id = sanitize::text(id);
                writeln!(f, "JMAP email successfully imported: {id}")
            }
            None => {
                let id = sanitize::text(&self.blob_id);
                writeln!(f, "JMAP blob successfully uploaded: {id}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::jmap::email::import::JmapEmailImportOutput;

    /// An id is the server's: it cannot drive the terminal.
    #[test]
    fn an_id_prints_defused() {
        let mut output = JmapEmailImportOutput {
            id: Some("a\u{1b}[2J".into()),
            blob_id: "b\u{7}".into(),
        };
        assert!(output.to_string().ends_with(": a\u{fffd}[2J\n"));

        output.id = None;
        assert!(output.to_string().ends_with(": b\u{fffd}\n"));
    }
}
