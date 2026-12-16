//! # IMAP unselect
//!
//! The `imap unselect` command, RFC 3691 `UNSELECT`.

use anyhow::Result;
use clap::Parser;
use io_imap::client::ImapRun;
use pimalaya_cli::printer::Printer;

use crate::imap::{
    cli::ImapRaw,
    outcome::{self, ImapDoneOutput},
};

/// Unselect the selected mailbox (UNSELECT, RFC 3691).
///
/// `CLOSE` without the expunge. A mailbox has to be selected, so this
/// wants a stateful IMAP session such as `himalaya repl` or a Sirup
/// proxy.
#[derive(Debug, Parser)]
pub struct ImapMailboxUnselectCommand;

impl ImapMailboxUnselectCommand {
    /// Unselects the selected mailbox.
    pub fn execute(self, printer: &mut impl Printer, client: &mut ImapRaw<'_>) -> Result<()> {
        let result = client
            .app
            .imap_mailbox_unselect(client.session)
            .map_err(Into::into)
            .map(|()| ImapDoneOutput {
                done: "IMAP mailbox successfully unselected",
            });

        outcome::print(printer, result)
    }
}
