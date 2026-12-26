//! # Gmail command
//!
//! The `gmail` command, dispatching onto its subcommand groups over the
//! session io-gmail's binding builds, the one the unified commands use.

use anyhow::Result;
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    client::{Client, endpoint, opened},
    error::refusal::{self, Reader},
    gmail::{
        attachments::GmailAttachmentsCommand, drafts::GmailDraftsCommand,
        history::GmailHistoryCommand, labels::GmailLabelsCommand, messages::GmailMessagesCommand,
        profile::GmailProfileCommand, raw::GmailRaw, request::GmailRequestCommand,
        settings::GmailSettingsCommand, threads::GmailThreadsCommand,
    },
};

/// The reader of what Gmail refused.
const REFUSAL: Reader = crate::gmail::error::refusal;

/// Gmail-specific API.
///
/// Each subcommand group tracks one Gmail REST resource one to one.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum GmailCommand {
    Request(GmailRequestCommand),
    #[command(subcommand)]
    Profile(GmailProfileCommand),
    #[command(subcommand)]
    #[command(alias = "label")]
    Labels(GmailLabelsCommand),
    #[command(subcommand)]
    #[command(visible_alias = "msg", alias = "message")]
    Messages(GmailMessagesCommand),
    #[command(subcommand)]
    #[command(alias = "attachment")]
    Attachments(GmailAttachmentsCommand),
    #[command(subcommand)]
    #[command(alias = "draft")]
    Drafts(GmailDraftsCommand),
    #[command(subcommand)]
    #[command(alias = "thread")]
    Threads(GmailThreadsCommand),
    #[command(subcommand)]
    History(GmailHistoryCommand),
    #[command(subcommand)]
    #[command(alias = "setting")]
    Settings(GmailSettingsCommand),
}

impl GmailCommand {
    /// Refuses what the command cannot run before the session opens: a
    /// `request` URL off the Gmail API.
    pub fn check(&self) -> Result<()> {
        match self {
            Self::Request(cmd) => cmd.check(),
            _ => Ok(()),
        }
    }

    /// Runs the subcommand on the session the binding keeps.
    pub fn execute(self, printer: &mut impl Printer, client: &mut Client) -> Result<()> {
        let session = opened(endpoint!(client, Gmail)?)?;
        let (account, app) = (&mut client.account, &mut client.app);
        let client = &mut GmailRaw { app, session };

        let result = match self {
            Self::Profile(cmd) => cmd.execute(printer, account, client),
            Self::Labels(cmd) => cmd.execute(printer, account, client),
            Self::Messages(cmd) => cmd.execute(printer, account, client),
            Self::Attachments(cmd) => cmd.execute(printer, account, client),
            Self::Drafts(cmd) => cmd.execute(printer, account, client),
            Self::Threads(cmd) => cmd.execute(printer, account, client),
            Self::History(cmd) => cmd.execute(printer, account, client),
            Self::Settings(cmd) => cmd.execute(printer, account, client),
            Self::Request(cmd) => cmd.execute(printer, client),
        };

        refusal::print(printer, &[REFUSAL], result)
    }
}
