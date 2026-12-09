//! # IMAP search
//!
//! The `imap search` command, RFC 3501 `SEARCH`.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use io_imap::{
    client::ImapRun,
    rfc3501::{search::ImapMessageSearchOptions, select::ImapMailboxSelectOptions},
    types::{
        core::{AString, Vec1},
        datetime::NaiveDate,
        search::SearchKey,
    },
};
use pimalaya_cli::{listing::Listing, printer::Printer};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    account::context::Account,
    imap::{
        client::ImapClient,
        mailbox::arg::{MailboxNameOptionalFlag, MailboxNoSelectFlag},
        outcome,
        utils::output_data,
    },
    unified::backend::Backend,
};

/// Search messages (SEARCH, RFC 3501).
///
/// Returns the UIDs of the matching messages, or their message numbers
/// with `--seq`. Each criteria flag is one IMAP search key and several
/// are ANDed, so with none every message matches.
#[derive(Debug, Parser)]
pub struct ImapEnvelopeSearchCommand {
    #[command(flatten)]
    pub mailbox_name: MailboxNameOptionalFlag,
    #[command(flatten)]
    pub mailbox_no_select: MailboxNoSelectFlag,
    #[command(flatten)]
    pub criteria: SearchCriteriaArgs,
    /// Use sequence numbers instead of UIDs.
    #[arg(long)]
    pub seq: bool,
}

impl ImapEnvelopeSearchCommand {
    /// Selects the mailbox unless told not to, then searches it.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        client: &mut ImapClient,
    ) -> Result<()> {
        let selected = (!self.mailbox_no_select.inner).then(|| self.mailbox_name.inner.clone());
        let mailbox = self.mailbox_name.inner.try_into()?;

        let result = (|| -> Result<_> {
            if !self.mailbox_no_select.inner {
                client.app.imap_mailbox_select(
                    &mut client.session,
                    mailbox,
                    ImapMailboxSelectOptions::default(),
                )?;
            }

            let criteria = self.criteria.into_criteria()?;
            let ids = client.app.imap_message_search(
                &mut client.session,
                criteria,
                ImapMessageSearchOptions { uid: !self.seq },
            )?;
            let ids = output_data("SEARCH", ids);

            Ok(ImapSearchOutput {
                account: account.name().to_string(),
                mailbox: selected,
                ids: ids.into_iter().map(|id| id.get()).collect(),
                uid_mode: !self.seq,
            })
        })();

        outcome::print(printer, result)
    }
}

/// The `SEARCH` criteria flags, each one IMAP search key, several ANDed
/// together and none resolving to `ALL`.
///
/// The keys not exposed here, `OR` and `NOT` among them, are
/// reachable through `imap raw`.
#[derive(Debug, Parser)]
pub struct SearchCriteriaArgs {
    /// Match messages whose header NAME contains TEXT.
    #[arg(long, value_names = ["NAME", "TEXT"], num_args = 2, action = clap::ArgAction::Append)]
    pub header: Vec<String>,
    /// Match messages whose From header contains TEXT.
    #[arg(long, value_name = "TEXT")]
    pub from: Option<String>,
    /// Match messages whose To header contains TEXT.
    #[arg(long, value_name = "TEXT")]
    pub to: Option<String>,
    /// Match messages whose Cc header contains TEXT.
    #[arg(long, value_name = "TEXT")]
    pub cc: Option<String>,
    /// Match messages whose Bcc header contains TEXT.
    #[arg(long, value_name = "TEXT")]
    pub bcc: Option<String>,
    /// Match messages whose Subject header contains TEXT.
    #[arg(long, value_name = "TEXT")]
    pub subject: Option<String>,
    /// Match messages whose body contains TEXT.
    #[arg(long, value_name = "TEXT")]
    pub body: Option<String>,
    /// Match messages whose headers or body contain TEXT.
    #[arg(long, value_name = "TEXT")]
    pub text: Option<String>,
    /// Match messages received before DATE (YYYY-MM-DD).
    #[arg(long, value_name = "DATE", value_parser = date_parser)]
    pub before: Option<NaiveDate>,
    /// Match messages received since DATE (YYYY-MM-DD).
    #[arg(long, value_name = "DATE", value_parser = date_parser)]
    pub since: Option<NaiveDate>,
    /// Match messages received on DATE (YYYY-MM-DD).
    #[arg(long, value_name = "DATE", value_parser = date_parser)]
    pub on: Option<NaiveDate>,
    /// Match messages larger than BYTES.
    #[arg(long, value_name = "BYTES")]
    pub larger: Option<u32>,
    /// Match messages smaller than BYTES.
    #[arg(long, value_name = "BYTES")]
    pub smaller: Option<u32>,
    /// Match \Seen messages.
    #[arg(long)]
    pub seen: bool,
    /// Match messages without the \Seen flag.
    #[arg(long)]
    pub unseen: bool,
    /// Match \Flagged messages.
    #[arg(long)]
    pub flagged: bool,
    /// Match messages without the \Flagged flag.
    #[arg(long)]
    pub unflagged: bool,
    /// Match \Answered messages.
    #[arg(long)]
    pub answered: bool,
    /// Match messages without the \Answered flag.
    #[arg(long)]
    pub unanswered: bool,
    /// Match \Deleted messages.
    #[arg(long)]
    pub deleted: bool,
    /// Match messages without the \Deleted flag.
    #[arg(long)]
    pub undeleted: bool,
    /// Match \Draft messages.
    #[arg(long)]
    pub draft: bool,
    /// Match messages without the \Draft flag.
    #[arg(long)]
    pub undraft: bool,
    /// Match \Recent messages that are also unseen (NEW).
    #[arg(long)]
    pub new: bool,
    /// Match messages without the \Recent flag (OLD).
    #[arg(long)]
    pub old: bool,
    /// Match \Recent messages.
    #[arg(long)]
    pub recent: bool,
}

impl SearchCriteriaArgs {
    /// Folds every set flag into an IMAP search key, or into a single
    /// `ALL` when none is set.
    pub fn into_criteria(self) -> Result<Vec1<SearchKey<'static>>> {
        let mut keys: Vec<SearchKey<'static>> = Vec::new();

        if let Some(text) = self.from {
            keys.push(SearchKey::From(AString::try_from(text)?));
        }
        if let Some(text) = self.to {
            keys.push(SearchKey::To(AString::try_from(text)?));
        }
        if let Some(text) = self.cc {
            keys.push(SearchKey::Cc(AString::try_from(text)?));
        }
        if let Some(text) = self.bcc {
            keys.push(SearchKey::Bcc(AString::try_from(text)?));
        }
        if let Some(text) = self.subject {
            keys.push(SearchKey::Subject(AString::try_from(text)?));
        }
        if let Some(text) = self.body {
            keys.push(SearchKey::Body(AString::try_from(text)?));
        }
        if let Some(text) = self.text {
            keys.push(SearchKey::Text(AString::try_from(text)?));
        }

        for [name, value] in self.header.as_chunks::<2>().0 {
            keys.push(SearchKey::Header(
                AString::try_from(name.clone())?,
                AString::try_from(value.clone())?,
            ));
        }

        if let Some(date) = self.before {
            keys.push(SearchKey::Before(date));
        }
        if let Some(date) = self.since {
            keys.push(SearchKey::Since(date));
        }
        if let Some(date) = self.on {
            keys.push(SearchKey::On(date));
        }

        if let Some(size) = self.larger {
            keys.push(SearchKey::Larger(size));
        }
        if let Some(size) = self.smaller {
            keys.push(SearchKey::Smaller(size));
        }

        if self.seen {
            keys.push(SearchKey::Seen);
        }
        if self.unseen {
            keys.push(SearchKey::Unseen);
        }
        if self.flagged {
            keys.push(SearchKey::Flagged);
        }
        if self.unflagged {
            keys.push(SearchKey::Unflagged);
        }
        if self.answered {
            keys.push(SearchKey::Answered);
        }
        if self.unanswered {
            keys.push(SearchKey::Unanswered);
        }
        if self.deleted {
            keys.push(SearchKey::Deleted);
        }
        if self.undeleted {
            keys.push(SearchKey::Undeleted);
        }
        if self.draft {
            keys.push(SearchKey::Draft);
        }
        if self.undraft {
            keys.push(SearchKey::Undraft);
        }
        if self.new {
            keys.push(SearchKey::New);
        }
        if self.old {
            keys.push(SearchKey::Old);
        }
        if self.recent {
            keys.push(SearchKey::Recent);
        }

        if keys.is_empty() {
            keys.push(SearchKey::All);
        }

        Ok(Vec1::unvalidated(keys))
    }
}

/// Parses a `YYYY-MM-DD` search date.
fn date_parser(s: &str) -> Result<NaiveDate, String> {
    let date = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .map_err(|_| format!("expected a YYYY-MM-DD date, got `{s}`"))?;

    NaiveDate::try_from(date).map_err(|e| format!("invalid date `{s}`: {e}"))
}

/// The `imap search` output, the message ids found.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImapSearchOutput {
    /// The name of the account listed.
    #[serde(skip)]
    account: String,
    /// The mailbox selected, `None` under `--no-select`.
    #[serde(skip)]
    mailbox: Option<String>,
    uid_mode: bool,
    ids: Vec<u32>,
}

impl fmt::Display for ImapSearchOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, Some(Backend::Imap.as_str()));

        if let Some(mailbox) = &self.mailbox {
            listing.head("Mailbox", mailbox);
        }

        for id in &self.ids {
            listing.items.push([id]);
        }

        write!(f, "{listing}")
    }
}
