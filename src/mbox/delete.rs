//! # mbox delete
//!
//! The `mbox delete` command, removing an mbox file and its messages.

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_pim::mail::mailbox::PimMailboxDelete;
use pimalaya_cli::printer::Printer;

use crate::{
    mbox::{arg::RequiredMboxPathFlag, client::MboxClient},
    pim::report,
    receipt::IdReceipt,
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
    pub fn execute(self, printer: &mut impl Printer, client: &mut MboxClient) -> Result<()> {
        let mut mbox = client.pim();
        let deleted = client
            .app
            .run(|io| mbox.mailbox_delete(io, &self.mbox_path.inner));
        deleted.map_err(report)?;
        printer.out(IdReceipt {
            id: self.mbox_path.inner,
            done: "Mbox successfully deleted",
        })
    }
}
