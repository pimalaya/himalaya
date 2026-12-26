//! # pimdir count
//!
//! The `pimdir count` command, counting the account's messages a query
//! matches through the store's search index.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_pimdir::client::pim::PimdirPimSession;
use pimalaya_cli::printer::Printer;
use schemars::JsonSchema;
use serde::Serialize;

use crate::pimdir::index::{PimdirMailCoverage, count_mail, local_clock, parse_query};

/// Count the account's messages a query matches.
///
/// Takes the query `pimdir search` takes, and answers from the same
/// index, with what the count could not see.
#[derive(Debug, Parser)]
pub struct PimdirCountCommand {
    /// The query, its words joined by spaces.
    ///
    /// Options may come before, between or after its words. A word
    /// opening on `-`, such as a negated term, goes after `--`:
    /// `-- -from:alice`, or write `not from:alice`.
    #[arg(value_name = "QUERY", required = true)]
    pub query: Vec<String>,
}

impl PimdirCountCommand {
    /// Counts and prints the count.
    pub fn execute(self, printer: &mut impl Printer, pim: &mut PimdirPimSession) -> Result<()> {
        let query = parse_query(&self.query, printer.is_json())?;
        let (count, coverage) = count_mail(pim, query, &local_clock())?;
        printer.out(PimdirCountOutput { count, coverage })
    }
}

/// The `pimdir count` output.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PimdirCountOutput {
    /// How many messages the query matches.
    pub count: u64,
    /// What the count could not see.
    pub coverage: PimdirMailCoverage,
}

impl fmt::Display for PimdirCountOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{} message(s)", self.count)?;
        write!(f, "{}", self.coverage)
    }
}
