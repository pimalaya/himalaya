//! # Gmail settings
//!
//! The `gmail settings` command family, covering `users.settings` and
//! its sub-resources.

pub mod autoforwarding;
pub mod convert;
pub mod delegates;
pub mod filters;
pub mod forwarding_addresses;
pub mod imap;
pub mod language;
pub mod pop;
pub mod sendas;
pub mod vacation;

use anyhow::Result;
use clap::Subcommand;
use io_gmail::v1::{
    client::{GmailClient as _, IO},
    send::{gmail_api_url, gmail_request_json, gmail_send},
};
use pimalaya_cli::printer::Printer;

use crate::{
    account::context::Account,
    gmail::{
        client::GmailClient,
        settings::{
            autoforwarding::GmailSettingsAutoForwardingCommand,
            delegates::GmailSettingsDelegatesCommand, filters::GmailSettingsFiltersCommand,
            forwarding_addresses::GmailSettingsForwardingAddressesCommand,
            imap::GmailSettingsImapCommand, language::GmailSettingsLanguageCommand,
            pop::GmailSettingsPopCommand, sendas::GmailSettingsSendAsCommand,
            vacation::GmailSettingsVacationCommand,
        },
    },
};

/// Manage Gmail settings (users.settings), organized by sub-resource.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum GmailSettingsCommand {
    #[command(subcommand)]
    Vacation(GmailSettingsVacationCommand),
    #[command(subcommand)]
    Imap(GmailSettingsImapCommand),
    #[command(subcommand)]
    Pop(GmailSettingsPopCommand),
    #[command(subcommand)]
    Language(GmailSettingsLanguageCommand),
    #[command(subcommand)]
    #[command(visible_aliases = ["autoforwarding"])]
    AutoForwarding(GmailSettingsAutoForwardingCommand),
    #[command(subcommand)]
    #[command(alias = "filter")]
    Filters(GmailSettingsFiltersCommand),
    #[command(subcommand)]
    #[command(alias = "forwarding-address")]
    ForwardingAddresses(GmailSettingsForwardingAddressesCommand),
    #[command(subcommand)]
    #[command(alias = "delegate")]
    Delegates(GmailSettingsDelegatesCommand),
    #[command(subcommand)]
    #[command(visible_aliases = ["sendas"])]
    SendAs(GmailSettingsSendAsCommand),
}

impl GmailSettingsCommand {
    /// Runs the subcommand against the account's Gmail client.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        client: &mut GmailClient,
    ) -> Result<()> {
        match self {
            Self::Vacation(cmd) => cmd.execute(printer, account, client),
            Self::Imap(cmd) => cmd.execute(printer, account, client),
            Self::Pop(cmd) => cmd.execute(printer, account, client),
            Self::Language(cmd) => cmd.execute(printer, account, client),
            Self::AutoForwarding(cmd) => cmd.execute(printer, account, client),
            Self::Filters(cmd) => cmd.execute(printer, account, client),
            Self::ForwardingAddresses(cmd) => cmd.execute(printer, account, client),
            Self::Delegates(cmd) => cmd.execute(printer, account, client),
            Self::SendAs(cmd) => cmd.execute(printer, account, client),
        }
    }
}

/// Replaces the settings at `users/<user>/settings/<path>`, returning
/// Gmail's answer as sent.
pub(crate) fn raw_put(
    client: &mut GmailClient,
    path: &str,
    settings: &impl serde::Serialize,
) -> Result<serde_json::Value> {
    let user = client.context.user_id.clone();
    let url = gmail_api_url(&["users", &user, "settings", path])?;
    let request = gmail_request_json(&client.context.http_auth, "PUT", url, settings)?;
    Ok(client.run(gmail_send(IO, request))?)
}
