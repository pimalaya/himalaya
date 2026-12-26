//! # pimdir mailbox rename
//!
//! The `pimdir mailbox rename` command, queueing a `collection-rename`
//! intent for the store's owner.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pimdir::client::pim::PimdirPimSession;
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{account::Account, error::pimdir::pimdir_failure};

/// Queue the renaming of a mailbox, printing its queue row.
///
/// The sync engine's source that can rename this mailbox renames it on its
/// server, on its next run, keeping its parent and its messages; the new
/// name shows once that sync brings it down. `pimdir queue show` follows
/// the row, and says why when the server refuses, a sibling already holding
/// the name or a name holding the server's hierarchy separator for
/// instance.
#[derive(Debug, Parser)]
pub struct PimdirMailboxRenameCommand {
    /// The mailbox to rename, by id, role or alias.
    #[arg(value_name = "MAILBOX")]
    pub mailbox: String,
    /// Its new name on the server, one level of the hierarchy.
    #[arg(value_name = "NAME")]
    pub name: String,
}

impl PimdirMailboxRenameCommand {
    /// Queues the intent and prints its row.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        pim: &mut PimdirPimSession,
    ) -> Result<()> {
        let mailbox = account.resolve_mailbox(&self.mailbox).to_owned();
        let renamed = pim.rename_mailbox(&mailbox, &self.name);
        let renamed = renamed.map_err(pimdir_failure)?;

        printer.out(PimdirMailboxRenameOutput {
            id: renamed.mailbox.unwrap_or_else(|| mailbox.clone()),
            row: renamed.queue_id.id,
            handle: renamed.queue_id.to_string(),
            mailbox,
            name: self.name,
            source: renamed.source,
        })
    }
}

/// The `pimdir mailbox rename` output.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PimdirMailboxRenameOutput {
    /// The id of the mailbox renamed, which it keeps until the sync
    /// performing the row brings the new name down.
    pub id: String,
    /// The `collection-rename` row.
    pub row: i64,
    /// The row's handle, its id under the store's identity (pimdir STORAGE
    /// §4.5), which `pimdir queue show` and `cancel` take and check.
    pub handle: String,
    /// The mailbox renamed, as given once its alias is resolved.
    pub mailbox: String,
    /// Its new name.
    pub name: String,
    /// The source renaming it.
    pub source: String,
}

impl fmt::Display for PimdirMailboxRenameOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "Mailbox {} queued for renaming to {} by {} as row {} (handle {})",
            sanitize::text(&self.mailbox),
            sanitize::text(&self.name),
            sanitize::text(&self.source),
            self.row,
            self.handle,
        )
    }
}
