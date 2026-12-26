//! # mbox command
//!
//! The `mbox` command, dispatching onto its subcommands over the store
//! io-mbox's binding holds, the one the unified commands open.

use anyhow::Result;
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    client::{Client, endpoint},
    mbox::{
        create::MboxMailboxCreateCommand, delete::MboxMailboxDeleteCommand,
        flag::cli::MboxFlagCommand, list::MboxMailboxListCommand, message::cli::MboxMessageCommand,
        raw::MboxRaw, rename::MboxMailboxRenameCommand,
    },
};

/// mbox-specific API.
///
/// This command gives you access to the raw mbox API: one file per
/// mailbox, flags stored in the `Status`, `X-Status` and `X-Keywords`
/// headers.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum MboxCommand {
    Create(MboxMailboxCreateCommand),
    Rename(MboxMailboxRenameCommand),
    Delete(MboxMailboxDeleteCommand),
    List(MboxMailboxListCommand),
    #[command(subcommand)]
    #[command(visible_alias = "msg", aliases = ["messages", "msgs"])]
    Message(MboxMessageCommand),
    #[command(subcommand)]
    #[command(alias = "flags")]
    Flag(MboxFlagCommand),
}

impl MboxCommand {
    /// Runs the subcommand against the store the binding holds, the index
    /// caches under the user's cache directory.
    pub fn execute(self, printer: &mut impl Printer, client: &mut Client) -> Result<()> {
        let pim = &mut endpoint!(client, Mbox)?.config;
        let (account, app) = (&mut client.account, &mut client.app);
        let cache_dir = dirs::cache_dir().map(|dir| dir.join("himalaya").join("mbox"));
        let raw = &mut MboxRaw {
            app,
            pim,
            cache_dir,
        };

        match self {
            Self::Create(cmd) => cmd.execute(printer, raw),
            Self::Rename(cmd) => cmd.execute(printer, raw),
            Self::Delete(cmd) => cmd.execute(printer, raw),
            Self::List(cmd) => cmd.execute(printer, account, raw),
            Self::Message(cmd) => cmd.execute(printer, raw),
            Self::Flag(cmd) => cmd.execute(printer, account, raw),
        }
    }
}
