//! # Gmail delegate delete
//!
//! The `gmail settings delegates delete` command,
//! `users.settings.delegates.delete`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailRun;
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Delete a Gmail delegate (users.settings.delegates.delete).
#[derive(Debug, Parser)]
pub struct GmailSettingsDelegateDeleteCommand {
    /// Email address of the delegate to delete.
    #[arg(value_name = "EMAIL")]
    pub email: String,
}

impl GmailSettingsDelegateDeleteCommand {
    /// Removes the delegate.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        client
            .app
            .gmail_delegate_delete(&mut client.session, &self.email)?;

        printer.out(IdReceipt {
            id: self.email,
            done: "Gmail delegate successfully deleted",
        })
    }
}
