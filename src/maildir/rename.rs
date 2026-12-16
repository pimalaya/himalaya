//! # Maildir rename
//!
//! The `maildir rename` command, renaming a Maildir under the store
//! root.

use std::path::Path;

use anyhow::{Result, bail};
use clap::Parser;
use io_maildir::client::MaildirRun;
use pimalaya_cli::printer::Printer;

use crate::{
    maildir::{
        arg::{MaildirNameArg, RequiredMaildirPathFlag},
        client::{MaildirClient, validate_maildir_name},
    },
    pim::report,
    receipt::IdReceipt,
    unified::email::mailbox::validate_name,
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
    pub fn execute(self, printer: &mut impl Printer, client: &mut MaildirClient) -> Result<()> {
        let maildir = client.resolve_maildir(&self.maildir_path.inner)?;
        if client.is_root(&maildir) {
            let path = self.maildir_path.inner.display();
            bail!("Cannot rename Maildir `{path}`: it is the store root");
        }

        let to = Path::new(&self.maildir_name.inner);
        validate_maildir_name(to)?;
        let to = client.logical_name(to)?;
        let pim = client.pim();
        for level in to.split('/') {
            validate_name(level)?;
            pim.level(level).map_err(report)?;
        }

        let target = client.session.store.resolve(&to.as_str().into());
        if Path::new(target.as_str()).exists() {
            bail!("Cannot rename Maildir to `{to}`: it already exists");
        }
        if let Some((parent, _)) = to.rsplit_once('/')
            && !client.session.store.maildirpp
            && !client.root.join(parent).is_dir()
        {
            bail!("Cannot rename Maildir to `{to}`: its parent `{parent}` does not exist");
        }

        let from = client.relative_name(&maildir);
        client.app.maildir_rename(&client.session, &from, &to)?;

        printer.out(IdReceipt {
            id: target.as_str().to_owned(),
            done: "Maildir successfully renamed",
        })
    }
}
