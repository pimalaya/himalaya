//! # pimdir message send
//!
//! The `pimdir message send` command, queueing a message for the store's
//! owner to send and printing its queue row.

use std::fmt;

use anyhow::{Context, Result};
use clap::Parser;
use io_pim::mail::flag::PimFlag;
use io_pimdir::client::pim::PimdirPimSession;
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    account::Account,
    error::pimdir::pimdir_failure,
    unified::{
        email::{
            flag::{Flag, IanaFlag},
            mailbox::MailboxRole,
        },
        message::arg::MessageArg,
    },
};

/// Queue a message for sending, printing its queue row.
///
/// The message is sent as `message send` sends it: one `submit` row the
/// sync engine performs, anchored on the `--save` mailbox or the `sent`
/// alias. The row id is what `pimdir queue cancel` takes while the message
/// has not left.
#[derive(Debug, Parser)]
pub struct PimdirMessageSendCommand {
    /// Append a copy of the sent message to this mailbox name, alias or
    /// role, overriding `message.send.save-copy`.
    #[arg(long, value_name = "MAILBOX")]
    pub save: Option<String>,
    /// Skip the copy `message.send.save-copy` configures.
    #[arg(long, conflicts_with = "save")]
    pub no_save: bool,
    #[command(flatten)]
    pub message: MessageArg,
}

impl PimdirMessageSendCommand {
    /// Queues the send, and the copy when the owner cannot carry it.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        pim: &mut PimdirPimSession,
    ) -> Result<()> {
        let raw = self.message.parse()?;
        let save = account
            .resolve_save(self.save.as_deref(), self.no_save, true)
            .map(|name| account.resolve_mailbox(name));
        let anchor = save.or_else(|| {
            account
                .mailbox_alias
                .get(MailboxRole::Sent.as_str())
                .map(String::as_str)
        });

        let sent = pim.send_message(anchor, &raw, save.is_some());
        let sent = sent.map_err(pimdir_failure)?;

        let copy_handle = match save {
            Some(mailbox) if !sent.carried => {
                let seen = PimFlag::from_raw(Flag::from_iana(IanaFlag::Seen).raw());
                let copy = pim.add_message(mailbox, &[seen], &raw);
                let copy = copy.map_err(pimdir_failure).with_context(|| {
                    format!("Message queued for sending, but queueing its copy to {mailbox} failed")
                })?;
                Some(copy.queue_id)
            }
            _ => None,
        };

        printer.out(PimdirMessageSendOutput {
            id: sent.staged.link_id,
            row: sent.staged.queue_id.id,
            handle: sent.staged.queue_id.to_string(),
            copy: sent.carried,
            copy_row: copy_handle.as_ref().map(|copy| copy.id),
            copy_handle: copy_handle.map(|copy| copy.to_string()),
        })
    }
}

/// The `pimdir message send` output.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PimdirMessageSendOutput {
    /// The message's link id, the queue row's `linkId`.
    pub id: String,
    /// The `submit` row the message waits in until the owner sends it, as
    /// `pimdir queue list` prints it.
    pub row: i64,
    /// The row's handle, its id under the store's identity (pimdir STORAGE
    /// §4.5), which `pimdir queue show` and `cancel` take and check.
    pub handle: String,
    /// Whether the `submit` row carries the copy, filed once sent.
    pub copy: bool,
    /// The row of the copy queued beside the send, for an owner that
    /// cannot carry it.
    pub copy_row: Option<i64>,
    /// The handle of that row.
    pub copy_handle: Option<String>,
}

impl fmt::Display for PimdirMessageSendOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Message {} queued for sending as row {} (handle {})",
            sanitize::text(&self.id),
            self.row,
            self.handle,
        )?;
        if let (Some(row), Some(handle)) = (self.copy_row, &self.copy_handle) {
            write!(f, ", its copy as row {row} (handle {handle})")?;
        }
        writeln!(f)
    }
}
