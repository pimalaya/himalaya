//! # SMTP command
//!
//! The `smtp` command, dispatching onto its subcommands over the session
//! the binding opens, which keeps the server's EHLO capabilities.

use anyhow::Result;
use clap::Subcommand;
use io_smtp::client::SmtpSession;
use pimalaya_cli::printer::Printer;

use crate::{
    app::App,
    client::{Client, endpoint, opened},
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

/// The SMTP session a subcommand speaks on: the binding's, and the App it
/// runs on.
pub struct SmtpRaw<'a> {
    /// The catalogue the session runs on.
    pub app: &'a mut App<'static>,
    /// The session the binding opened.
    pub session: &'a mut SmtpSession,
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
    pub fn execute(self, printer: &mut impl Printer, client: &mut Client) -> Result<()> {
        let session = opened(endpoint!(client, Smtp)?)?;
        let app = &mut client.app;
        let client = &mut SmtpRaw { app, session };

        match self {
            Self::Send(cmd) => cmd.execute(printer, client),

            Self::Raw(cmd) => cmd.execute(printer, client),
        }
    }
}
