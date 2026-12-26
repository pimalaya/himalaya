//! # Flag remove
//!
//! The `flag remove` command, removing flags from the existing set of one
//! or more messages.

use clap::Parser;

use crate::unified::{
    flag::arg::{FlagsArg, MessageIdsArg},
    mailbox::arg::MailboxArg,
};

/// Remove flags from messages, keeping the ones not named.
///
/// An id the mailbox does not hold is an entry of `errors`, the other
/// messages still flagged; the command then exits 3.
#[derive(Debug, Parser)]
pub struct FlagRemoveCommand {
    #[command(flatten)]
    pub mailbox: MailboxArg,
    #[command(flatten)]
    pub message_ids: MessageIdsArg,
    #[command(flatten)]
    pub flags: FlagsArg,
}
