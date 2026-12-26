//! # Maildir flag remove
//!
//! The `maildir flag remove` command, removing flags from the existing
//! set.

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_maildir::flag::{MaildirFlags, remove::maildir_flags_remove};
use pimalaya_cli::printer::Printer;

use crate::{
    maildir::{
        arg::{MaildirPathFlag, MessageIdsArg},
        flag::arg::FlagArg,
        raw::MaildirRaw,
    },
    utils::id::IdsReceipt,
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
    pub fn execute(self, printer: &mut impl Printer, raw: &mut MaildirRaw) -> Result<()> {
        let maildir = raw.resolve(&self.maildir.inner)?;

        let flags = MaildirFlags::from_iter(self.flags.into_iter().map(Into::into));

        let ids: Vec<&str> = self.ids.inner.iter().map(String::as_str).collect();
        let found = raw.found_all(&maildir, &ids)?;

        for id in &found {
            let options = &raw.pim.options;
            let remove = |io| maildir_flags_remove(io, &maildir, id, &flags, options);
            raw.app.run(remove)?;
        }

        printer.out(IdsReceipt {
            ids: found.into_iter().map(String::from).collect(),
            done: "Flag(s) successfully removed",
        })
    }
}
