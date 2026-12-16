//! # SMTP command
//!
//! The `smtp` command, dispatching onto its subcommands over the session
//! io-smtp's binding opens, the one the unified send opens.

use std::borrow::Cow;

use anyhow::{Result, anyhow};
use clap::Subcommand;
use io_smtp::client::SmtpSession;
use pimalaya_cli::printer::Printer;
use pimalaya_config::secret::SecretResolver;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config},
    pim,
    smtp::{raw::SmtpRawCommand, send::SmtpSendCommand},
};

/// SMTP-specific API.
///
/// Gives access to the raw SMTP API. Every CLI command matches the name of its
/// SMTP counterpart.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum SmtpCommand {
    /// Send a raw RFC 5322 message (MAIL FROM / RCPT TO / DATA).
    Send(SmtpSendCommand),
    /// Send a raw SMTP command and print the verbatim reply.
    Raw(SmtpRawCommand),
}

/// The SMTP session a subcommand speaks on: the binding's, the App it runs
/// on and the capabilities of its last EHLO.
pub struct SmtpRaw {
    /// The catalogue the session runs on.
    pub app: App<'static>,
    /// The session the binding opened.
    pub session: SmtpSession,
    /// The capability lines of the last EHLO, keyword first.
    pub capabilities: Vec<Cow<'static, str>>,
}

impl SmtpCommand {
    /// Refuses, as clap would, a command line the grammar lets through but
    /// the command cannot run, before the session opens.
    pub fn check(&self) -> Result<()> {
        match self {
            Self::Send(cmd) => cmd.check(),
            Self::Raw(_) => Ok(()),
        }
    }

    /// Runs the subcommand on the session the binding opened.
    pub fn execute(self, printer: &mut impl Printer, client: &mut SmtpRaw) -> Result<()> {
        match self {
            Self::Send(cmd) => cmd.execute(printer, client),

            Self::Raw(cmd) => cmd.execute(printer, client),
        }
    }
}

/// Opens the SMTP session of an already-resolved account through the
/// binding, returning it beside the merged [`Account`].
///
/// Bails when the account declares no `[smtp]` block. The account rides
/// along for uniformity with the other commands, the SMTP subcommands
/// ignoring it.
pub fn smtp_account_open(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, SmtpRaw)> {
    let smtp_config = account_config
        .smtp
        .take()
        .ok_or_else(|| anyhow!("SMTP config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let (app, session, data) = pim::smtp_open(smtp_config, &mut SecretResolver::new())?;
    let capabilities = data.capabilities;
    let raw = SmtpRaw {
        app,
        session,
        capabilities,
    };
    Ok((account, raw))
}
