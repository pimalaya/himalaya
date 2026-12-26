//! # Microsoft Graph command
//!
//! The `msgraph` command, dispatching onto its subcommand groups over the
//! session io-msgraph's binding builds, the one the unified commands use.

use anyhow::Result;
use clap::Subcommand;
use pimalaya_cli::printer::Printer;

use crate::{
    client::{Client, endpoint, opened},
    error::refusal::{self, Reader},
    msgraph::{
        attachments::cli::MsgraphAttachmentsCommand, mail_folders::cli::MsgraphMailFoldersCommand,
        messages::cli::MsgraphMessagesCommand, profile::cli::MsgraphProfileCommand,
        raw::MsgraphRaw, request::MsgraphRequestCommand,
    },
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
    pub fn execute(self, printer: &mut impl Printer, client: &mut Client) -> Result<()> {
        let session = opened(endpoint!(client, Msgraph)?)?;
        let (account, app) = (&mut client.account, &mut client.app);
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
