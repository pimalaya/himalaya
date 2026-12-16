//! # Maildir flag set
//!
//! The `maildir flag set` command, replacing the whole flag set.

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_maildir::{
    entry::MaildirUnique,
    flag::{MaildirFlags, set::maildir_flags_set},
};
use pimalaya_cli::printer::Printer;

use crate::{
    maildir::{
        arg::{MaildirPathFlag, MessageIdsArg},
        flag::arg::FlagArg,
        raw::MaildirRaw,
    },
    receipt::IdsReceipt,
};

/// Set Maildir flags on messages.
///
/// Replaces the info flags in the filename of each message identified
/// by the given id(s) with the given flags. Every id is looked up first:
/// an unknown one refuses the whole set, nothing changed.
#[derive(Debug, Parser)]
pub struct MaildirFlagSetCommand {
    #[command(flatten)]
    pub ids: MessageIdsArg,
    #[command(flatten)]
    pub maildir: MaildirPathFlag,
    /// Flag(s) to set on the message. Repeat `-f` per flag (e.g. `-f
    /// seen -f flagged`); a single `-f` takes one value so trailing
    /// message ids are not swallowed as flags.
    #[arg(long = "flag", short, value_name = "FLAG", required = true)]
    pub flags: Vec<FlagArg>,
}

impl MaildirFlagSetCommand {
    /// Replaces the flag set of each message.
    pub fn execute(self, printer: &mut impl Printer, raw: &mut MaildirRaw) -> Result<()> {
        let maildir = raw.resolve(&self.maildir.inner)?;

        let flags = MaildirFlags::from_iter(self.flags.into_iter().map(Into::into));

        let ids: Vec<&str> = self.ids.inner.iter().map(String::as_str).collect();
        let found = raw.found_all(&maildir, &ids)?;

        for id in &found {
            let (options, unique) = (&raw.pim.options, MaildirUnique::draw());
            let set = |io| maildir_flags_set(io, &maildir, id, &flags, options, &unique);
            raw.app.run(set)?;
        }

        printer.out(IdsReceipt {
            ids: found.into_iter().map(String::from).collect(),
            done: "Flag(s) successfully changed",
        })
    }
}
