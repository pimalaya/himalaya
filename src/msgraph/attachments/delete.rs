//! # Microsoft Graph attachment delete
//!
//! The `msgraph attachments delete` command, removing one attachment
//! from a message.

use anyhow::Result;
use clap::Parser;
use io_msgraph::v1::client::MsgraphRun;
use pimalaya_cli::printer::Printer;

use crate::{msgraph::client::MsgraphClient, receipt::IdReceipt};

/// Delete an attachment (`DELETE
/// /me/messages/{id}/attachments/{aid}`).
#[derive(Debug, Parser)]
pub struct MsgraphAttachmentDeleteCommand {
    /// The id of the message the attachment belongs to.
    #[arg(value_name = "MESSAGE_ID")]
    pub message_id: String,
    /// The id of the attachment to delete.
    #[arg(value_name = "ATTACHMENT_ID")]
    pub id: String,
}

impl MsgraphAttachmentDeleteCommand {
    /// Removes the attachment from the message.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        client
            .app
            .msgraph_attachment_delete(&mut client.session, &self.message_id, &self.id)?;
        printer.out(IdReceipt {
            id: self.id,
            done: "Microsoft Graph attachment successfully deleted",
        })
    }
}
