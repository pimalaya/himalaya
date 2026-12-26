//! # Mailbox delete
//!
//! The `mailbox delete` command, deleting one mailbox and the messages it
//! holds.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pim::{capability::PimCapability, mail::mailbox::PimMailboxDeleteParams, run::PimRun};
use io_pim_backends::BackendKind;
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{session::Session, unified::run::unified};

/// Delete a mailbox and the messages it holds.
///
/// The mailbox is named explicitly, with no default, deletion being
/// destructive. What happens to a message the mailbox shares with another,
/// and to the mailboxes it holds, depends on the backend, as the footer
/// below says.
#[derive(Debug, Parser)]
pub struct MailboxDeleteCommand {
    /// The mailbox to delete, by name, alias, role or id.
    #[arg(value_name = "MAILBOX")]
    pub mailbox: String,
}

impl MailboxDeleteCommand {
    /// Deletes the mailbox, its alias resolved.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let capabilities = [PimCapability::MailboxDelete];
        unified(session, &capabilities, false, |opened| {
            opened.reach(&capabilities)?;

            let mailbox = opened.account.resolve_mailbox(&self.mailbox).to_string();
            let params = PimMailboxDeleteParams { mailbox: &mailbox };
            let kind = opened.served(&[PimCapability::MailboxDelete]);
            let deleted = opened.run(&[PimCapability::MailboxDelete], |app, backends| {
                app.mailbox_delete(backends, &params)
            })?;

            printer.out(MailboxDeleteOutput {
                id: deleted.id,
                queued: kind == Some(BackendKind::Pimdir),
            })
        })
    }
}

/// The `mailbox delete` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxDeleteOutput {
    /// The id of the mailbox deleted.
    pub id: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxDeleteOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = sanitize::text(&self.id);
        if self.queued {
            return writeln!(f, "Deletion of mailbox `{id}` queued");
        }
        writeln!(f, "Successfully deleted mailbox `{id}`")
    }
}
