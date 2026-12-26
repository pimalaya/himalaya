//! # Mailbox rename
//!
//! The `mailbox rename` command, giving one mailbox a new name under the
//! same parent.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pim::{capability::PimCapability, mail::mailbox::PimMailboxRenameParams, run::PimRun};
use io_pim_backends::BackendKind;
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    session::Session,
    unified::{email::mailbox::validate_name, run::unified},
};

/// Rename a mailbox, keeping its parent.
///
/// The new name is one level of the hierarchy: it replaces the last level
/// of the mailbox's name, the mailbox staying where it is with its
/// messages. On a backend naming mailboxes by path, the id changes with
/// the name.
#[derive(Debug, Parser)]
pub struct MailboxRenameCommand {
    /// The mailbox to rename, by name, alias, role or id.
    #[arg(value_name = "MAILBOX")]
    pub mailbox: String,
    /// Its new name, one level of the hierarchy.
    #[arg(value_name = "NAME")]
    pub name: String,
}

impl MailboxRenameCommand {
    /// Renames the last level of the mailbox, its alias resolved, once
    /// the new name is valid.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let capabilities = [PimCapability::MailboxRename];
        unified(session, &capabilities, false, |opened| {
            validate_name(&self.name)?;
            opened.reach(&capabilities)?;

            let mailbox = opened.account.resolve_mailbox(&self.mailbox).to_string();
            let params = PimMailboxRenameParams {
                mailbox: &mailbox,
                name: &self.name,
            };
            let kind = opened.served(&[PimCapability::MailboxRename]);
            let renamed = opened.run(&[PimCapability::MailboxRename], |app, backends| {
                app.mailbox_rename(backends, &params)
            })?;

            printer.out(MailboxRenameOutput {
                id: renamed.id,
                name: renamed.name,
                mailbox,
                queued: kind == Some(BackendKind::Pimdir),
            })
        })
    }
}

/// The `mailbox rename` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxRenameOutput {
    /// The mailbox's id once renamed, which a backend naming mailboxes by
    /// path changes, `null` when the backend queued the rename.
    pub id: Option<String>,
    /// Its new full name, the parent kept where the backend names the
    /// hierarchy by path.
    pub name: String,
    /// The mailbox as it was given, for the confirmation.
    #[serde(skip)]
    pub mailbox: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxRenameOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (mailbox, name) = (sanitize::text(&self.mailbox), sanitize::text(&self.name));
        if self.queued {
            return writeln!(f, "Rename of mailbox `{mailbox}` to `{name}` queued");
        }
        writeln!(f, "Successfully renamed mailbox `{mailbox}` to `{name}`")
    }
}
