//! # Microsoft Graph message send-draft
//!
//! The `msgraph messages send-draft` command, sending an existing draft.

use anyhow::Result;
use clap::Parser;
use io_msgraph::v1::client::MsgraphRun;
use pimalaya_cli::printer::Printer;

use crate::{msgraph::client::MsgraphClient, receipt::IdReceipt};

/// Send an existing Microsoft Graph draft (`POST
/// /me/messages/{id}/send`); Graph moves it to Sent Items.
#[derive(Debug, Parser)]
pub struct MsgraphMessageSendDraftCommand {
    /// The id of the draft to send.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl MsgraphMessageSendDraftCommand {
    /// Sends the draft.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        client
            .app
            .msgraph_message_send(&mut client.session, &self.id)?;
        printer.out(IdReceipt {
            id: self.id,
            done: "Microsoft Graph draft successfully sent",
        })
    }
}
