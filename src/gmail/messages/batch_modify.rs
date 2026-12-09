//! # Gmail message batch modify
//!
//! The `gmail messages batch-modify` command,
//! `users.messages.batchModify`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::client::GmailRun;
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdsReceipt};

/// Modify the labels of several Gmail messages at once
/// (users.messages.batchModify).
#[derive(Debug, Parser)]
pub struct GmailMessageBatchModifyCommand {
    /// The ids of the messages to modify.
    #[arg(value_name = "ID", required = true)]
    pub ids: Vec<String>,
    /// Label id to add to every message. Can be repeated.
    #[arg(long = "add-label", value_name = "ID")]
    pub add: Vec<String>,
    /// Label id to remove from every message. Can be repeated.
    #[arg(long = "remove-label", value_name = "ID")]
    pub remove: Vec<String>,
}

impl GmailMessageBatchModifyCommand {
    /// Applies the label changes to every named message.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        client.app.gmail_message_batch_modify(
            &mut client.session,
            &self.ids,
            &self.add,
            &self.remove,
        )?;

        printer.out(IdsReceipt {
            ids: self.ids,
            done: "Gmail messages modified",
        })
    }
}
