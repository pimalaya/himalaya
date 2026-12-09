//! # Microsoft Graph message create
//!
//! The `msgraph messages create` command, creating a draft from raw MIME.

use anyhow::Result;
use clap::Parser;
use io_msgraph::v1::client::MsgraphRun;
use pimalaya_cli::printer::Printer;

use crate::{
    msgraph::client::MsgraphClient, receipt::IdReceipt, unified::message::arg::MessageArg,
};

/// Create a Microsoft Graph draft message from raw MIME (`POST
/// /me/messages`).
#[derive(Debug, Parser)]
pub struct MsgraphMessageCreateCommand {
    /// Create the draft in this folder id or well-known name (e.g.
    /// `drafts`). Defaults to the mailbox root.
    #[arg(short = 'f', long, value_name = "ID")]
    pub folder: Option<String>,
    #[command(flatten)]
    pub message: MessageArg,
}

impl MsgraphMessageCreateCommand {
    /// Creates the draft from the given MIME bytes.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        let raw = self.message.parse()?;
        let message = client
            .app
            .msgraph_message_create_mime(&mut client.session, self.folder.as_deref(), &raw)?
            .response;
        printer.out(IdReceipt {
            id: message.id,
            done: "Microsoft Graph draft successfully created",
        })
    }
}
