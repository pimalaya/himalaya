//! # Maildir delete
//!
//! The `maildir delete` command, removing a Maildir and its messages.

use anyhow::{Result, bail};
use clap::Parser;
use io_free::run::Run;
use io_maildir::{maildir::delete::maildir_delete, path::MaildirPath};
use pimalaya_cli::printer::Printer;

use crate::{
    maildir::{arg::RequiredMaildirPathFlag, raw::MaildirRaw},
    utils::id::IdReceipt,
};

/// Delete a Maildir folder.
///
/// The directory goes, with every message in it and every folder below
/// it, nested Maildirs included, where `mailbox delete` refuses a
/// Maildir holding others. The root cannot be deleted. The target is
/// named explicitly, with no default, deletion being destructive.
#[derive(Debug, Parser)]
pub struct MaildirMailboxDeleteCommand {
    #[command(flatten)]
    pub maildir_path: RequiredMaildirPathFlag,
}

impl MaildirMailboxDeleteCommand {
    /// Deletes the Maildir and every message in it.
    ///
    /// The name goes root-relative: io-maildir resolves it under the store
    /// root, where an absolute path would land under a second copy of it.
    pub fn execute(self, printer: &mut impl Printer, raw: &mut MaildirRaw) -> Result<()> {
        let maildir = raw.resolve(&self.maildir_path.inner)?;
        if raw.is_root(&maildir) {
            let path = self.maildir_path.inner.display();
            bail!("Cannot delete Maildir `{path}`: it is the store root");
        }

        let store = &raw.pim.store;
        let name = MaildirPath::from(store.relative_name(&maildir));
        raw.app.run(|io| maildir_delete(io, store, &name))?;

        printer.out(IdReceipt {
            id: maildir.path().to_string(),
            done: "Maildir successfully deleted",
        })
    }
}
