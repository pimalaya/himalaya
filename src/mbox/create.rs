//! # mbox create
//!
//! The `mbox create` command, creating an empty mbox file under the
//! account root.

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_pim::mail::mailbox::{PimMailboxCreate, PimMailboxCreateParams};
use pimalaya_cli::printer::Printer;

use crate::{
    error::pim::report,
    mbox::{arg::MboxNameArg, raw::MboxRaw},
    utils::id::IdReceipt,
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
    pub fn execute(self, printer: &mut impl Printer, raw: &mut MboxRaw) -> Result<()> {
        let name = self.mbox_name.inner.as_str();
        let (parent, level) = match name.rsplit_once('/') {
            Some((parent, level)) => (Some(parent), level),
            None => (None, name),
        };

        let mbox = &*raw.pim;
        let params = PimMailboxCreateParams {
            name: level,
            parent,
        };
        let created = raw
            .app
            .run(|io| async move { mbox.mailbox_create(io, &mut (), &params).await });
        created.map_err(report)?;
        printer.out(IdReceipt {
            id: self.mbox_name.inner,
            done: "Mbox successfully created",
        })
    }
}
