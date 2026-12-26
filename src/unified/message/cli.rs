//! # Message command
//!
//! The `message` command, dispatching onto its subcommands.

use anyhow::Result;
use clap::Subcommand;
use io_pim::capability::PimCapability;
use pimalaya_cli::printer::Printer;

use crate::{
    client::Client,
    session::Session,
    unified::{
        capability,
        message::{
            add::MessageAddCommand, compose::MessageComposeCommand, copy::MessageCopyCommand,
            delete::MessageDeleteCommand, forward::MessageForwardCommand, mv::MessageMoveCommand,
            parse::MessageParseCommand, read::MessageReadCommand, reply::MessageReplyCommand,
            send::MessageSendCommand,
        },
    },
};

/// Manage messages using the unified API.
///
/// `read` prints a message of a mailbox, `parse` the same view of a raw
/// message given as a file or on stdin, without an account.
///
/// `compose`, `reply` and `forward` build a message from flags and print
/// it, unless `--save` saves it to a mailbox or `--send` sends it.
///
/// `send` and `add` take a raw RFC 5322 message as it is, to send it or to
/// save it to a mailbox. Richer composition belongs to a standalone tool
/// such as mml, its output piped into them.
///
/// `copy`, `move` and `delete` act on messages already in a mailbox.
#[derive(Debug, Subcommand)]
pub enum MessageCommand {
    #[command(after_long_help = capability::help("message", "read"))]
    Read(MessageReadCommand),
    Parse(MessageParseCommand),
    #[command(visible_alias = "write", alias = "new", after_long_help = capability::help("message", "compose"))]
    Compose(MessageComposeCommand),
    #[command(after_long_help = capability::help("message", "reply"))]
    Reply(MessageReplyCommand),
    #[command(visible_alias = "fwd", after_long_help = capability::help("message", "forward"))]
    Forward(MessageForwardCommand),
    #[command(after_long_help = capability::help("message", "send"))]
    Send(MessageSendCommand),
    #[command(visible_alias = "save", after_long_help = capability::help("message", "add"))]
    Add(MessageAddCommand),
    #[command(visible_alias = "cp", after_long_help = capability::help("message", "copy"))]
    Copy(MessageCopyCommand),
    #[command(visible_alias = "mv", after_long_help = capability::help("message", "move"))]
    Move(MessageMoveCommand),
    #[command(visible_alias = "rm", alias = "remove", after_long_help = capability::help("message", "delete"))]
    Delete(MessageDeleteCommand),
}

impl MessageCommand {
    /// The capabilities the subcommand reaches with the arguments it was
    /// given, checked before any connection.
    ///
    /// A copy `message.send.save-copy` configures is checked once the
    /// account is read, still before the send.
    pub fn capabilities(&self) -> Vec<PimCapability> {
        let composed = |read: bool, save: bool, send: bool| {
            [
                (read, PimCapability::MessageRead),
                (save && !send, PimCapability::MessageAdd),
                (save && send, PimCapability::SubmitCopy),
                (send, PimCapability::Submit),
            ]
            .into_iter()
            .filter_map(|(reached, capability)| reached.then_some(capability))
            .collect()
        };

        match self {
            Self::Add(cmd) => cmd.capabilities(),
            Self::Compose(cmd) => composed(false, cmd.save.is_some(), cmd.send),
            Self::Copy(_) => vec![PimCapability::MessageCopy],
            Self::Delete(_) => vec![PimCapability::MessageTrash],
            Self::Forward(cmd) => composed(true, cmd.save.is_some(), cmd.send),
            Self::Move(_) => vec![PimCapability::MessageMove],
            Self::Parse(_) => Vec::new(),
            Self::Read(cmd) => cmd.capabilities(),
            Self::Reply(cmd) => composed(true, cmd.save.is_some(), cmd.send),
            Self::Send(cmd) => composed(false, cmd.save.is_some(), true),
        }
    }

    /// Whether the subcommand sends keeping no copy (`--no-save`), which
    /// the routing checks beside its capabilities.
    pub fn keeps_no_copy(&self) -> bool {
        match self {
            Self::Compose(cmd) => cmd.no_save,
            Self::Forward(cmd) => cmd.no_save,
            Self::Reply(cmd) => cmd.no_save,
            Self::Send(cmd) => cmd.no_save,
            _ => false,
        }
    }

    /// Builds a message from the flags of `message compose`, `reply` or
    /// `forward`, then prints, saves or sends it.
    ///
    /// The storage opens first, as v3 did. A sent reply flags its source
    /// answered, a sent forward its source forwarded.
    pub fn compose(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let (capabilities, no_copy) = (self.capabilities(), self.keeps_no_copy());
        crate::unified::run::unified(session, &capabilities, no_copy, |opened| {
            opened.connect()?;
            self.execute(printer, opened)
        })
    }

    /// Runs the subcommand over the account opened for it.
    pub fn execute(self, printer: &mut impl Printer, opened: &mut Client) -> Result<()> {
        match self {
            Self::Compose(cmd) => cmd.execute(printer, opened),
            Self::Forward(cmd) => cmd.execute(printer, opened),
            Self::Parse(cmd) => cmd.execute(printer),
            Self::Reply(cmd) => cmd.execute(printer, opened),
            Self::Add(_)
            | Self::Copy(_)
            | Self::Delete(_)
            | Self::Move(_)
            | Self::Read(_)
            | Self::Send(_) => {
                unreachable!(
                    "message add, copy, move, delete, read and send run over the PIM contract"
                )
            }
        }
    }
}
