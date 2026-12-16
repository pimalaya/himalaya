//! # Mailbox list
//!
//! The `mailbox list` command, listing the mailboxes of the active
//! account; it runs over the PIM contract ([`crate::pim::mailbox_list`]).

use clap::Parser;

/// List the mailboxes of the active account.
#[derive(Debug, Parser)]
pub struct MailboxListCommand {
    /// Print the unread and total counts before the name, as `3/120`.
    ///
    /// JMAP and Graph return the counts in the same response, but IMAP
    /// issues one extra `STATUS` per mailbox and Gmail one `labels.get` per
    /// label, which is slow on an account with many. Maildir does not
    /// implement counts at all.
    #[arg(long)]
    pub counts: bool,
}
