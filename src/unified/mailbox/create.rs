//! # Mailbox create
//!
//! The `mailbox create` command, creating one mailbox at the top of the
//! account or under another.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pim::{capability::PimCapability, mail::mailbox::PimMailboxCreateParams, run::PimRun};
use io_pim_backends::BackendKind;
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    session::Session,
    unified::{email::mailbox::validate_name, run::unified},
};

/// Create a mailbox.
///
/// The name is one level of the hierarchy: the mailbox is created at the
/// top of the account, or under the one `--parent` names. A backend
/// naming the hierarchy by path joins the two with its own delimiter.
#[derive(Debug, Parser)]
pub struct MailboxCreateCommand {
    /// The new mailbox's name, one level of the hierarchy.
    #[arg(value_name = "NAME")]
    pub name: String,
    /// The mailbox to create it under, by name, alias, role or id.
    #[arg(long, value_name = "MAILBOX")]
    pub parent: Option<String>,
}

impl MailboxCreateCommand {
    /// Creates the mailbox, its parent's alias resolved, once its name is
    /// valid.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let capabilities = [PimCapability::MailboxCreate];
        unified(session, &capabilities, false, |opened| {
            validate_name(&self.name)?;
            let parent = self.parent.as_deref();
            let parent = parent.map(|parent| opened.account.resolve_mailbox(parent).to_string());
            let params = PimMailboxCreateParams {
                name: &self.name,
                parent: parent.as_deref(),
            };
            let kind = opened.served(&capabilities);
            let created = opened.run(&capabilities, |app, backends| {
                app.mailbox_create(backends, &params)
            })?;

            printer.out(MailboxCreateOutput {
                id: created.id,
                name: created.name,
                queued: kind == Some(BackendKind::Pimdir),
            })
        })
    }
}

/// The `mailbox create` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxCreateOutput {
    /// The new mailbox's id, `null` when the backend queued the creation
    /// for its sync engine, the id arriving with the sync.
    pub id: Option<String>,
    /// Its full name, the parent's path joined where the backend names
    /// the hierarchy by path.
    pub name: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxCreateOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = sanitize::text(&self.name);
        match &self.id {
            _ if self.queued => writeln!(f, "Mailbox `{name}` queued for creation"),
            Some(id) => writeln!(
                f,
                "Successfully created mailbox `{name}` as `{}`",
                sanitize::text(id)
            ),
            None => writeln!(f, "Successfully created mailbox `{name}`"),
        }
    }
}
