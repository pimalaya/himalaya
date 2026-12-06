//! # Gmail thread trash
//!
//! The `gmail threads trash` command, `users.threads.trash`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailClient as _;
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Move a Gmail thread to the trash (users.threads.trash).
#[derive(Debug, Parser)]
pub struct GmailThreadTrashCommand {
    /// The id of the thread to trash.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl GmailThreadTrashCommand {
    /// Moves the thread to the trash.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let thread = client.thread_trash(&self.id)?;

        printer.out(IdReceipt {
            id: thread.id,
            done: "Gmail thread successfully trashed",
        })
    }
}
