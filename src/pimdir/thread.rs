//! # pimdir thread
//!
//! The `pimdir thread` command, listing the thread of one message through
//! the store's search index.

use std::{collections::HashMap, fmt};

use anyhow::Result;
use clap::Parser;
use io_pim_backends::BackendKind;
use io_pimdir::client::pim::PimdirPimSession;
use pimalaya_cli::{listing::Listing, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    account::Account,
    error::item::{ItemError, partial_when},
    pimdir::index::{PimdirListStyle, PimdirMailThread, mail_thread},
    unified::envelope::list::{format_flags, format_names},
};

/// List the thread of a message, oldest first.
///
/// The thread is read from the store's search index, which joins a reply
/// to its parent by `In-Reply-To`, else `References`, never by subject. A
/// message no thread holds is listed alone. The text lists each reply after
/// the earlier message its `In-Reply-To` names, its subject indented one
/// step further; JSON lists them flat. A message the store cannot read is an
/// entry of `errors`, the rest still listed; the command then exits 3.
#[derive(Debug, Parser)]
pub struct PimdirThreadCommand {
    /// The message id, as a listing prints it.
    #[arg(value_name = "ID")]
    pub id: String,
}

impl PimdirThreadCommand {
    /// Reads the thread and prints its messages.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        pim: &mut PimdirPimSession,
    ) -> Result<()> {
        let (thread, errors) = mail_thread(pim, &self.id)?;
        let output = PimdirThreadOutput {
            account: account.name().to_string(),
            style: PimdirListStyle::new(account),
            thread,
            errors,
        };

        printer.out(&output)?;
        partial_when(&output.errors)
    }
}

/// The `pimdir thread` output.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PimdirThreadOutput {
    /// The name of the account read.
    #[serde(skip)]
    pub account: String,
    /// How the list renders.
    #[serde(skip)]
    pub style: PimdirListStyle,
    /// The thread, every message of it in the account, oldest first.
    #[serde(flatten)]
    pub thread: PimdirMailThread,
    /// The error of each message of the thread the store cannot read.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for PimdirThreadOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, Some(BackendKind::Pimdir.name()));

        if let Some(thread) = &self.thread.thread {
            listing.head("Thread", thread);
        }

        for (i, depth) in self.reply_order() {
            let hit = &self.thread.hits[i];
            let envelope = &hit.envelope;
            let indent = "  ".repeat(depth);
            let subject = sanitize::text(envelope.subject.as_deref().unwrap_or_default());

            listing.items.push([
                sanitize::text(&envelope.id).into_owned(),
                format_flags(&envelope.flags, envelope.has_attachment),
                self.style.date(envelope.date),
                sanitize::text(&hit.mailboxes.join(",")).into_owned(),
                sanitize::text(&format_names(&envelope.from)).into_owned(),
                format!("{indent}{subject}"),
            ]);
        }

        for error in &self.errors {
            listing.errors.push(error);
        }

        write!(f, "{listing}")
    }
}

impl PimdirThreadOutput {
    /// The hits in `In-Reply-To` order with their depth, an orphan at 0.
    fn reply_order(&self) -> Vec<(usize, usize)> {
        let hits = &self.thread.hits;
        let mut children = vec![Vec::new(); hits.len()];
        let mut roots = Vec::new();
        let mut earlier: HashMap<&str, usize> = HashMap::new();

        for (i, hit) in hits.iter().enumerate() {
            let parent = hit
                .envelope
                .in_reply_to
                .iter()
                .find_map(|id| earlier.get(id.as_str()).copied());

            match parent {
                Some(parent) => children[parent].push(i),
                None => roots.push(i),
            }

            if let Some(id) = &hit.envelope.message_id {
                earlier.entry(id.as_str()).or_insert(i);
            }
        }

        let mut order = Vec::with_capacity(hits.len());
        let mut stack: Vec<_> = roots.into_iter().rev().map(|i| (i, 0)).collect();

        while let Some((i, depth)) = stack.pop() {
            order.push((i, depth));
            let replies = children[i].iter().rev().map(|&child| (child, depth + 1));
            stack.extend(replies);
        }

        order
    }
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use crate::{
        pimdir::{
            index::{PimdirListStyle, PimdirMailHit, PimdirMailThread},
            thread::PimdirThreadOutput,
        },
        unified::email::{
            address::Address,
            envelope::Envelope,
            flag::{Flag, IanaFlag},
        },
    };

    fn hit(
        id: &str,
        parent: Option<&str>,
        seen: bool,
        name: &str,
        mailboxes: &[&str],
    ) -> PimdirMailHit {
        let flags = match seen {
            true => [Flag::from_iana(IanaFlag::Seen)].into(),
            false => Default::default(),
        };

        let subject = match parent {
            Some(_) => "Re: Lunch",
            None => "Lunch",
        };

        PimdirMailHit {
            envelope: Envelope {
                id: String::from(id),
                message_id: Some(format!("{id}@example.org")),
                in_reply_to: parent
                    .map(|p| format!("{p}@example.org"))
                    .into_iter()
                    .collect(),
                flags,
                subject: Some(String::from(subject)),
                from: vec![Address {
                    name: Some(String::from(name)),
                    email: format!("{}@example.org", name.to_lowercase()),
                }],
                to: Vec::new(),
                date: DateTime::parse_from_rfc3339("2026-11-11T10:00:00+01:00").ok(),
                size: None,
                has_attachment: None,
            },
            mailboxes: mailboxes.iter().map(|m| m.to_string()).collect(),
            matched: None,
            snippet: None,
        }
    }

    /// Each reply follows its parent one step further in, an orphan back
    /// at the margin.
    #[test]
    fn replies_follow_their_parent() {
        let output = PimdirThreadOutput {
            account: String::from("work"),
            style: PimdirListStyle {
                datetime_fmt: String::from("%F %R"),
                datetime_local_tz: false,
            },
            thread: PimdirMailThread {
                thread: Some(String::from("t1")),
                count: 4,
                first_date: None,
                last_date: None,
                hits: vec![
                    hit("1", None, true, "Me", &["INBOX"]),
                    hit("2", Some("1"), false, "Alice", &["INBOX", "Archive"]),
                    hit("3", Some("2"), true, "Me", &["Sent"]),
                    hit("4", Some("0"), true, "Bob", &["INBOX"]),
                ],
            },
            errors: Vec::new(),
        };

        let expected = "\
Account:  work (pimdir)
Thread:   t1

1        2026-11-11 10:00  INBOX          Me     Lunch
2  *     2026-11-11 10:00  INBOX,Archive  Alice    Re: Lunch
3        2026-11-11 10:00  Sent           Me         Re: Lunch
4        2026-11-11 10:00  INBOX          Bob    Re: Lunch
";
        assert_eq!(output.to_string(), expected);
    }
}
