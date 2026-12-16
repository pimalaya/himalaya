//! # JMAP thread command
//!
//! The `jmap thread` command, dispatching onto its subcommands.

use anyhow::Result;
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    account::context::Account,
    jmap::{cli::JmapRaw, thread::get::JmapThreadGetCommand},
};

/// Manage JMAP threads.
#[derive(Debug, Subcommand)]
pub enum JmapThreadCommand {
    /// Fetch threads by ID (Thread/get).
    Get(JmapThreadGetCommand),
}

impl JmapThreadCommand {
    /// Runs the subcommand against the account's JMAP client.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        client: &mut JmapRaw<'_>,
    ) -> Result<()> {
        match self {
            Self::Get(cmd) => cmd.execute(printer, account, client),
        }
    }
}
