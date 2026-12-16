//! # Mailbox command
//!
//! The `mailbox` command, its subcommands running over the PIM contract
//! ([`crate::pim`]).

use clap::Subcommand;

use crate::unified::{
    capability,
    mailbox::{
        create::MailboxCreateCommand, delete::MailboxDeleteCommand, list::MailboxListCommand,
        rename::MailboxRenameCommand,
    },
};

/// Manage mailboxes using the unified API.
///
/// A mailbox is a message container.
#[derive(Debug, Subcommand)]
pub enum MailboxCommand {
    #[command(visible_alias = "ls", after_long_help = capability::help("mailbox", "list"))]
    List(MailboxListCommand),
    #[command(visible_alias = "new", after_long_help = capability::help("mailbox", "create"))]
    Create(MailboxCreateCommand),
    #[command(visible_alias = "mv", after_long_help = capability::help("mailbox", "rename"))]
    Rename(MailboxRenameCommand),
    #[command(visible_alias = "rm", after_long_help = capability::help("mailbox", "delete"))]
    Delete(MailboxDeleteCommand),
}
