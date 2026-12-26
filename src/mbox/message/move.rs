//! # mbox message move
//!
//! The `mbox message move` command, moving messages to the end of another mbox.

use anyhow::Result;
use clap::Parser;
use pimalaya_cli::printer::Printer;

use crate::{
    mbox::{
        arg::{MboxPathFlag, MessageIdsArg, TargetMboxPathFlag},
        raw::MboxRaw,
    },
    utils::id::IdsReceipt,
};

/// Move mbox message(s) to another mbox.
///
/// Appends each message identified by the given id(s) to the target, then
/// removes it from the source. An interruption leaves the messages in both
/// files, never in neither.
///
/// Prints the ids the messages carry in the target, a message named
/// twice moved once. Every id is looked up first: an unknown one
/// refuses the whole set, nothing moved.
#[derive(Debug, Parser)]
pub struct MboxMessageMoveCommand {
    #[command(flatten)]
    pub ids: MessageIdsArg,
    #[command(flatten)]
    pub source: MboxPathFlag,
    #[command(flatten)]
    pub target: TargetMboxPathFlag,
}

impl MboxMessageMoveCommand {
    /// Moves the messages to the target mbox.
    pub fn execute(self, printer: &mut impl Printer, raw: &mut MboxRaw) -> Result<()> {
        let ids: Vec<&str> = self.ids.inner.iter().map(String::as_str).collect();
        let source = raw.open(&self.source.inner)?;
        raw.require_ids(&source, &ids)?;
        let ids = raw.move_ids(&self.source.inner, &self.target.inner, &ids)?;
        printer.out(IdsReceipt {
            ids,
            done: "Message(s) successfully moved",
        })
    }
}
