//! # Envelope command
//!
//! The `envelope` command, dispatching onto its subcommands.

use anyhow::Result;
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    account::context::Account,
    unified::{
        capability::{self, Capability},
        client::EmailClient,
        envelope::{list::EnvelopeListCommand, search::EnvelopeSearchCommand},
    },
};

/// Manage envelopes using the unified API.
///
/// An envelope is a small subset of a message's headers, enough to say
/// what the message is about without fetching it.
#[derive(Debug, Subcommand)]
pub enum EnvelopeCommand {
    #[command(visible_alias = "ls", after_long_help = capability::help("envelope", "list"))]
    List(EnvelopeListCommand),
    #[command(visible_alias = "sr", after_long_help = capability::help("envelope", "search"))]
    Search(EnvelopeSearchCommand),
}

impl EnvelopeCommand {
    /// The capabilities the subcommand reaches, checked before any
    /// connection, a refusal one line under `json`.
    pub fn capabilities(&self, json: bool) -> Result<Vec<Capability>> {
        match self {
            Self::List(_) => Ok(vec![Capability::EnvelopeList]),
            Self::Search(cmd) => cmd.capabilities(json),
        }
    }

    /// Runs the subcommand against the active account's client.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        client: &mut EmailClient,
    ) -> Result<()> {
        match self {
            Self::List(_) => unreachable!("envelope list runs over the PIM contract"),
            Self::Search(cmd) => cmd.execute(printer, account, client),
        }
    }
}
