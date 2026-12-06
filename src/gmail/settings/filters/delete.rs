//! # Gmail filter delete
//!
//! The `gmail settings filters delete` command,
//! `users.settings.filters.delete`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailClient as _;
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Delete a Gmail filter (users.settings.filters.delete).
#[derive(Debug, Parser)]
pub struct GmailSettingsFilterDeleteCommand {
    /// Identifier of the filter to delete.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl GmailSettingsFilterDeleteCommand {
    /// Deletes the filter.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        client.filter_delete(&self.id)?;

        printer.out(IdReceipt {
            id: self.id,
            done: "Gmail filter successfully deleted",
        })
    }
}
