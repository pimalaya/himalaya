//! # Maildir list
//!
//! The `maildir list` command, listing the Maildirs under the store
//! root.

use std::{fmt, path::PathBuf};

use anyhow::Result;
use clap::Parser;
use io_free::run::Run;
use io_maildir::maildir::{list::maildir_list, resolve::maildir_root_check};
use io_pim_backends::BackendKind;
use log::warn;
use pimalaya_cli::{listing::Listing, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{account::Account, maildir::raw::MaildirRaw};

/// List Maildir folders.
///
/// Scans the account root and lists every folder found, with its name
/// and filesystem path.
#[derive(Debug, Parser)]
pub struct MaildirMailboxListCommand;

impl MaildirMailboxListCommand {
    /// Lists the Maildirs under the store root and prints them.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        raw: &mut MaildirRaw,
    ) -> Result<()> {
        let store = &raw.pim.store;
        raw.app.run(|io| maildir_root_check(io, store))?;
        let listing = raw.app.run(|io| maildir_list(io, store))?;

        for folder in &listing.unreadable {
            let error = folder.error.to_string();
            warn!("skipped unreadable folder: {}", sanitize::text(&error));
        }

        let table = MaildirListOutput {
            account: account.name().to_string(),
            rows: listing
                .maildirs
                .into_iter()
                .map(|maildir| MaildirRow {
                    id: maildir.path().to_string(),
                    name: raw.name(&maildir),
                    path: PathBuf::from(maildir.path().as_str()),
                })
                .collect(),
        };

        printer.out(table)
    }
}

/// The `maildir list` output, the Maildirs of the store.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MaildirListOutput {
    /// The name of the account listed.
    #[serde(skip)]
    pub account: String,
    /// The Maildirs found under the store root.
    #[serde(rename = "maildirs")]
    pub rows: Vec<MaildirRow>,
}

impl fmt::Display for MaildirListOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, Some(BackendKind::Maildir.name()));

        for maildir in &self.rows {
            let path = maildir.path.display().to_string();
            listing
                .items
                .push([sanitize::text(&maildir.name), sanitize::text(&path)]);
        }

        write!(f, "{listing}")
    }
}

/// One Maildir of the list.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MaildirRow {
    /// Its id, the one the unified `mailbox` commands print and take.
    pub id: String,
    /// The Maildir name, relative to the store root.
    pub name: String,
    /// Its filesystem path.
    pub path: PathBuf,
}
