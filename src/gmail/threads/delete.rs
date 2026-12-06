//! # Gmail thread delete
//!
//! The `gmail threads delete` command, `users.threads.delete`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailClient as _;
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Permanently delete a Gmail thread (users.threads.delete).
#[derive(Debug, Parser)]
pub struct GmailThreadDeleteCommand {
    /// The id of the thread to delete.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl GmailThreadDeleteCommand {
    /// Deletes the thread and its messages for good.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        client.thread_delete(&self.id)?;

        printer.out(IdReceipt {
            id: self.id,
            done: "Gmail thread permanently deleted",
        })
    }
}
