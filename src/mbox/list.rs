//! # mbox list
//!
//! The `mbox list` command, listing the mbox files of the account.

use std::{fmt, path::PathBuf};

use anyhow::Result;
use clap::Parser;
use io_mbox::{client::MboxRun, mbox::Mbox};
use pimalaya_cli::{listing::Listing, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{account::context::Account, mbox::client::MboxClient, unified::backend::Backend};

/// List mbox files.
///
/// Walks the account root and lists every mbox found, with its name and
/// filesystem path, plus the spool as `INBOX` when one is configured.
#[derive(Debug, Parser)]
pub struct MboxMailboxListCommand;

impl MboxMailboxListCommand {
    /// Lists the mbox files and prints them.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        client: &mut MboxClient,
    ) -> Result<()> {
        client.check_root()?;
        let mboxes = client.app.mbox_list_readable(&client.session)?;

        printer.out(MboxListOutput {
            account: account.name().to_string(),
            rows: mboxes.into_iter().map(From::from).collect(),
        })
    }
}

/// The `mbox list` output, the mbox files of the account.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MboxListOutput {
    /// The name of the account listed.
    #[serde(skip)]
    pub account: String,
    /// The mbox files found.
    #[serde(rename = "mboxes")]
    pub rows: Vec<MboxRow>,
}

impl fmt::Display for MboxListOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, Some(Backend::Mbox.as_str()));

        for mbox in &self.rows {
            let path = mbox.path.display().to_string();
            listing
                .items
                .push([sanitize::text(&mbox.name), sanitize::text(&path)]);
        }

        write!(f, "{listing}")
    }
}

/// One mbox file of the list.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MboxRow {
    /// The mbox name, relative to the account root.
    pub name: String,
    /// Its filesystem path.
    pub path: PathBuf,
}

impl From<Mbox> for MboxRow {
    fn from(mbox: Mbox) -> Self {
        Self {
            name: mbox.name.to_string(),
            path: PathBuf::from(mbox.path.as_str()),
        }
    }
}
