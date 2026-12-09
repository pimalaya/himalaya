//! # Microsoft Graph message update
//!
//! The `msgraph messages update` command, patching the mutable fields of
//! a message.

use anyhow::Result;
use clap::{ArgGroup, Parser, ValueEnum};
use io_msgraph::v1::{
    client::MsgraphRun,
    field::MsgraphField,
    rest::users::messages::{MsgraphImportance, MsgraphMessage},
};
use pimalaya_cli::printer::Printer;

use crate::{msgraph::client::MsgraphClient, receipt::IdReceipt};

/// Update a Microsoft Graph message (`PATCH /me/messages/{id}`): mark
/// read/unread, set importance or replace categories.
#[derive(Debug, Parser)]
#[command(group(
    ArgGroup::new("change")
        .required(true)
        .multiple(true)
        .args(["read", "unread", "importance", "categories", "no_categories"])
))]
pub struct MsgraphMessageUpdateCommand {
    /// The id of the message to update.
    #[arg(value_name = "ID")]
    pub id: String,
    /// Mark the message as read.
    #[arg(long, conflicts_with = "unread")]
    pub read: bool,
    /// Mark the message as unread.
    #[arg(long)]
    pub unread: bool,
    /// Set the message importance.
    #[arg(long, value_enum, value_name = "LEVEL")]
    pub importance: Option<ImportanceArg>,
    /// Category to set on the message. Can be repeated; replaces the
    /// existing categories.
    #[arg(long = "category", value_name = "NAME")]
    pub categories: Vec<String>,
    /// Remove every category from the message.
    #[arg(long, conflicts_with = "categories")]
    pub no_categories: bool,
}

impl MsgraphMessageUpdateCommand {
    /// Applies the patches to the message.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        let mut patch = MsgraphMessage::default();

        if self.read {
            patch.is_read = Some(true);
        }

        if self.unread {
            patch.is_read = Some(false);
        }

        if let Some(importance) = self.importance {
            patch.importance = Some(importance.into());
        }

        if self.no_categories || !self.categories.is_empty() {
            patch.categories = MsgraphField::Set(self.categories);
        }

        let message = client
            .app
            .msgraph_message_update(&mut client.session, &self.id, &patch)?
            .response;

        printer.out(IdReceipt {
            id: message.id,
            done: "Microsoft Graph message successfully updated",
        })
    }
}

/// How important a message is.
#[derive(Clone, Copy, Debug, ValueEnum)]
#[clap(rename_all = "kebab-case")]
pub enum ImportanceArg {
    /// Below the ordinary.
    Low,
    /// Ordinary.
    Normal,
    /// Above the ordinary.
    High,
}

impl From<ImportanceArg> for MsgraphImportance {
    fn from(arg: ImportanceArg) -> Self {
        match arg {
            ImportanceArg::Low => MsgraphImportance::Low,
            ImportanceArg::Normal => MsgraphImportance::Normal,
            ImportanceArg::High => MsgraphImportance::High,
        }
    }
}
