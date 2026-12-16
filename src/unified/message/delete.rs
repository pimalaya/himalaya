//! # Message delete
//!
//! The `message delete` command, trashing messages or, once they are in
//! the trash, removing them; it runs over the PIM contract
//! ([`crate::pim::message_delete`]).

use clap::Parser;

use crate::unified::{flag::arg::MessageIdsArg, mailbox::arg::MailboxArg};

/// Delete messages, trash first.
///
/// The messages are moved to the trash, or removed for good when they are
/// already there. The trash comes from `mailbox.alias.trash` when set, and
/// from the backend's trash role otherwise.
///
/// On an IMAP server without UIDPLUS, removing from the trash only flags
/// the messages `\Deleted`, and a later expunge reclaims them.
///
/// An id the mailbox does not hold is an entry of `errors`, the other
/// messages still acted on; the command then exits 3.
#[derive(Debug, Parser)]
pub struct MessageDeleteCommand {
    #[command(flatten)]
    pub mailbox: MailboxArg,
    #[command(flatten)]
    pub message_ids: MessageIdsArg,
}
