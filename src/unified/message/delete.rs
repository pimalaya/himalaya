//! # Message delete
//!
//! The `message delete` command, trashing messages or, once they are in
//! the trash, removing them, and its receipt.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pim::{
    capability::PimCapability,
    mail::message::{PimDeletion, PimMessageDeleteParams},
    run::PimRun,
};
use io_pim_backends::BackendKind;
use pimalaya_cli::printer::Printer;
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    error::{
        item::{ItemError, partial_when, write_item_errors},
        pim::sorted_errors,
    },
    session::Session,
    unified::{
        capability,
        flag::arg::MessageIdsArg,
        mailbox::arg::MailboxArg,
        run::{MESSAGE_DELETE, unified},
    },
};

/// Delete messages, trash first.
///
/// The messages are moved to the trash, or removed for good when they are
/// already there. The trash comes from `mailbox.alias.trash` when set, and
/// from the backend's trash role otherwise.
///
/// On an IMAP server without UIDPLUS, removing from the trash only flags
/// the messages `\Deleted`, and a later expunge reclaims them.
///
/// An id the mailbox does not hold is an entry of `errors`, the other
/// messages still acted on; the command then exits 3.
#[derive(Debug, Parser)]
pub struct MessageDeleteCommand {
    #[command(flatten)]
    pub mailbox: MailboxArg,
    #[command(flatten)]
    pub message_ids: MessageIdsArg,
}

impl MessageDeleteCommand {
    /// Moves the messages of a mailbox, its alias resolved, to the trash,
    /// or removes them when already there.
    ///
    /// The trash is `mailbox.alias.trash`, else the one the backend marks.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let capabilities = [PimCapability::MessageTrash];
        unified(session, &capabilities, false, |opened| {
            opened.reach(&capabilities)?;

            let account = &opened.account;
            let mailbox = self.mailbox.resolve(account);
            let ids = self.message_ids.ids();
            let trash = account.mailbox_alias.get("trash").cloned();
            let params = PimMessageDeleteParams {
                mailbox: &mailbox,
                ids: &ids,
                trash: trash.as_deref(),
            };

            let kind = opened.served(MESSAGE_DELETE);

            let deleted = opened.run(MESSAGE_DELETE, |app, backends| {
                app.message_delete(backends, &params)
            })?;
            let Some(deleted) = deleted else {
                let backend = match kind {
                    Some(backend) => format!(" over {backend}"),
                    None => String::new(),
                };
                return Err(capability::missing(format!(
                    "Account `{}` cannot `{}`{backend}: no mailbox is marked as the trash; set \
                    `mailbox.alias.trash`",
                    opened.account.name(),
                    PimCapability::MessageTrash,
                )));
            };

            let action = match deleted.deletion {
                PimDeletion::Trashed => DeleteAction::MovedToTrash,
                PimDeletion::Removed => DeleteAction::Deleted,
                PimDeletion::Flagged => DeleteAction::Flagged,
            };
            let errors = sorted_errors(deleted.errors, &ids);
            let failed = |id: &&&str| errors.iter().any(|err| err.id.as_deref() == Some(**id));
            let done = ids.iter().filter(|id| !failed(id)).map(ToString::to_string);

            let output = DeleteOutput {
                action,
                count: deleted.count,
                ids: done.collect(),
                queued: kind == Some(BackendKind::Pimdir),
                errors,
            };
            printer.out(&output)?;
            partial_when(&output.errors)
        })
    }
}

/// The `message delete` output: what was done, and to how many messages.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MessageDeleteOutput")]
pub struct DeleteOutput {
    /// What became of the messages.
    pub action: DeleteAction,
    /// How many messages were acted on.
    pub count: usize,
    /// The ids of the messages acted on, as given and in that order, those
    /// of `errors` left out.
    pub ids: Vec<String>,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// The error of each message not acted on, in the order given.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for DeleteOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.count;
        match (&self.action, self.queued) {
            (DeleteAction::MovedToTrash, true) => {
                writeln!(f, "Queued the move of {count} message(s) to the trash")
            }
            (DeleteAction::Deleted, true) => {
                writeln!(
                    f,
                    "Queued the deletion of {count} message(s) from the trash"
                )
            }
            (DeleteAction::MovedToTrash, false) => {
                writeln!(f, "Successfully moved {count} message(s) to the trash")
            }
            (DeleteAction::Deleted, false) => {
                writeln!(f, "Successfully deleted {count} message(s) from the trash")
            }
            (DeleteAction::Flagged, _) if count == 0 => {
                writeln!(f, "Flagged no message as deleted")
            }
            (DeleteAction::Flagged, _) => writeln!(
                f,
                "Flagged {count} message(s) as deleted; run an expunge on the trash to remove them",
            ),
        }?;

        write_item_errors(f, &self.errors)
    }
}

/// What `message delete` did to the messages it was given.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DeleteAction {
    /// They were moved to the trash.
    MovedToTrash,
    /// They were in the trash and were removed for good.
    Deleted,
    /// They were in the trash and were flagged `\Deleted`, an expunge
    /// still owing.
    Flagged,
}
