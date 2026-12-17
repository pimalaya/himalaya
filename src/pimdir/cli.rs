//! # pimdir command
//!
//! The `pimdir` command, dispatching onto its subcommands over the store
//! the binding holds, the one the unified commands open.

use anyhow::{Result, anyhow};
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    account::context::Account,
    config::{AccountConfig, Config},
    pimdir::{
        attachment::cli::PimdirAttachmentCommand, count::PimdirCountCommand,
        flag::cli::PimdirFlagCommand, mailbox::cli::PimdirMailboxCommand,
        message::cli::PimdirMessageCommand, performer::PimdirPerformerCommand,
        pim::PimdirPimBackend, queue::cli::PimdirQueueCommand, search::PimdirSearchCommand,
        status::PimdirStatusCommand, tag::PimdirTagCommand, thread::PimdirThreadCommand,
    },
};

/// pimdir-specific API.
///
/// Reaches what the store holds beside the mail a mailbox lists: the queue
/// of writes the sync engine has not applied yet, any flag a message
/// carries, and the files the account's messages attach. Searches, counts,
/// threads and tags the account's mail through the store's search index,
/// and reports what the store holds of the account.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum PimdirCommand {
    #[command(subcommand)]
    Queue(PimdirQueueCommand),
    #[command(subcommand)]
    Message(PimdirMessageCommand),
    #[command(subcommand)]
    Flag(PimdirFlagCommand),
    #[command(subcommand)]
    Mailbox(PimdirMailboxCommand),
    Performer(PimdirPerformerCommand),
    #[command(subcommand)]
    Attachment(PimdirAttachmentCommand),
    Search(PimdirSearchCommand),
    Count(PimdirCountCommand),
    Thread(PimdirThreadCommand),
    Tag(PimdirTagCommand),
    Status(PimdirStatusCommand),
}

impl PimdirCommand {
    /// Runs the subcommand against the store the binding holds.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        pim: &mut PimdirPimBackend,
    ) -> Result<()> {
        match self {
            Self::Queue(cmd) => cmd.execute(printer, account, pim),
            Self::Message(cmd) => cmd.execute(printer, account, pim),
            Self::Flag(cmd) => cmd.execute(printer, account, pim),
            Self::Mailbox(cmd) => cmd.execute(printer, account, pim),
            Self::Performer(cmd) => cmd.execute(printer, pim),
            Self::Attachment(cmd) => cmd.execute(printer, account, pim),
            Self::Search(cmd) => cmd.execute(printer, account, pim),
            Self::Count(cmd) => cmd.execute(printer, pim),
            Self::Thread(cmd) => cmd.execute(printer, account, pim),
            Self::Tag(cmd) => cmd.execute(printer, account, pim),
            Self::Status(cmd) => cmd.execute(printer, account, pim),
        }
    }
}

/// Opens the pimdir binding of an already-resolved account, returning it
/// beside the merged [`Account`].
///
/// Bails when the account declares no `[pimdir]` block.
pub fn pimdir_account_open(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, PimdirPimBackend)> {
    let pimdir_config = account_config
        .pimdir
        .take()
        .ok_or_else(|| anyhow!("pimdir config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    Ok((account, PimdirPimBackend::new(pimdir_config)?))
}
