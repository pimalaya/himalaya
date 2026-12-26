//! # Flag command
//!
//! The `flag` command and its subcommands, adding, removing or setting
//! flags on messages, and the receipt naming the flags written.

use std::fmt;

use anyhow::Result;
use clap::Subcommand;
use io_pim::{
    capability::PimCapability,
    mail::flag::{PimFlag, PimFlagOp, PimFlagWriteParams},
    run::PimRun,
};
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
    unified::{
        capability,
        email::flag::Flag,
        flag::{add::FlagAddCommand, remove::FlagRemoveCommand, set::FlagSetCommand},
        run::{FLAG_WRITE, unified},
    },
};

/// Manage flags using the unified API.
///
/// A flag acts like a tag, saying what state or kind a message is in.
#[derive(Debug, Subcommand)]
pub enum FlagCommand {
    #[command(after_long_help = capability::help("flag", "add"))]
    Add(FlagAddCommand),
    #[command(after_long_help = capability::help("flag", "set"))]
    Set(FlagSetCommand),
    #[command(visible_alias = "rm", after_long_help = capability::help("flag", "remove"))]
    Remove(FlagRemoveCommand),
}

impl FlagCommand {
    /// The capabilities the subcommand reaches, one per flag it names,
    /// checked before any connection.
    pub fn capabilities(&self) -> Vec<PimCapability> {
        let flags = match self {
            Self::Add(cmd) => &cmd.flags.inner,
            Self::Set(cmd) => &cmd.flags.inner,
            Self::Remove(cmd) => &cmd.flags.inner,
        };

        flags
            .iter()
            .filter_map(|flag| Flag::from(flag).capability())
            .collect()
    }
}

impl FlagCommand {
    /// Adds, removes or sets flags on messages of a mailbox, its alias
    /// resolved, each id once.
    ///
    /// An id it does not hold is an item error, the errors in the order of
    /// the ids. JMAP writes keywords, which the receipt names as the
    /// backend spelled them.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let capabilities = self.capabilities();
        unified(session, &capabilities, false, |opened| {
            opened.reach(&[PimCapability::EnvelopeList])?;

            let (op, mailbox, ids, flags) = match self {
                Self::Add(cmd) => (PimFlagOp::Add, cmd.mailbox, cmd.message_ids, cmd.flags),
                Self::Remove(cmd) => (PimFlagOp::Remove, cmd.mailbox, cmd.message_ids, cmd.flags),
                Self::Set(cmd) => (PimFlagOp::Set, cmd.mailbox, cmd.message_ids, cmd.flags),
            };
            let (mailbox, ids) = (mailbox.resolve(&opened.account), ids.ids());
            let flags = Vec::from_iter(flags.inner.iter().map(PimFlag::from));
            let params = PimFlagWriteParams {
                mailbox: &mailbox,
                ids: &ids,
                flags: &flags,
                op,
            };

            let kind = opened.served(FLAG_WRITE);

            let written = opened.run(FLAG_WRITE, |app, backends| {
                app.flag_write(backends, &params)
            })?;

            let flags = written.spellings.into_iter().map(Flag::from_raw);

            let output = FlagOutput {
                op,
                flags: flags.collect(),
                count: written.count,
                queued: kind == Some(BackendKind::Pimdir),
                errors: sorted_errors(written.errors, &ids),
            };
            printer.out(&output)?;
            partial_when(&output.errors)
        })
    }
}

/// The `flag add`, `flag remove` and `flag set` output, naming the flags
/// written.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlagOutput {
    /// What the write did, for the confirmation.
    #[serde(skip)]
    pub op: PimFlagOp,
    /// The flags written.
    pub flags: Vec<Flag>,
    /// How many of the given messages were acted on.
    pub count: usize,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// The error of each message not acted on, in the order given.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for FlagOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.count;
        let flags = Vec::from_iter(self.flags.iter().map(Flag::raw));
        let flags = flags.join(", ");
        let line = match (self.op, self.queued) {
            (PimFlagOp::Add, false) => "Successfully added flags to",
            (PimFlagOp::Add, true) => "Flags queued for adding on",
            (PimFlagOp::Remove, false) => "Successfully removed flags from",
            (PimFlagOp::Remove, true) => "Flags queued for removal from",
            (PimFlagOp::Set, false) => "Successfully set flags on",
            (PimFlagOp::Set, true) => "Flags queued for setting on",
        };
        writeln!(f, "{line} {count} message(s): {flags}")?;
        write_item_errors(f, &self.errors)
    }
}
