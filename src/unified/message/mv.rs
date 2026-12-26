//! # Message move
//!
//! The `message move` command, moving messages between two mailboxes of
//! one account.

use anyhow::Result;
use clap::Parser;
use pimalaya_cli::printer::Printer;

use crate::{
    session::Session,
    unified::{flag::arg::MessageIdsArg, message::copy},
};

/// Move messages from one mailbox to another within the active account.
///
/// Both mailboxes are resolved through the account's aliases. Moving
/// across accounts or backends is out of scope.
///
/// An id the mailbox does not hold is an entry of `errors`, the other
/// messages still acted on; the command then exits 3.
#[derive(Debug, Parser)]
pub struct MessageMoveCommand {
    #[command(flatten)]
    pub ids: MessageIdsArg,
    /// Source mailbox name, alias, role or backend-native id, the inbox
    /// when omitted: the `inbox` alias, else the backend's inbox role.
    #[arg(long = "from", short = 'f', value_name = "NAME")]
    pub from: Option<String>,
    /// Destination mailbox name, alias, role or backend-native id.
    #[arg(long = "to", short = 't', value_name = "NAME")]
    pub to: String,
}

impl MessageMoveCommand {
    /// Moves the messages to the destination.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        copy::copy(printer, session, (self.ids, self.from, self.to), true)
    }
}
