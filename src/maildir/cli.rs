//! # Maildir command
//!
//! The `maildir` command, dispatching onto its subcommands over the store
//! io-maildir's binding holds, the one the unified commands open.

use anyhow::Result;
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    client::{Client, endpoint},
    maildir::{
        create::MaildirMailboxCreateCommand, delete::MaildirMailboxDeleteCommand,
        flag::cli::MaildirFlagCommand, list::MaildirMailboxListCommand,
        message::cli::MaildirMessageCommand, raw::MaildirRaw, rename::MaildirMailboxRenameCommand,
    },
};

/// Maildir-specific API.
///
/// This command gives you access to the raw Maildir API.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum MaildirCommand {
    Create(MaildirMailboxCreateCommand),
    Rename(MaildirMailboxRenameCommand),
    Delete(MaildirMailboxDeleteCommand),
    List(MaildirMailboxListCommand),
    #[command(subcommand)]
    #[command(visible_alias = "msg", aliases = ["messages", "msgs"])]
    Message(MaildirMessageCommand),
    #[command(subcommand)]
    #[command(alias = "flags")]
    Flag(MaildirFlagCommand),
}

impl MaildirCommand {
    /// Runs the subcommand against the store the binding holds.
    pub fn execute(self, printer: &mut impl Printer, client: &mut Client) -> Result<()> {
        let pim = &mut endpoint!(client, Maildir)?.config;
        let (account, app) = (&mut client.account, &mut client.app);
        let raw = &mut MaildirRaw { app, pim };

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
