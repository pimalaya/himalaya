//! # Gmail message import
//!
//! The `gmail messages import` command, `users.messages.import`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::{
    client::GmailRun,
    rest::messages::{GmailMessage, encode_raw, import::GmailMessageImportParams},
};
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt, unified::message::arg::MessageArg};

/// Import a Gmail message into the mailbox (users.messages.import).
#[derive(Debug, Parser)]
pub struct GmailMessageImportCommand {
    /// Label id to apply to the imported message. Can be repeated.
    #[arg(long = "label", value_name = "ID")]
    pub labels: Vec<String>,
    #[command(flatten)]
    pub message: MessageArg,
}

impl GmailMessageImportCommand {
    /// Imports the message, delivery rules and all.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let raw = self.message.parse()?;

        let message = GmailMessage {
            raw: Some(encode_raw(&raw)),
            label_ids: self.labels.clone(),
            ..Default::default()
        };

        let params = GmailMessageImportParams::default();
        let message = client
            .app
            .gmail_message_import(&mut client.session, &message, params)?;

        printer.out(IdReceipt {
            id: message.id,
            done: "Gmail message successfully imported",
        })
    }
}
