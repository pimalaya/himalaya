//! # Microsoft Graph command
//!
//! The `msgraph` command, dispatching onto its subcommand groups over the
//! session io-msgraph's binding builds, the one the unified commands use.

use anyhow::{Result, anyhow};
use clap::Subcommand;
use io_free::run::Run;
use io_msgraph::pim::MsgraphPimBackend;
use pimalaya_cli::printer::Printer;
use pimalaya_config::secret::SecretResolver;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config},
    msgraph::{
        attachments::cli::MsgraphAttachmentsCommand, mail_folders::cli::MsgraphMailFoldersCommand,
        messages::cli::MsgraphMessagesCommand, profile::cli::MsgraphProfileCommand,
        raw::MsgraphRaw, request::MsgraphRequestCommand,
    },
    pim::{self, report},
    refusal::{self, Reader},
};

/// The reader of what Graph refused.
const REFUSAL: Reader = crate::msgraph::error::refusal;

/// Microsoft Graph-specific API.
///
/// Each subcommand group tracks one Graph mail resource one to one.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum MsgraphCommand {
    Request(MsgraphRequestCommand),
    #[command(subcommand)]
    Profile(MsgraphProfileCommand),
    #[command(subcommand, visible_alias = "folders", aliases = ["mail-folder", "folder"])]
    MailFolders(MsgraphMailFoldersCommand),
    #[command(subcommand, visible_alias = "msg", alias = "message")]
    Messages(MsgraphMessagesCommand),
    #[command(subcommand, alias = "attachment")]
    Attachments(MsgraphAttachmentsCommand),
}

impl MsgraphCommand {
    /// Refuses what the command cannot run before the session opens: a
    /// `request` URL off the Graph API.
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
        (msgraph, app): &mut (MsgraphPimBackend, App<'static>),
    ) -> Result<()> {
        let session = app.run(|io| msgraph.session(io)).map_err(report)?;
        let client = &mut MsgraphRaw { app, session };

        let result = match self {
            Self::Profile(cmd) => cmd.execute(printer, account, client),
            Self::MailFolders(cmd) => cmd.execute(printer, account, client),
            Self::Messages(cmd) => cmd.execute(printer, account, client),
            Self::Attachments(cmd) => cmd.execute(printer, account, client),
            Self::Request(cmd) => cmd.execute(printer, client),
        };

        refusal::print(printer, &[REFUSAL], result)
    }
}

/// Builds the Graph session of an already-resolved account through the
/// binding, returning it beside the merged [`Account`].
///
/// Bails when the account declares no `[msgraph]` block.
pub fn msgraph_account_open(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, (MsgraphPimBackend, App<'static>))> {
    let msgraph_config = account_config
        .msgraph
        .take()
        .ok_or_else(|| anyhow!("Microsoft Graph config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let opened = pim::msgraph_open(msgraph_config, &mut SecretResolver::new())?;
    Ok((account, opened))
}
