//! # Gmail thread untrash
//!
//! The `gmail threads untrash` command, `users.threads.untrash`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailRun;
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Remove a Gmail thread from the trash (users.threads.untrash).
#[derive(Debug, Parser)]
pub struct GmailThreadUntrashCommand {
    /// The id of the thread to untrash.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl GmailThreadUntrashCommand {
    /// Takes the thread back out of the trash.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let thread = client
            .app
            .gmail_thread_untrash(&mut client.session, &self.id)?;

        printer.out(IdReceipt {
            id: thread.id,
            done: "Gmail thread successfully untrashed",
        })
    }
}
