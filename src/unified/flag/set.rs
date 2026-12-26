//! # Flag set
//!
//! The `flag set` command, replacing the whole flag set of one or more
//! messages.

use clap::Parser;

use crate::unified::{
    flag::arg::{FlagsArg, MessageIdsArg},
    mailbox::arg::MailboxArg,
};

/// Replace the flags of messages, dropping the ones not named.
///
/// An id the mailbox does not hold is an entry of `errors`, the other
/// messages still flagged; the command then exits 3.
#[derive(Debug, Parser)]
pub struct FlagSetCommand {
    #[command(flatten)]
    pub mailbox: MailboxArg,
    #[command(flatten)]
    pub message_ids: MessageIdsArg,
    #[command(flatten)]
    pub flags: FlagsArg,
}
