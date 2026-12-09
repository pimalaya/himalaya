//! # Maildir message add
//!
//! The `maildir message add` command, delivering a raw message into a
//! Maildir.

use std::{fmt, path::PathBuf};

use anyhow::{Result, bail};
use clap::Parser;
use io_maildir::{client::MaildirRun, entry::MaildirUnique, flag::MaildirFlags};
use pimalaya_cli::printer::Printer;
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    maildir::{
        arg::{MaildirPathFlag, MaildirSubdirArg},
        client::MaildirClient,
        flag::arg::FlagArg,
    },
    unified::message::arg::MessageArg,
};

/// Store a message into a Maildir folder.
///
/// The message comes from a file path, an inline string or piped standard
/// input, and lands under the chosen subdirectory, `new` by default.
#[derive(Debug, Parser)]
pub struct MaildirMessageAddCommand {
    #[command(flatten)]
    pub maildir: MaildirPathFlag,
    /// The subdirectory of the Maildir
    #[arg(long, short, value_name = "DIR", value_enum)]
    #[arg(default_value = "new")]
    pub subdir: MaildirSubdirArg,
    /// The flags to add to the message, which only `cur` keeps: they are
    /// refused with `--subdir new`.
    #[arg(long = "flag", short)]
    pub flags: Vec<FlagArg>,
    #[command(flatten)]
    pub message: MessageArg,
}

impl MaildirMessageAddCommand {
    /// Delivers the raw message into the Maildir.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MaildirClient) -> Result<()> {
        if !self.flags.is_empty() && matches!(self.subdir, MaildirSubdirArg::New) {
            bail!("A message added to `new` carries no flags; pass `--subdir cur` to keep them");
        }

        let maildir = client.resolve_maildir(&self.maildir.inner)?;
        let msg = self.message.parse()?;
        let flags = MaildirFlags::from_iter(self.flags.into_iter().map(Into::into));

        let (session, unique) = (&client.session, MaildirUnique::draw());
        let subdir = self.subdir.into();
        let stored = client
            .app
            .maildir_entry_store(session, &maildir, subdir, &flags, msg, unique)?;
        let id = stored.id;
        let path = stored.path;
        let path = PathBuf::from(path.into_string());

        printer.out(MaildirMessageAddOutput { id, path })
    }
}

/// Output of a Maildir message added: its id and file path.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MaildirMessageAddOutput {
    /// The id the Maildir gave the message.
    id: String,
    /// The path of the file holding it.
    path: PathBuf,
}

impl fmt::Display for MaildirMessageAddOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = &self.id;
        let path = self.path.display();
        writeln!(f, "Message `{id}` successfully added to {path}")
    }
}
