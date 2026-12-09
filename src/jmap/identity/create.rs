//! # JMAP identity create
//!
//! The `jmap identity create` command, the create half of RFC 8621
//! `Identity/set`.

use anyhow::{Result, anyhow};
use clap::Parser;
use io_jmap::{
    client::JmapRun,
    rfc8621::identity::set::{JmapIdentityCreate, JmapIdentitySetArgs},
};
use pimalaya_cli::printer::Printer;

use crate::{
    jmap::{
        client::JmapClient,
        error::{format_set_error, set_error},
    },
    receipt::IdReceipt,
};

/// Create a JMAP sender identity (Identity/set).
#[derive(Debug, Parser)]
pub struct JmapIdentityCreateCommand {
    /// Display name for the sender.
    pub name: String,
    /// Email address for the sender.
    pub email: String,
    /// Plaintext signature to append to outgoing emails.
    #[arg(long)]
    pub text_signature: Option<String>,
    /// HTML signature to append to outgoing emails.
    #[arg(long)]
    pub html_signature: Option<String>,
}

impl JmapIdentityCreateCommand {
    /// Creates the identity and reports its new id.
    pub fn execute(self, printer: &mut impl Printer, client: &mut JmapClient) -> Result<()> {
        let identity = JmapIdentityCreate {
            name: self.name.clone(),
            email: self.email.clone(),
            reply_to: None,
            bcc: None,
            text_signature: self.text_signature,
            html_signature: self.html_signature,
        };

        let create_id = "new";

        let mut args = JmapIdentitySetArgs::default();
        args.create(create_id, identity);

        let output = client.app.jmap_identity_set(&mut client.state, args)?;

        if let Some(err) = output.not_created.get(create_id) {
            let mut msg = format!("Create identity for `{}` error", self.email);
            msg.push_str(&format_set_error(err));
            return Err(set_error(msg, err));
        }

        let id = output
            .created
            .get(create_id)
            .map(|identity| identity.id.clone())
            .ok_or_else(|| anyhow!("JMAP identity created without an id"))?;

        printer.out(IdReceipt {
            id,
            done: "JMAP identity successfully created",
        })
    }
}
