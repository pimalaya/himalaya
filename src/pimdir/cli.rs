//! # pimdir command
//!
//! The `pimdir` command, dispatching onto its subcommands over the session
//! of the store's endpoint, opened as the unified commands open it.

use anyhow::Result;
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    client::{Client, endpoint, opened},
    pimdir::{
        attachment::cli::PimdirAttachmentCommand, count::PimdirCountCommand,
        flag::cli::PimdirFlagCommand, mailbox::cli::PimdirMailboxCommand,
        message::cli::PimdirMessageCommand, performer::PimdirPerformerCommand,
        queue::cli::PimdirQueueCommand, search::PimdirSearchCommand, status::PimdirStatusCommand,
        tag::PimdirTagCommand, thread::PimdirThreadCommand,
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
    /// Runs the subcommand against the session the endpoint keeps.
    pub fn execute(self, printer: &mut impl Printer, client: &mut Client) -> Result<()> {
        let pim = opened(endpoint!(client, Pimdir)?)?;
        let account = &mut client.account;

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
