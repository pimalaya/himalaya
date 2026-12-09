//! # Gmail draft delete
//!
//! The `gmail drafts delete` command, `users.drafts.delete`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailRun;
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Permanently delete a Gmail draft (users.drafts.delete).
#[derive(Debug, Parser)]
pub struct GmailDraftDeleteCommand {
    /// The id of the draft to delete.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl GmailDraftDeleteCommand {
    /// Deletes the draft for good.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        client
            .app
            .gmail_draft_delete(&mut client.session, &self.id)?;

        printer.out(IdReceipt {
            id: self.id,
            done: "Gmail draft successfully deleted",
        })
    }
}
