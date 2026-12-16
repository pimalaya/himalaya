//! # Maildir message copy
//!
//! The `maildir message copy` command, copying messages into another
//! Maildir.

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_maildir::entry::{MaildirUnique, copy::maildir_entry_copy};
use pimalaya_cli::printer::Printer;

use crate::{
    maildir::{
        arg::{MaildirPathFlag, MaildirSubdirArg, MessageIdsArg, TargetMaildirPathFlag},
        raw::MaildirRaw,
    },
    receipt::IdsReceipt,
};

/// Copy Maildir message(s) to another folder.
///
/// Writes a copy of each message file identified by the given id(s)
/// into the target folder, printing the ids the copies got. Every id is
/// looked up first: an unknown one refuses the whole set, nothing
/// copied.
#[derive(Debug, Parser)]
pub struct MaildirMessageCopyCommand {
    #[command(flatten)]
    pub ids: MessageIdsArg,
    #[command(flatten)]
    pub source: MaildirPathFlag,
    #[command(flatten)]
    pub target: TargetMaildirPathFlag,
    /// Copy the message into a different subdirectory; a copy into `new`
    /// carries no flags, a Maildir keeping none there.
    #[arg(long, short, value_name = "DIR", value_enum)]
    pub subdir: Option<MaildirSubdirArg>,
}

impl MaildirMessageCopyCommand {
    /// Copies the messages into the destination Maildir.
    pub fn execute(self, printer: &mut impl Printer, raw: &mut MaildirRaw) -> Result<()> {
        let source = raw.resolve(&self.source.inner)?;
        let target = raw.resolve(&self.target.inner)?;
        let ids: Vec<&str> = self.ids.inner.iter().map(String::as_str).collect();
        let found = raw.found_all(&source, &ids)?;

        let mut ids = Vec::with_capacity(found.len());
        for id in found {
            let (options, unique) = (&raw.pim.options, MaildirUnique::draw());
            let subdir = self.subdir.clone().map(Into::into);
            ids.push(raw.app.run(|io| {
                maildir_entry_copy(io, id, &source, &target, subdir, options, &unique)
            })?);
        }

        printer.out(IdsReceipt {
            ids,
            done: "Message(s) successfully copied",
        })
    }
}
