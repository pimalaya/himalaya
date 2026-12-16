//! # Attachment command
//!
//! The `attachment` command and its subcommands; it runs over the PIM
//! contract ([`crate::pim::attachment`]).

use anyhow::Result;
use clap::Subcommand;

use crate::unified::{
    attachment::{download::AttachmentDownloadCommand, list::AttachmentListCommand},
    capability,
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
}
