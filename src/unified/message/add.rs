//! # Message add
//!
//! The `message add` command, appending a raw RFC 5322 message to a
//! mailbox; it runs over the PIM contract ([`crate::pim::message_add`]).

use clap::Parser;
use io_pim::capability::PimCapability;

use crate::unified::{email::flag::Flag, flag::arg::FlagArg, message::arg::MessageArg};

/// Add a raw RFC 5322 message to a mailbox as it is.
///
/// Nothing is built: the message is saved as given, its line endings
/// made CRLF, with the flags `--flag` sets. It comes from a file path,
/// the message itself or piped standard input. `message compose`,
/// `reply` and `forward` build one from flags instead, and save it with
/// `--save`.
#[derive(Debug, Parser)]
pub struct MessageAddCommand {
    /// Destination mailbox name, alias or role.
    #[arg(long = "mailbox", short = 'm', value_name = "NAME")]
    pub mailbox: String,
    /// Flags to set on the new message.
    #[arg(long = "flag", short = 'f', value_name = "FLAG")]
    pub flag: Vec<FlagArg>,
    /// Send the message too, before appending it, as `message send
    /// --save` does.
    #[arg(long)]
    pub send: bool,
    #[command(flatten)]
    pub message: MessageArg,
}

impl MessageAddCommand {
    /// The capabilities the command reaches: the addition, or the send
    /// and its copy with `--send`, then the flags it sets.
    pub fn capabilities(&self) -> Vec<PimCapability> {
        let mut capabilities = match self.send {
            true => vec![PimCapability::SubmitCopy, PimCapability::Submit],
            false => vec![PimCapability::MessageAdd],
        };
        let flags = self.flag.iter().map(Flag::from);
        capabilities.extend(flags.filter_map(|flag| flag.capability()));
        capabilities
    }
}
