//! # Vacation command
//!
//! The `vacation` command, its subcommands run by [`crate::pim`] over the
//! backend keeping the auto-reply.

use clap::Subcommand;

use crate::unified::{
    capability,
    vacation::{get::VacationGetCommand, set::VacationSetCommand},
};

/// Manage the auto-reply using the unified API.
///
/// The auto-reply answers incoming mail while it is on, within its window
/// when it has one. It is a feature of the account rather than of a
/// mailbox, so it is read from the first configured backend keeping one,
/// whatever backend stores the mail.
#[derive(Debug, Subcommand)]
pub enum VacationCommand {
    #[command(after_long_help = capability::help("vacation", "get"))]
    Get(VacationGetCommand),
    #[command(after_long_help = capability::help("vacation", "set"))]
    Set(VacationSetCommand),
}
