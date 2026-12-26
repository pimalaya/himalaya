//! # pimdir message add
//!
//! The `pimdir message add` command, staging a message in a mailbox and
//! printing its queue row.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pim::mail::flag::PimFlag;
use io_pimdir::client::pim::PimdirPimSession;
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    account::Account,
    error::pimdir::pimdir_failure,
    unified::{email::flag::Flag, flag::arg::FlagArg, message::arg::MessageArg},
};

/// Stage a raw message in a mailbox, printing its queue row.
///
/// The message is added as `message add` adds it. It has no id until the
/// sync engine applies the row; the row id follows it until then, and the
/// `Message-ID` it is filed under after.
#[derive(Debug, Parser)]
pub struct PimdirMessageAddCommand {
    /// Destination mailbox name or alias.
    #[arg(long = "mailbox", short = 'm', value_name = "NAME")]
    pub mailbox: String,
    /// Flags to set on the new message.
    #[arg(long = "flag", short = 'f', value_name = "FLAG")]
    pub flag: Vec<FlagArg>,
    #[command(flatten)]
    pub message: MessageArg,
}

impl PimdirMessageAddCommand {
    /// Stages the message and prints the row it waits in.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        pim: &mut PimdirPimSession,
    ) -> Result<()> {
        let raw = self.message.parse()?;
        let flags: Vec<Flag> = self.flag.iter().map(Into::into).collect();
        let flags = Vec::from_iter(flags.iter().map(|flag| PimFlag::from_raw(flag.raw())));
        let mailbox = account.resolve_mailbox(&self.mailbox);
        let staged = pim.add_message(mailbox, &flags, &raw);
        let staged = staged.map_err(pimdir_failure)?;

        printer.out(PimdirMessageAddOutput {
            id: staged.link_id,
            row: staged.queue_id.id,
            handle: staged.queue_id.to_string(),
        })
    }
}

/// The `pimdir message add` output.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PimdirMessageAddOutput {
    /// The message's link id, the id it is listed under and the queue
    /// row's `linkId`.
    pub id: String,
    /// The queue row the message waits in, as `pimdir queue list` prints
    /// it.
    pub row: i64,
    /// The row's handle, its id under the store's identity (pimdir STORAGE
    /// §4.5), which `pimdir queue show` and `cancel` take and check.
    pub handle: String,
}

impl fmt::Display for PimdirMessageAddOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "Message {} queued as row {} (handle {})",
            sanitize::text(&self.id),
            self.row,
            self.handle,
        )
    }
}
