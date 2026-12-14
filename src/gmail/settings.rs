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
use io_gmail::v1::send::{GmailSendError, gmail_api_url, gmail_request_json};
use io_http::rfc9110::request::HttpRequest;
use pimalaya_cli::printer::Printer;
use secrecy::SecretString;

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
    let request = raw_put_request(
        &client.session.http_auth,
        &client.session.user_id,
        path,
        settings,
    )?;
    Ok(client.send(request)?)
}

/// The `PUT` replacing the settings at `users/<user>/settings/<path>` with
/// `settings`, authorized by `http_auth`.
fn raw_put_request(
    http_auth: &SecretString,
    user: &str,
    path: &str,
    settings: &impl serde::Serialize,
) -> Result<HttpRequest, GmailSendError> {
    let url = gmail_api_url(&["users", user, "settings", path])?;
    gmail_request_json(http_auth, "PUT", url, settings)
}

#[cfg(test)]
mod tests {
    use io_gmail::v1::rest::settings::{GmailPopAccessWindow, GmailPopSettings};
    use secrecy::SecretString;
    use serde_json::{Value, json};

    use crate::gmail::settings::raw_put_request;

    /// A settings update is a `PUT` on its path, the settings set alone in
    /// its body.
    #[test]
    fn a_settings_update_puts_the_settings_set() {
        let settings = GmailPopSettings {
            access_window: Some(GmailPopAccessWindow::Disabled),
            disposition: None,
        };
        let auth = SecretString::from("Bearer token");
        let request = raw_put_request(&auth, "me", "pop", &settings).unwrap();

        assert_eq!(request.method, "PUT");
        assert_eq!(request.url.path(), "/gmail/v1/users/me/settings/pop");
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body, json!({"accessWindow": "disabled"}));
    }
}
