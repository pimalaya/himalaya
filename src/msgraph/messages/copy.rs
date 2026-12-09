//! # Microsoft Graph message copy
//!
//! The `msgraph messages copy` command, copying a message into another
//! folder.

use anyhow::Result;
use clap::Parser;
use io_msgraph::v1::client::MsgraphRun;
use pimalaya_cli::printer::Printer;

use crate::{msgraph::client::MsgraphClient, receipt::IdReceipt};

/// Copy a Microsoft Graph message into another folder (`POST
/// /me/messages/{id}/copy`).
#[derive(Debug, Parser)]
pub struct MsgraphMessageCopyCommand {
    /// The id of the message to copy.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The destination folder id or well-known name.
    #[arg(value_name = "DESTINATION")]
    pub destination: String,
}

impl MsgraphMessageCopyCommand {
    /// Copies the message into the destination folder.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        let message = client
            .app
            .msgraph_message_copy(&mut client.session, &self.id, &self.destination)?
            .response;
        printer.out(IdReceipt {
            id: message.id,
            done: "Microsoft Graph message copied to",
        })
    }
}
