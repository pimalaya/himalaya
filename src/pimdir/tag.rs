//! # pimdir tag
//!
//! The `pimdir tag` command, adding or removing flags on every message of
//! the account a query matches, through the store's queue.

use std::fmt;

use anyhow::Result;
use clap::{ArgGroup, Parser};
use io_pim_backends::BackendKind;
use io_pimdir::client::pim::PimdirPimSession;
use pimalaya_cli::{listing::Listing, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    account::Account,
    pimdir::{
        flag::parse_flag,
        index::{PimdirMailCoverage, PimdirTagged, local_clock, parse_query, tag_mail},
    },
    unified::envelope::list::format_flags,
};

/// Add or remove flags on every message a query matches.
///
/// Takes the query `pimdir search` takes. Each mailbox holding a matched
/// message gets one flag change, queued for the sync engine to apply on
/// its next run, as `pimdir flag` queues one; every change is checked
/// against what the mailbox's source declares before the first is
/// queued, so a refusal queues nothing. A change is queued only where the
/// one source syncing the mailbox is known and the message's flags were
/// synced; the others are reported and left alone.
///
/// `read`, `flagged`, `answered` and `draft` name `\Seen`, `\Flagged`,
/// `\Answered` and `\Draft`, as `is:` does; any other flag is written as
/// `pimdir flag` takes it.
#[derive(Debug, Parser)]
#[command(group(ArgGroup::new("change").required(true).multiple(true).args(["add", "remove"])))]
pub struct PimdirTagCommand {
    /// Add this flag to every message; repeatable.
    #[arg(long, value_name = "FLAG")]
    pub add: Vec<String>,
    /// Remove this flag from every message; repeatable.
    #[arg(long, value_name = "FLAG")]
    pub remove: Vec<String>,
    /// Print what would be queued, and queue nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// The query, its words joined by spaces.
    ///
    /// Options may come before, between or after its words. A word
    /// opening on `-`, such as a negated term, goes after `--`:
    /// `-- -from:alice`, or write `not from:alice`.
    #[arg(value_name = "QUERY", required = true)]
    pub query: Vec<String>,
}

impl PimdirTagCommand {
    /// Plans the change, queues it unless dry, and prints each message.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        pim: &mut PimdirPimSession,
    ) -> Result<()> {
        let add = flags(&self.add)?;
        let remove = flags(&self.remove)?;
        let query = parse_query(&self.query, printer.is_json())?;

        let tag = tag_mail(pim, query, &add, &remove, self.dry_run, &local_clock())?;
        printer.out(PimdirTagOutput {
            account: account.name().to_string(),
            query: self.query.join(" "),
            tagged: tag.tagged,
            coverage: tag.coverage,
        })
    }
}

/// The flags of a tag, checked as `pimdir flag` does, the `is:` names
/// passing through for the index to map.
fn flags(values: &[String]) -> Result<Vec<String>> {
    values
        .iter()
        .map(|value| match value.as_str() {
            "read" | "flagged" | "answered" | "draft" => Ok(value.clone()),
            raw => Ok(parse_flag(raw)?.raw().to_string()),
        })
        .collect()
}

/// The `pimdir tag` output.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PimdirTagOutput {
    /// The name of the account tagged.
    #[serde(skip)]
    pub account: String,
    /// The query, its words joined by spaces.
    #[serde(skip)]
    pub query: String,
    /// One entry per mailbox holding each matched message.
    pub tagged: Vec<PimdirTagged>,
    /// What the query could not see: the tag reaches only what it found.
    pub coverage: PimdirMailCoverage,
}

impl fmt::Display for PimdirTagOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, Some(BackendKind::Pimdir.name()));
        listing.head("Query", &self.query);

        for tagged in &self.tagged {
            let flags = match &tagged.flags {
                Some(flags) => format_flags(&flags.iter().cloned().collect(), None),
                None => String::from("    "),
            };

            listing.items.push([
                sanitize::text(&tagged.id).into_owned(),
                flags,
                tagged.status.to_string(),
                sanitize::text(&tagged.mailbox).into_owned(),
                tagged.handle.clone().unwrap_or_default(),
                sanitize::text(tagged.subject.as_deref().unwrap_or_default()).into_owned(),
            ]);
        }

        self.coverage.note(&mut listing);

        write!(f, "{listing}")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{
        pimdir::index::{PimdirTagStatus, PimdirTagged},
        unified::email::flag::Flag,
    };

    /// A tagged placement prints its flags as every flag prints, `null`
    /// when they were never read, and a message without a subject `null`.
    #[test]
    fn a_tagged_placement_prints_shared_flags() {
        let tagged = PimdirTagged {
            id: String::from("7"),
            mailbox: String::from("imap/INBOX"),
            subject: None,
            flags: Some(vec![Flag::from_raw("\\Seen"), Flag::from_raw("act")]),
            status: PimdirTagStatus::Planned,
            row: None,
            handle: None,
        };

        let json = serde_json::to_value(&tagged).unwrap();
        let flags = json!([{"raw": "\\Seen", "iana": "seen"}, {"raw": "act", "iana": null}]);
        assert_eq!(json["flags"], flags);
        assert_eq!(json["subject"], serde_json::Value::Null);

        let unknown = PimdirTagged {
            flags: None,
            status: PimdirTagStatus::UnknownFlags,
            ..tagged
        };
        let json = serde_json::to_value(&unknown).unwrap();
        assert_eq!(json["flags"], serde_json::Value::Null);
    }
}
