//! # Gmail label update
//!
//! The `gmail labels update` command, `users.labels.patch`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::{client::GmailRun, rest::labels::GmailLabel};
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Rename a Gmail label (users.labels.patch).
///
/// Only the name is sent, so the label keeps its colour and visibility.
#[derive(Debug, Parser)]
pub struct GmailLabelUpdateCommand {
    /// Identifier of the label to update.
    #[arg(value_name = "ID")]
    pub id: String,
    /// New display name to set on the label.
    #[arg(value_name = "NAME")]
    pub name: String,
}

impl GmailLabelUpdateCommand {
    /// Renames the label.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let label = self.patch();
        client.app.gmail_label_patch(&mut client.session, &label)?;

        printer.out(IdReceipt {
            id: self.id,
            done: "Gmail label successfully updated",
        })
    }

    /// The patch of the rename: the id and the new name alone, so that
    /// Gmail keeps what a `labels.update` would clear.
    fn patch(&self) -> GmailLabel {
        GmailLabel {
            id: self.id.clone(),
            name: self.name.clone(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::gmail::labels::update::GmailLabelUpdateCommand;

    /// A rename patches the name alone, keeping the colour and visibility a
    /// `labels.update` would clear.
    #[test]
    fn a_rename_patches_the_name_alone() {
        let command = GmailLabelUpdateCommand {
            id: String::from("Label_1"),
            name: String::from("Renamed"),
        };
        let patch = serde_json::to_value(command.patch()).unwrap();

        assert_eq!(patch, json!({"id": "Label_1", "name": "Renamed"}));
    }
}
