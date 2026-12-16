//! # Maildir create
//!
//! The `maildir create` command, laying out a new Maildir under the
//! store root.

use std::path::Path;

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_maildir::client::MaildirRun;
use pimalaya_cli::printer::Printer;

use crate::{
    maildir::{
        arg::MaildirNameArg,
        client::{MaildirClient, validate_maildir_name},
    },
    pim::report,
    receipt::IdReceipt,
    unified::email::mailbox::validate_name,
};

/// Create a Maildir folder.
///
/// Its `cur`, `new` and `tmp` subdirectories are laid out under the
/// store root. NAME is the path relative to the root, every level of it
/// one a listing shows: no `cur`, `new` or `tmp`, no leading dot. An
/// existing folder is refused, coded `mailbox-duplicate`.
#[derive(Debug, Parser)]
pub struct MaildirMailboxCreateCommand {
    #[command(flatten)]
    pub maildir_name: MaildirNameArg,
}

impl MaildirMailboxCreateCommand {
    /// Creates the Maildir under the store root.
    ///
    /// The bare name goes through: io-maildir resolves it under the store
    /// root, where a pre-joined root would land under a second copy of it.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MaildirClient) -> Result<()> {
        let name = Path::new(&self.maildir_name.inner);
        validate_maildir_name(name)?;

        let name = client.logical_name(name)?;
        let pim = client.pim();
        for level in name.split('/') {
            validate_name(level)?;
            pim.level(level).map_err(report)?;
        }

        let vacant = client.app.run(|io| pim.vacant(io, &name));
        vacant.map_err(report)?;
        client.app.maildir_create(&client.session, &name)?;
        let target = client.session.store.resolve(&name.as_str().into());

        printer.out(IdReceipt {
            id: target.as_str().to_owned(),
            done: "Maildir successfully created",
        })
    }
}
