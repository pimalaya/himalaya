//! # JMAP mailbox create
//!
//! The `jmap mailbox create` command, the create half of RFC 8621
//! `Mailbox/set`.

use std::collections::BTreeMap;

use anyhow::{Result, anyhow};
use clap::Parser;
use io_jmap::{
    client::JmapRun,
    rfc8621::mailbox::set::{JmapMailboxCreate, JmapMailboxSetArgs},
};
use pimalaya_cli::printer::Printer;

use crate::{
    jmap::{
        client::JmapClient,
        error::{format_set_error, set_error},
    },
    receipt::IdReceipt,
};

/// Create a JMAP mailbox.
#[derive(Debug, Parser)]
pub struct JmapMailboxCreateCommand {
    /// The name of the new mailbox.
    #[arg(value_name = "NAME")]
    pub name: String,
    /// Attach the new mailbox to the parent mailbox matching the
    /// given identifier.
    #[arg(long, value_name = "ID")]
    pub parent_id: Option<String>,
    /// Should subscribe to the new mailbox.
    #[arg(long)]
    pub subscribe: bool,
}

impl JmapMailboxCreateCommand {
    /// Creates the mailbox and reports its new id.
    pub fn execute(self, printer: &mut impl Printer, client: &mut JmapClient) -> Result<()> {
        let new_mailbox = JmapMailboxCreate {
            name: Some(self.name.clone()),
            parent_id: self.parent_id,
            is_subscribed: if self.subscribe { Some(true) } else { None },
            ..Default::default()
        };

        let mut create = BTreeMap::new();
        create.insert(self.name.clone(), new_mailbox);

        let args = JmapMailboxSetArgs {
            create: Some(create),
            ..Default::default()
        };

        let output = client.app.jmap_mailbox_set(&mut client.state, args)?;

        if let Some(err) = output.not_created.get(&self.name) {
            let mut msg = format!("Create JMAP mailbox `{}` error", self.name);
            msg.push_str(&format_set_error(err));
            return Err(set_error(msg, err));
        }

        let id = output
            .created
            .get(&self.name)
            .and_then(|mailbox| mailbox.id.clone())
            .ok_or_else(|| anyhow!("JMAP mailbox created without an id"))?;

        printer.out(IdReceipt {
            id,
            done: "JMAP mailbox successfully created",
        })
    }
}
