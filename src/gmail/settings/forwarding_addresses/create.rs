//! # Gmail forwarding address create
//!
//! The `gmail settings forwarding-addresses create` command,
//! `users.settings.forwardingAddresses.create`.

use anyhow::Result;
use clap::Parser;
use io_gmail::v1::{
    client::GmailRun, rest::settings::forwarding_addresses::GmailForwardingAddress,
};
use pimalaya_cli::printer::Printer;

use crate::{gmail::client::GmailClient, receipt::IdReceipt};

/// Create a Gmail forwarding address
/// (users.settings.forwardingAddresses.create).
#[derive(Debug, Parser)]
pub struct GmailSettingsForwardingAddressCreateCommand {
    /// Email address of the forwarding address to create.
    #[arg(value_name = "EMAIL")]
    pub email: String,
}

impl GmailSettingsForwardingAddressCreateCommand {
    /// Registers the forwarding address and reports its status.
    pub fn execute(self, printer: &mut impl Printer, client: &mut GmailClient) -> Result<()> {
        let address = GmailForwardingAddress {
            forwarding_email: self.email.clone(),
            verification_status: None,
        };

        let created = client
            .app
            .gmail_forwarding_address_create(&mut client.session, &address)?;

        printer.out(IdReceipt {
            id: created.forwarding_email,
            done: "Gmail forwarding address successfully created",
        })
    }
}
