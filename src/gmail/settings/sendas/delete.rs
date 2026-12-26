//! # Gmail send-as delete
//!
//! The `gmail settings sendas delete` command,
//! `users.settings.sendAs.delete`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailRun;
use pimalaya_cli::printer::Printer;

use crate::{gmail::raw::GmailRaw, utils::id::IdReceipt};

/// Delete a Gmail send-as alias (settings.sendAs.delete).
#[derive(Debug, Parser)]
pub struct GmailSettingsSendAsDeleteCommand {
    /// E-mail address of the send-as alias to delete.
    #[arg(value_name = "EMAIL")]
    pub email: String,
}

impl GmailSettingsSendAsDeleteCommand {
    /// Removes the send-as alias.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailRaw<'_>) -> Result<()> {
        client
            .app
            .gmail_send_as_delete(client.session, &self.email)?;

        printer.out(IdReceipt {
            id: self.email,
            done: "Gmail send-as successfully deleted",
        })
    }
}
