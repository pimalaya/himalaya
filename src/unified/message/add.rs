//! # Message add
//!
//! The `message add` command, appending a raw RFC 5322 message to a
//! mailbox, sent first with `--send`.

use anyhow::Result;
use clap::Parser;
use io_pim::{capability::PimCapability, mail::flag::PimFlag};
use pimalaya_cli::printer::Printer;

use crate::{
    session::Session,
    unified::{email::flag::Flag, flag::arg::FlagArg, message::arg::MessageArg, run::unified},
};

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

    /// Adds the message to the mailbox, its alias resolved, with the
    /// flags asked.
    ///
    /// With `--send`, sends it first and files it there as `message send
    /// --save` does.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let capabilities = self.capabilities();
        unified(session, &capabilities, false, |opened| {
            opened.connect()?;
            let message = self.message.parse()?;
            let flags = Vec::from_iter(self.flag.iter().map(PimFlag::from));
            let routed = opened.save_or_send(&message, &flags, Some(&self.mailbox), self.send)?;
            routed.map_or(Ok(()), |output| output.print(printer))
        })
    }
}
