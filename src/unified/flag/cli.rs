//! # Flag command
//!
//! The `flag` command and its subcommands, run over io-pim's contract by
//! [`crate::pim::flag_write`].

use clap::Subcommand;
use io_pim::capability::PimCapability;

use crate::unified::{
    capability,
    email::flag::Flag,
    flag::{add::FlagAddCommand, remove::FlagRemoveCommand, set::FlagSetCommand},
};

/// Manage flags using the unified API.
///
/// A flag acts like a tag, saying what state or kind a message is in.
#[derive(Debug, Subcommand)]
pub enum FlagCommand {
    #[command(after_long_help = capability::help("flag", "add"))]
    Add(FlagAddCommand),
    #[command(after_long_help = capability::help("flag", "set"))]
    Set(FlagSetCommand),
    #[command(visible_alias = "rm", after_long_help = capability::help("flag", "remove"))]
    Remove(FlagRemoveCommand),
}

impl FlagCommand {
    /// The capabilities the subcommand reaches, one per flag it names,
    /// checked before any connection.
    pub fn capabilities(&self) -> Vec<PimCapability> {
        let flags = match self {
            Self::Add(cmd) => &cmd.flags.inner,
            Self::Set(cmd) => &cmd.flags.inner,
            Self::Remove(cmd) => &cmd.flags.inner,
        };

        flags
            .iter()
            .filter_map(|flag| Flag::from(flag).capability())
            .collect()
    }
}
