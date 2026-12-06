//! # Gmail draft send
//!
//! The `gmail drafts send` command, `users.drafts.send`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::{client::GmailClient as _, rest::drafts::GmailDraft};
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Send a Gmail draft (users.drafts.send).
#[derive(Debug, Parser)]
pub struct GmailDraftSendCommand {
    /// The id of the draft to send.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl GmailDraftSendCommand {
    /// Sends the draft and reports the message it became.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let draft = GmailDraft {
            id: self.id.clone(),
            message: None,
        };

        let message_id = client.draft_send(&draft)?;

        printer.out(IdReceipt {
            id: message_id.id,
            done: "Gmail draft sent as message",
        })
    }
}
