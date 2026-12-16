//! # Gmail command
//!
//! The `gmail` command, dispatching onto its subcommand groups over the
//! session io-gmail's binding builds, the one the unified commands use.

use anyhow::{Result, anyhow};
use clap::Subcommand;
use io_free::run::Run;
use io_gmail::pim::GmailPimBackend;
use pimalaya_cli::printer::Printer;
use pimalaya_config::secret::SecretResolver;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config},
    gmail::{
        attachments::GmailAttachmentsCommand, drafts::GmailDraftsCommand,
        history::GmailHistoryCommand, labels::GmailLabelsCommand, messages::GmailMessagesCommand,
        profile::GmailProfileCommand, raw::GmailRaw, request::GmailRequestCommand,
        settings::GmailSettingsCommand, threads::GmailThreadsCommand,
    },
    pim::{self, report},
    refusal::{self, Reader},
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
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        (gmail, app): &mut (GmailPimBackend, App<'static>),
    ) -> Result<()> {
        let session = app.run(|io| gmail.session(io)).map_err(report)?;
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

/// Builds the Gmail session of an already-resolved account through the
/// binding, returning it beside the merged [`Account`].
///
/// Bails when the account declares no `[gmail]` block.
pub fn gmail_account_open(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, (GmailPimBackend, App<'static>))> {
    let gmail_config = account_config
        .gmail
        .take()
        .ok_or_else(|| anyhow!("Gmail config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let opened = pim::gmail_open(gmail_config, &mut SecretResolver::new())?;
    Ok((account, opened))
}
