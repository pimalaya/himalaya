//! # Microsoft Graph mail folder rename
//!
//! The `msgraph mail-folders rename` command, patching a folder's display
//! name.

use anyhow::Result;
use clap::Parser;
use io_msgraph::v1::{client::MsgraphRun, rest::users::mail_folders::MsgraphMailFolder};
use pimalaya_cli::printer::Printer;

use crate::{msgraph::client::MsgraphClient, receipt::IdReceipt};

/// Rename a Microsoft Graph mail folder (`PATCH /me/mailFolders/{id}`).
#[derive(Debug, Parser)]
pub struct MsgraphMailFolderRenameCommand {
    /// The id of the mail folder to rename.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The new display name of the mail folder.
    #[arg(value_name = "NAME")]
    pub name: String,
}

impl MsgraphMailFolderRenameCommand {
    /// Patches the display name of the folder.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        let folder = MsgraphMailFolder {
            display_name: self.name.clone(),
            ..Default::default()
        };
        client
            .app
            .msgraph_mail_folder_update(&mut client.session, &self.id, &folder)?;

        printer.out(IdReceipt {
            id: self.id,
            done: "Microsoft Graph mail folder successfully renamed",
        })
    }
}
