//! # JMAP command
//!
//! The `jmap` command, dispatching onto its subcommand groups over the
//! session io-jmap's binding reads, the one the unified commands read.

use anyhow::{Result, anyhow};
use clap::Subcommand;
use io_free::run::Run;
use io_jmap::{client::JmapClientState, pim::JmapPimBackend};
use pimalaya_cli::printer::Printer;
use pimalaya_config::secret::SecretResolver;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config},
    jmap::{
        self, email::cli::JmapEmailCommand, identity::cli::JmapIdentityCommand,
        mailbox::cli::JmapMailboxCommand, query::JmapQueryCommand, request::JmapRequestCommand,
        submission::cli::JmapSubmissionCommand, thread::cli::JmapThreadCommand,
        vacation::cli::JmapVacationCommand,
    },
    pim::{self, report},
    refusal,
};

/// JMAP-specific API.
///
/// Each subcommand carries the name of its JMAP counterpart, grouped by
/// data type.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum JmapCommand {
    Request(JmapRequestCommand),
    /// Manage JMAP mailboxes.
    #[command(subcommand, visible_aliases = ["mbox"])]
    Mailbox(JmapMailboxCommand),
    /// Manage JMAP emails.
    #[command(subcommand)]
    Email(JmapEmailCommand),
    /// Manage JMAP threads.
    #[command(subcommand)]
    Thread(JmapThreadCommand),
    /// Manage JMAP sender identities.
    #[command(subcommand)]
    Identity(JmapIdentityCommand),
    /// Manage JMAP email submissions.
    #[command(subcommand)]
    Submission(JmapSubmissionCommand),
    /// Manage JMAP vacation response.
    #[command(subcommand, visible_alias = "vacation")]
    VacationResponse(JmapVacationCommand),

    #[command(hide = true)]
    Query(JmapQueryCommand),
}

/// The JMAP session a subcommand speaks on: the binding's, and the App it
/// runs on.
pub struct JmapRaw<'a> {
    /// The catalogue the session runs on.
    pub app: &'a mut App<'static>,
    /// The session the binding read: the connections, the credential and
    /// the session resource.
    pub state: &'a mut JmapClientState,
}

impl JmapCommand {
    /// Runs the subcommand on the session the binding keeps.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        (jmap, app): &mut (JmapPimBackend, App<'static>),
    ) -> Result<()> {
        let state = app.run(|io| jmap.session(io)).map_err(report)?;
        let client = &mut JmapRaw { app, state };

        let result = match self {
            Self::Mailbox(cmd) => cmd.execute(printer, account, client),
            Self::Email(cmd) => cmd.execute(printer, account, client),
            Self::Thread(cmd) => cmd.execute(printer, account, client),
            Self::Identity(cmd) => cmd.execute(printer, account, client),
            Self::Submission(cmd) => cmd.execute(printer, account, client),
            Self::VacationResponse(cmd) => cmd.execute(printer, account, client),
            Self::Request(cmd) => cmd.execute(printer, client),
            Self::Query(cmd) => cmd.execute(printer, client),
        };

        refusal::print(printer, &[jmap::error::refusal], result)
    }
}

/// Reads the JMAP session of an already-resolved account through the
/// binding, returning it beside the merged [`Account`].
///
/// Bails when the account declares no `[jmap]` block.
pub fn jmap_account_open(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, (JmapPimBackend, App<'static>))> {
    let jmap_config = account_config
        .jmap
        .take()
        .ok_or_else(|| anyhow!("JMAP config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let opened = pim::jmap_open(jmap_config, &mut SecretResolver::new())?;
    Ok((account, opened))
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use crate::{cli::Cli, json_schema::registry};

    /// `request` is the family's HTTP escape hatch, one request object in,
    /// `{response}` out; the hidden `query` still takes a method-calls array.
    #[test]
    fn the_raw_request_is_jmap_request() {
        let mut cli = Cli::command();
        let help = cli
            .find_subcommand_mut("jmap")
            .unwrap()
            .render_help()
            .to_string();
        let listed = |name: &str| {
            help.lines()
                .any(|line| line.trim_start().starts_with(&format!("{name} ")))
        };
        assert!(listed("request"), "{help}");
        assert!(!listed("query"), "{help}");
        assert!(help.contains("Send a raw JMAP request"), "{help}");

        let request = ["himalaya", "jmap", "request", r#"{"methodCalls": []}"#];
        assert!(Cli::try_parse_from(request).is_ok());
        let query = ["himalaya", "jmap", "query", "[]", "--using", "urn:x"];
        assert!(Cli::try_parse_from(query).is_ok());
        let request = ["himalaya", "jmap", "request", "{}", "--using", "urn:x"];
        assert!(Cli::try_parse_from(request).is_err());

        let schemas = registry().schemas;
        let request = &schemas["himalaya-jmap-request"];
        assert!(request.to_string().contains("response"), "{request}");
        let query = &schemas["himalaya-jmap-query"];
        assert!(query.to_string().contains("methodResponses"), "{query}");
    }
}
