//! # Gmail message untrash
//!
//! The `gmail messages untrash` command, `users.messages.untrash`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailRun;
use pimalaya_cli::printer::Printer;

use crate::{gmail::raw::GmailRaw, utils::id::IdReceipt};

/// Remove a Gmail message from the trash (users.messages.untrash).
#[derive(Debug, Parser)]
pub struct GmailMessageUntrashCommand {
    /// The id of the message to untrash.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl GmailMessageUntrashCommand {
    /// Takes the message back out of the trash.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailRaw<'_>) -> Result<()> {
        let message = client.app.gmail_message_untrash(client.session, &self.id)?;
        printer.out(IdReceipt {
            id: message.id,
            done: "Gmail message successfully untrashed",
        })
    }
}
