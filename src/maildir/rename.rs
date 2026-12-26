//! # Maildir rename
//!
//! The `maildir rename` command, renaming a Maildir under the store
//! root.

use std::path::Path;

use anyhow::{Result, bail};
use clap::Parser;
use io_free::run::Run;
use io_maildir::{maildir::rename::maildir_rename, path::MaildirPath};
use pimalaya_cli::printer::Printer;

use crate::{
    error::pim::report,
    maildir::{
        arg::{MaildirNameArg, RequiredMaildirPathFlag},
        raw::{MaildirRaw, validate_maildir_name},
    },
    unified::email::mailbox::validate_name,
    utils::id::IdReceipt,
};

/// Rename a Maildir folder.
///
/// NAME is the full new path relative to the store root, so the folder
/// can move across the hierarchy, where `mailbox rename` keeps the parent.
/// Its parent must exist, and the folder must not. The root cannot be
/// renamed. The source is named explicitly, with no default, renaming
/// being destructive.
#[derive(Debug, Parser)]
pub struct MaildirMailboxRenameCommand {
    #[command(flatten)]
    pub maildir_path: RequiredMaildirPathFlag,
    #[command(flatten)]
    pub maildir_name: MaildirNameArg,
}

impl MaildirMailboxRenameCommand {
    /// Renames the Maildir under the store root.
    ///
    /// Both names go root-relative: io-maildir resolves them under the
    /// store root, where absolute paths would land under a second copy.
    pub fn execute(self, printer: &mut impl Printer, raw: &mut MaildirRaw) -> Result<()> {
        let maildir = raw.resolve(&self.maildir_path.inner)?;
        if raw.is_root(&maildir) {
            let path = self.maildir_path.inner.display();
            bail!("Cannot rename Maildir `{path}`: it is the store root");
        }

        let to = Path::new(&self.maildir_name.inner);
        validate_maildir_name(to)?;
        let (to, pim) = (raw.logical(to)?, raw.pim);
        for level in to.split('/') {
            validate_name(level)?;
            pim.level(level).map_err(report)?;
        }

        let target = pim.store.resolve(&to.as_str().into());
        if Path::new(target.as_str()).exists() {
            bail!("Cannot rename Maildir to `{to}`: it already exists");
        }
        if let Some((parent, _)) = to.rsplit_once('/')
            && !pim.store.maildirpp
            && !Path::new(pim.store.root.as_str()).join(parent).is_dir()
        {
            bail!("Cannot rename Maildir to `{to}`: its parent `{parent}` does not exist");
        }

        let from = MaildirPath::from(pim.store.relative_name(&maildir));
        let to = MaildirPath::from(to);
        raw.app
            .run(|io| maildir_rename(io, &pim.store, &from, &to))?;

        printer.out(IdReceipt {
            id: target.as_str().to_owned(),
            done: "Maildir successfully renamed",
        })
    }
}
