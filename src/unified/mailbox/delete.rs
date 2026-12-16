//! # Mailbox delete
//!
//! The `mailbox delete` command, deleting one mailbox and the messages it
//! holds; it runs over the PIM contract ([`crate::pim::mailbox_delete`]).

use clap::Parser;

/// Delete a mailbox and the messages it holds.
///
/// The mailbox is named explicitly, with no default, deletion being
/// destructive. What happens to a message the mailbox shares with another,
/// and to the mailboxes it holds, depends on the backend, as the footer
/// below says.
#[derive(Debug, Parser)]
pub struct MailboxDeleteCommand {
    /// The mailbox to delete, by name, alias, role or id.
    #[arg(value_name = "MAILBOX")]
    pub mailbox: String,
}
