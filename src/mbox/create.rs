//! # mbox create
//!
//! The `mbox create` command, creating an empty mbox file under the
//! account root.

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_pim::mail::mailbox::PimMailboxCreate;
use pimalaya_cli::printer::Printer;

use crate::{
    mbox::{arg::MboxNameArg, client::MboxClient},
    pim::report,
    receipt::IdReceipt,
};

/// Create an mbox.
///
/// An empty file is created under the account root, with its parent
/// directories. In the plain layout an mbox file holds no mailbox, so a
/// name under one is refused; `mbox.thunderbird` nests them.
#[derive(Debug, Parser)]
pub struct MboxMailboxCreateCommand {
    #[command(flatten)]
    pub mbox_name: MboxNameArg,
}

impl MboxMailboxCreateCommand {
    /// Creates the mbox under the account root, its last level under the
    /// others.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MboxClient) -> Result<()> {
        let name = self.mbox_name.inner.as_str();
        let (parent, level) = match name.rsplit_once('/') {
            Some((parent, level)) => (Some(parent), level),
            None => (None, name),
        };

        let mut mbox = client.pim();
        let created = client.app.run(|io| mbox.mailbox_create(io, level, parent));
        created.map_err(report)?;
        printer.out(IdReceipt {
            id: self.mbox_name.inner,
            done: "Mbox successfully created",
        })
    }
}
