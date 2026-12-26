//! # mbox delete
//!
//! The `mbox delete` command, removing an mbox file and its messages.

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_pim::mail::mailbox::{PimMailboxDelete, PimMailboxDeleteParams};
use pimalaya_cli::printer::Printer;

use crate::{
    error::pim::report,
    mbox::{arg::RequiredMboxPathFlag, raw::MboxRaw},
    utils::id::IdReceipt,
};

/// Delete an mbox.
///
/// The file and every message in it go, under lock so no delivery lands
/// in it meanwhile. The target is named explicitly, with no default,
/// deletion being destructive. In the Thunderbird layout an mbox holding
/// others is refused.
#[derive(Debug, Parser)]
pub struct MboxMailboxDeleteCommand {
    #[command(flatten)]
    pub mbox_path: RequiredMboxPathFlag,
}

impl MboxMailboxDeleteCommand {
    /// Deletes the mbox and every message in it.
    pub fn execute(self, printer: &mut impl Printer, raw: &mut MboxRaw) -> Result<()> {
        let mbox = &*raw.pim;
        let params = PimMailboxDeleteParams {
            mailbox: &self.mbox_path.inner,
        };
        let deleted = raw
            .app
            .run(|io| async move { mbox.mailbox_delete(io, &mut (), &params).await });
        deleted.map_err(report)?;
        printer.out(IdReceipt {
            id: self.mbox_path.inner,
            done: "Mbox successfully deleted",
        })
    }
}
