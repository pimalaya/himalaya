//! # Maildir command
//!
//! The `maildir` command, dispatching onto its subcommands over the store
//! io-maildir's binding holds, the one the unified commands open.

use anyhow::{Result, anyhow};
use clap::Subcommand;
use io_maildir::pim::MaildirPimBackend;
use pimalaya_cli::printer::Printer;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config},
    maildir::{
        create::MaildirMailboxCreateCommand, delete::MaildirMailboxDeleteCommand,
        flag::cli::MaildirFlagCommand, list::MaildirMailboxListCommand,
        message::cli::MaildirMessageCommand, raw::MaildirRaw, rename::MaildirMailboxRenameCommand,
    },
    pim,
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
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        (pim, app): &mut (MaildirPimBackend, App<'static>),
    ) -> Result<()> {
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

/// Builds the Maildir binding of an already-resolved account, returning
/// it beside the merged [`Account`].
///
/// Bails when the account declares no `[maildir]` block.
pub fn maildir_account_open(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, (MaildirPimBackend, App<'static>))> {
    let maildir_config = account_config
        .maildir
        .take()
        .ok_or_else(|| anyhow!("Maildir config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let pim = pim::maildir_backend(maildir_config);
    Ok((account, (pim, App::local())))
}
