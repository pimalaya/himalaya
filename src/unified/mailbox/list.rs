//! # Mailbox list
//!
//! The `mailbox list` command, listing the mailboxes of the active
//! account, the role aliases laid over them.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pim::{
    capability::PimCapability,
    mail::mailbox::{PimMailboxListParams, PimMailboxes},
    run::PimRun,
};
use io_pim_backends::BackendKind;
use pimalaya_cli::{listing::Listing, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    error::{
        item::{ItemError, partial_when},
        pim::item_errors,
    },
    session::Session,
    unified::{
        email::mailbox::{Mailbox, MailboxRole},
        run::unified,
    },
    utils::listing::counts,
};

/// List the mailboxes of the active account.
#[derive(Debug, Parser)]
pub struct MailboxListCommand {
    /// Print the unread and total counts before the name, as `3/120`.
    ///
    /// JMAP and Graph return the counts in the same response, but IMAP
    /// issues one extra `STATUS` per mailbox and Gmail one `labels.get` per
    /// label, which is slow on an account with many. Maildir does not
    /// implement counts at all.
    #[arg(long)]
    pub counts: bool,
}

impl MailboxListCommand {
    /// Lists the mailboxes of the account, the role aliases laid over
    /// them: a Maildir alias spelled several ways resolves to its path.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let capabilities = [PimCapability::MailboxList];
        unified(session, &capabilities, false, |opened| {
            opened.reach(&capabilities)?;
            let roles = opened.account.mailbox_alias.iter();
            let roles = roles.filter(|(key, _)| MailboxRole::known(key).is_some());
            let aliases = Vec::from_iter(roles.map(|(_, alias)| alias.clone()));
            let aliases = Vec::from_iter(aliases.iter().map(String::as_str));
            let params = PimMailboxListParams {
                counts: self.counts,
                aliases: &aliases,
            };

            let kind = opened.served(&capabilities);
            let mut listing = opened.run(&capabilities, |app, backends| {
                app.mailbox_list(backends, &params)
            })?;

            let account = &opened.account;
            let resolved = std::mem::take(&mut listing.aliases);
            let name = opened.account.name().to_string();
            let mut output = MailboxListOutput::new(name, self.counts, listing);
            account.apply_role_aliases(&mut output.mailboxes, |alias| {
                let found = resolved.iter().find(|(known, _)| known == alias);
                found.map(|(_, path)| path.clone())
            });

            output.backend = kind.map(BackendKind::name);
            printer.out(&output)?;
            partial_when(&output.errors)
        })
    }
}

/// The `mailbox list` output, the mailboxes of the account.
#[derive(Serialize, JsonSchema)]
pub struct MailboxListOutput {
    /// The name of the account listed.
    #[serde(skip)]
    pub account: String,
    /// The storage backend the account resolved to.
    #[serde(skip)]
    pub backend: Option<&'static str>,
    /// Whether the counts are printed.
    #[serde(skip)]
    pub counts: bool,
    /// The mailboxes, in the order the backend returned them.
    pub mailboxes: Vec<Mailbox>,
    /// The error of each mailbox the account could not read, in the
    /// order met.
    pub errors: Vec<ItemError>,
}

impl MailboxListOutput {
    /// The output of `listing`, each item error under Himalaya's code.
    pub(crate) fn new(account: String, counts: bool, listing: PimMailboxes) -> Self {
        let mailboxes = listing.mailboxes.into_iter().map(Mailbox::from);
        Self {
            account,
            backend: None,
            counts,
            mailboxes: mailboxes.collect(),
            errors: item_errors(listing.errors),
        }
    }
}

impl fmt::Display for MailboxListOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, self.backend);

        for mailbox in &self.mailboxes {
            let id = sanitize::text(&mailbox.id).into_owned();
            let role = mailbox.role.as_ref().map(ToString::to_string);
            let mut row = vec![id, role.unwrap_or_default()];
            if self.counts {
                row.push(counts(mailbox.unread, mailbox.total));
            }
            row.push(sanitize::text(&mailbox.name).into_owned());
            listing.items.push(row);
        }

        for error in &self.errors {
            listing.errors.push(error);
        }

        write!(f, "{listing}")
    }
}
