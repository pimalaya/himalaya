//! # Gmail send-as delete
//!
//! The `gmail settings sendas delete` command,
//! `users.settings.sendAs.delete`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailClient as _;
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Delete a Gmail send-as alias (settings.sendAs.delete).
#[derive(Debug, Parser)]
pub struct GmailSettingsSendAsDeleteCommand {
    /// E-mail address of the send-as alias to delete.
    #[arg(value_name = "EMAIL")]
    pub email: String,
}

impl GmailSettingsSendAsDeleteCommand {
    /// Removes the send-as alias.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        client.send_as_delete(&self.email)?;

        printer.out(IdReceipt {
            id: self.email,
            done: "Gmail send-as successfully deleted",
        })
    }
}
