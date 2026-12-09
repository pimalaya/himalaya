//! # Maildir flag remove
//!
//! The `maildir flag remove` command, removing flags from the existing
//! set.

use anyhow::Result;
use clap::Parser;
use io_maildir::{client::MaildirRun, flag::MaildirFlags};
use pimalaya_cli::printer::Printer;

use crate::{
    maildir::{
        arg::{MaildirPathFlag, MessageIdsArg},
        client::MaildirClient,
        flag::arg::FlagArg,
    },
    receipt::IdsReceipt,
};

/// Remove Maildir flags from messages.
///
/// Removes the given info flags from the filename of each message
/// identified by the given id(s). Every id is looked up first: an unknown
/// one refuses the whole set, nothing changed.
#[derive(Debug, Parser)]
pub struct MaildirFlagRemoveCommand {
    #[command(flatten)]
    pub ids: MessageIdsArg,
    #[command(flatten)]
    pub maildir: MaildirPathFlag,
    /// Flag(s) to remove from the message. Repeat `-f` per flag (e.g.
    /// `-f seen -f flagged`); a single `-f` takes one value so trailing
    /// message ids are not swallowed as flags.
    #[arg(long = "flag", short, value_name = "FLAG", required = true)]
    pub flags: Vec<FlagArg>,
}

impl MaildirFlagRemoveCommand {
    /// Removes the flags from the existing set of each message.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MaildirClient) -> Result<()> {
        let maildir = client.resolve_maildir(&self.maildir.inner)?;

        let flags = MaildirFlags::from_iter(self.flags.into_iter().map(Into::into));

        let ids: Vec<&str> = self.ids.inner.iter().map(String::as_str).collect();
        let found = client.found_all(&maildir, &ids)?;

        for id in &found {
            client
                .app
                .maildir_flags_remove(&client.session, &maildir, id, &flags)?;
        }

        printer.out(IdsReceipt {
            ids: found.into_iter().map(String::from).collect(),
            done: "Flag(s) successfully removed",
        })
    }
}
