//! # Mailbox create
//!
//! The `mailbox create` command, creating one mailbox at the top of the
//! account or under another; it runs over the PIM contract
//! ([`crate::pim::mailbox_create`]).

use clap::Parser;

/// Create a mailbox.
///
/// The name is one level of the hierarchy: the mailbox is created at the
/// top of the account, or under the one `--parent` names. A backend
/// naming the hierarchy by path joins the two with its own delimiter.
#[derive(Debug, Parser)]
pub struct MailboxCreateCommand {
    /// The new mailbox's name, one level of the hierarchy.
    #[arg(value_name = "NAME")]
    pub name: String,
    /// The mailbox to create it under, by name, alias, role or id.
    #[arg(long, value_name = "MAILBOX")]
    pub parent: Option<String>,
}
