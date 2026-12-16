//! # Gmail history
//!
//! The `gmail history` command family, covering `users.history`.

pub mod list;

use anyhow::Result;
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    account::context::Account,
    gmail::{history::list::GmailHistoryListCommand, raw::GmailRaw},
};

/// Manage the Gmail mailbox history (users.history).
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum GmailHistoryCommand {
    List(GmailHistoryListCommand),
}

impl GmailHistoryCommand {
    /// Runs the subcommand against the account's Gmail client.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        client: &mut GmailRaw<'_>,
    ) -> Result<()> {
        match self {
            Self::List(cmd) => cmd.execute(printer, account, client),
        }
    }
}
