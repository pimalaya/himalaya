//! # Microsoft Graph mail folder copy
//!
//! The `msgraph mail-folders copy` command, copying a folder into
//! another.

use anyhow::Result;
use clap::Parser;
use io_msgraph::v1::client::MsgraphRun;
use pimalaya_cli::printer::Printer;

use crate::{msgraph::client::MsgraphClient, receipt::IdReceipt};

/// Copy a Microsoft Graph mail folder into another folder (`POST
/// /me/mailFolders/{id}/copy`).
#[derive(Debug, Parser)]
pub struct MsgraphMailFolderCopyCommand {
    /// The id of the folder to copy.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The destination folder id or well-known name.
    #[arg(value_name = "DESTINATION")]
    pub destination: String,
}

impl MsgraphMailFolderCopyCommand {
    /// Copies the folder into the destination one.
    pub fn execute(self, printer: &mut impl Printer, client: &mut MsgraphClient) -> Result<()> {
        let folder = client
            .app
            .msgraph_mail_folder_copy(&mut client.session, &self.id, &self.destination)?
            .response;

        printer.out(IdReceipt {
            id: folder.id,
            done: "Microsoft Graph mail folder copied to",
        })
    }
}
