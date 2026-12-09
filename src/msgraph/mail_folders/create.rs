//! # Microsoft Graph mail folder create
//!
//! The `msgraph mail-folders create` command, creating a folder under the
//! mailbox root.

use anyhow::Result;
use clap::Parser;
use io_msgraph::v1::{client::MsgraphRun, rest::users::mail_folders::MsgraphMailFolder};
use pimalaya_cli::printer::Printer;

use crate::{msgraph::client::MsgraphClient, receipt::IdReceipt};

/// Create a Microsoft Graph mail folder under the mailbox root (`POST
/// /me/mailFolders`).
#[derive(Debug, Parser)]
pub struct MsgraphMailFolderCreateCommand {
    /// The display name of the mail folder to create.
    #[arg(value_name = "NAME")]
    pub name: String,
}

impl MsgraphMailFolderCreateCommand {
    /// Creates the folder and reports its new id.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        let folder = MsgraphMailFolder {
            display_name: self.name.clone(),
            ..Default::default()
        };
        let folder = client
            .app
            .msgraph_mail_folder_create(&mut client.session, &folder)?
            .response;

        printer.out(IdReceipt {
            id: folder.id,
            done: "Microsoft Graph mail folder successfully created",
        })
    }
}
