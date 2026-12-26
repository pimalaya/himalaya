//! # Message copy
//!
//! The `message copy` command, copying messages between two mailboxes of
//! one account, and the receipt `message copy` and `message move` print.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pim::{capability::PimCapability, mail::message::PimMessageCopyParams, run::PimRun};
use io_pim_backends::BackendKind;
use pimalaya_cli::printer::Printer;
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    error::{
        item::{ItemError, partial_when, write_item_errors},
        pim::sorted_errors,
    },
    session::Session,
    unified::{flag::arg::MessageIdsArg, mailbox::arg::resolve_mailbox_or_default, run::unified},
};

/// Copy messages from one mailbox to another within the active account.
///
/// Both mailboxes are resolved through the account's aliases. Copying
/// across accounts or backends is out of scope.
///
/// An id the mailbox does not hold is an entry of `errors`, the other
/// messages still acted on; the command then exits 3.
#[derive(Debug, Parser)]
pub struct MessageCopyCommand {
    #[command(flatten)]
    pub ids: MessageIdsArg,
    /// Source mailbox name, alias, role or backend-native id, the inbox
    /// when omitted: the `inbox` alias, else the backend's inbox role.
    #[arg(long = "from", short = 'f', value_name = "NAME")]
    pub from: Option<String>,
    /// Destination mailbox name, alias, role or backend-native id.
    #[arg(long = "to", short = 't', value_name = "NAME")]
    pub to: String,
}

impl MessageCopyCommand {
    /// Copies the messages to the destination.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        copy(printer, session, (self.ids, self.from, self.to), false)
    }
}

/// Copies, or moves when `moved`, the messages of `ids` from the mailbox
/// `from`, the inbox when omitted, to `to`, both aliases resolved.
///
/// An id the mailbox does not hold is an item error, in the order of the
/// ids.
pub fn copy(
    printer: &mut impl Printer,
    session: &mut Session,
    (ids, from, to): (MessageIdsArg, Option<String>, String),
    moved: bool,
) -> Result<()> {
    let capability = match moved {
        true => PimCapability::MessageMove,
        false => PimCapability::MessageCopy,
    };
    unified(session, &[capability], false, |opened| {
        opened.reach(&[capability])?;

        let account = &opened.account;
        let from = resolve_mailbox_or_default(account, from.as_deref());
        let to = account.resolve_mailbox(&to).to_string();
        let ids = ids.ids();
        let params = PimMessageCopyParams {
            from: &from,
            to: &to,
            ids: &ids,
        };

        let kind = opened.served(&[capability]);
        let done = opened.run(&[capability], |app, backends| match moved {
            true => app.message_move(backends, &params),
            false => app.message_copy(backends, &params),
        })?;

        let output = CopyOutput {
            moved,
            count: done.count,
            queued: kind == Some(BackendKind::Pimdir),
            errors: sorted_errors(done.errors, &ids),
        };
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// The `message copy` and `message move` output: how many messages were
/// copied or moved.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CopyOutput {
    /// Whether the messages were moved rather than copied.
    #[serde(skip)]
    pub moved: bool,
    /// How many of the given messages were copied or moved.
    pub count: usize,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// The error of each message not acted on, in the order given.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for CopyOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.count;
        let verb = if self.moved { "moving" } else { "copying" };
        let done = if self.moved { "moved" } else { "copied" };

        if self.queued {
            writeln!(f, "{count} message(s) queued for {verb}")?;
        } else {
            writeln!(f, "{count} message(s) successfully {done}")?;
        }

        write_item_errors(f, &self.errors)
    }
}
