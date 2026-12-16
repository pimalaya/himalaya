//! # Mailbox rename
//!
//! The `mailbox rename` command, giving one mailbox a new name under the
//! same parent; it runs over the PIM contract
//! ([`crate::pim::mailbox_rename`]).

use clap::Parser;

/// Rename a mailbox, keeping its parent.
///
/// The new name is one level of the hierarchy: it replaces the last level
/// of the mailbox's name, the mailbox staying where it is with its
/// messages. On a backend naming mailboxes by path, the id changes with
/// the name.
#[derive(Debug, Parser)]
pub struct MailboxRenameCommand {
    /// The mailbox to rename, by name, alias, role or id.
    #[arg(value_name = "MAILBOX")]
    pub mailbox: String,
    /// Its new name, one level of the hierarchy.
    #[arg(value_name = "NAME")]
    pub name: String,
}
