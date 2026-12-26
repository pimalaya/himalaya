//! # Attachment command
//!
//! The `attachment` command and its subcommands, reading a message and
//! listing its attachments or writing them.

use anyhow::Result;
use clap::Subcommand;
use io_pim::{capability::PimCapability, mail::message::PimMessageGetParams, run::PimRun};
use pimalaya_cli::printer::Printer;

use crate::{
    session::Session,
    unified::{
        attachment::{download::AttachmentDownloadCommand, list::AttachmentListCommand},
        capability,
        run::unified,
    },
};

/// Manage attachments using the unified API.
///
/// An attachment is a binary part of a message.
#[derive(Debug, Subcommand)]
pub enum AttachmentCommand {
    #[command(visible_alias = "ls", after_long_help = capability::help("attachment", "list"))]
    List(AttachmentListCommand),
    #[command(visible_alias = "dl", after_long_help = capability::help("attachment", "download"))]
    Download(AttachmentDownloadCommand),
}

impl AttachmentCommand {
    /// Refuses what the command line gets wrong and clap cannot see,
    /// before the client is built.
    pub fn check(&self) -> Result<()> {
        match self {
            Self::List(_) => Ok(()),
            Self::Download(cmd) => cmd.check(),
        }
    }

    /// Reads the message of the mailbox, its alias resolved, and lists
    /// its attachments or writes them.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        self.check()?;
        let capabilities = [PimCapability::AttachmentList];
        unified(session, &capabilities, false, |opened| {
            opened.reach(&capabilities)?;

            let (mailbox, id) = match &self {
                Self::List(cmd) => (&cmd.mailbox, &cmd.message_id),
                Self::Download(cmd) => (&cmd.mailbox, &cmd.message_id),
            };
            let mailbox = mailbox.resolve(&opened.account);
            let params = PimMessageGetParams {
                mailbox: &mailbox,
                id,
                seen: false,
            };
            let route = [PimCapability::MessageRead];
            let message = opened.run(&route, |app, backends| app.message_get(backends, &params));
            let raw = message?.raw;

            let (name, backend) = (opened.account.name(), opened.served(&route));
            match self {
                Self::List(cmd) => cmd.print(printer, name, backend, mailbox, &raw),
                Self::Download(cmd) => {
                    cmd.print(printer, &opened.account, name, backend, mailbox, &raw)
                }
            }
        })
    }
}
