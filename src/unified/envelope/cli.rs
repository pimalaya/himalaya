//! # Envelope command
//!
//! The `envelope` command, dispatching onto its subcommands.

use clap::Subcommand;

use crate::unified::{
    capability,
    envelope::{list::EnvelopeListCommand, search::EnvelopeSearchCommand},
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
