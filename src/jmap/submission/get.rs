//! # JMAP submission get
//!
//! The `jmap submission get` command, RFC 8621 `EmailSubmission/get`.

use anyhow::Result;
use clap::Parser;
use pimalaya_cli::printer::Printer;

use crate::{
    account::Account,
    error::{code::ErrorCode, item::partial_when},
    jmap::{
        cli::JmapRaw,
        raw::{self, not_found_errors},
        submission::query::JmapSubmissionQueryOutput,
    },
};

/// Get JMAP email submissions by ID (EmailSubmission/get).
///
/// An id the server does not find is an entry of `errors`, coded
/// `submission-not-found`, and exits 3.
#[derive(Debug, Parser)]
pub struct JmapSubmissionGetCommand {
    /// Submission ID(s) to retrieve.
    #[arg(value_name = "ID", required = true)]
    pub ids: Vec<String>,
}

impl JmapSubmissionGetCommand {
    /// Fetches the submissions and lists them, then the error of each id
    /// not found.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        client: &mut JmapRaw<'_>,
    ) -> Result<()> {
        let output = raw::get(client, "EmailSubmission", Some(&self.ids))?;

        let submissions = JmapSubmissionQueryOutput {
            account: account.name().to_string(),
            page: None,
            submissions: output.list,
            rest: output.rest,
            next_page: None,
            errors: not_found_errors(output.not_found, ErrorCode::SubmissionNotFound),
        };

        printer.out(&submissions)?;
        partial_when(&submissions.errors)
    }
}
