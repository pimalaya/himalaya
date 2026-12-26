//! # Envelope output
//!
//! The output of `envelope list` and `envelope search`: the contract's
//! envelopes converted into Himalaya's JSON and plain table, as v3
//! printed them.

use std::fmt;

use io_pim::mail::envelope::PimEnvelopes;
use pimalaya_cli::{
    listing::{Listing, ListingPage},
    sanitize,
};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    error::{item::ItemError, pim::item_errors},
    unified::{
        email::envelope::Envelope,
        envelope::list::{envelope_cells, format_names},
    },
};

/// The `envelope list` output, the envelopes of one page and the cursor
/// of the next.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeListOutput {
    /// The name of the account listed.
    #[serde(skip)]
    pub account: String,
    /// The storage backend the account resolved to.
    #[serde(skip)]
    pub backend: Option<&'static str>,
    /// The mailbox listed, its alias resolved.
    #[serde(skip)]
    pub mailbox: String,
    /// The search query as given, `None` for a plain listing.
    #[serde(skip)]
    pub query: Option<String>,
    /// The page listed.
    #[serde(skip)]
    pub page: ListingPage,
    /// The cells of the plain listing.
    #[serde(skip)]
    pub rows: Vec<[String; 5]>,
    /// The envelopes of this page.
    pub envelopes: Vec<Envelope>,
    /// The cursor of the next page, `null` once the listing is complete,
    /// given back through `--page-token`.
    pub next_page: Option<String>,
    /// How many messages the mailbox holds, `null` when the backend does
    /// not answer it within the listing, and always for a search.
    pub total: Option<u64>,
    /// The error of each envelope the page could not list, in the order
    /// met.
    pub errors: Vec<ItemError>,
}

/// How the plain listing prints an envelope: its date format, whether in
/// the local zone, and whether the recipients stand for the senders.
pub(crate) struct Rows<'a> {
    pub(crate) datetime_fmt: &'a str,
    pub(crate) local_tz: bool,
    pub(crate) recipient: bool,
}

impl Rows<'_> {
    /// The cells of an envelope ([`envelope_cells`]), `to` its recipients
    /// standing for its senders under `recipient`.
    pub(crate) fn row(&self, envelope: &Envelope) -> [String; 5] {
        let mut cells = envelope_cells(envelope, self.datetime_fmt, self.local_tz);
        if self.recipient {
            let names = match envelope.to.is_empty() {
                true => String::new(),
                false => format!("to {}", format_names(&envelope.to)),
            };
            cells[3] = sanitize::text(&names).into_owned();
        }
        cells
    }
}

impl EnvelopeListOutput {
    /// The output of `listing`, page `page` of `size` of `mailbox`, each
    /// item error under Himalaya's code.
    pub(crate) fn new(
        account: String,
        backend: Option<&'static str>,
        mailbox: String,
        (page, size): (u32, Option<u32>),
        rows: Rows,
        listing: PimEnvelopes,
    ) -> Self {
        let envelopes = Vec::from_iter(listing.envelopes.into_iter().map(Envelope::from));
        let rows = Vec::from_iter(envelopes.iter().map(|envelope| rows.row(envelope)));

        let next_page = listing.more.then(|| (page + 1).to_string());
        let page = match size {
            Some(size) => ListingPage::Numbered {
                page: page.into(),
                size: size.into(),
            },
            None => ListingPage::All,
        };

        Self {
            account,
            backend,
            mailbox,
            query: None,
            page,
            rows,
            envelopes,
            next_page,
            total: listing.total,
            errors: item_errors(listing.errors),
        }
    }
}

impl fmt::Display for EnvelopeListOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, self.backend);
        listing.head("Mailbox", &self.mailbox);

        if let Some(query) = &self.query {
            listing.head("Query", query);
        }

        for row in &self.rows {
            listing.items.push(row);
        }

        let (count, next) = (self.rows.len(), self.next_page.as_deref());
        listing.page(self.page, count, ["envelope", "envelopes"], next);

        for error in &self.errors {
            listing.errors.push(error);
        }

        write!(f, "{listing}")
    }
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use io_pim::mail::{
        envelope::{PimAddress, PimEnvelope, PimEnvelopes},
        flag::{PimFlag, PimFlagIana},
    };

    use crate::{
        error::{code::ErrorCode, item::ItemError},
        unified::envelope::output::{EnvelopeListOutput, Rows},
    };

    /// The listing of `envelopes` of `INBOX` in the `work` IMAP account,
    /// page `page` of `size`, a page following when `more`.
    fn listed(
        (page, size): (u32, u32),
        envelopes: Vec<PimEnvelope>,
        more: bool,
        recipient: bool,
    ) -> EnvelopeListOutput {
        let rows = Rows {
            datetime_fmt: "%F %R",
            local_tz: false,
            recipient,
        };
        let listing = PimEnvelopes {
            envelopes,
            more,
            ..Default::default()
        };
        let (account, mailbox) = (String::from("work"), String::from("INBOX"));
        let page = (page, Some(size));
        EnvelopeListOutput::new(account, Some("imap"), mailbox, page, rows, listing)
    }

    fn envelope(id: &str, flags: &[PimFlagIana], from: PimAddress, subject: &str) -> PimEnvelope {
        PimEnvelope {
            id: String::from(id),
            flags: flags.iter().copied().map(PimFlag::from_iana).collect(),
            subject: Some(String::from(subject)),
            from: vec![from],
            date: DateTime::parse_from_rfc3339("2026-11-11T10:00:00+01:00").ok(),
            size: Some(2048),
            ..Default::default()
        }
    }

    fn address(name: Option<&str>, email: &str) -> PimAddress {
        PimAddress {
            name: name.map(String::from),
            email: String::from(email),
        }
    }

    fn alice() -> PimAddress {
        address(Some("Alice"), "alice@example.org")
    }

    /// One aligned line per envelope (id, flags, date, sender, subject, `-`
    /// when empty) under the account, the mailbox and the page.
    #[test]
    fn an_envelope_prints_on_one_line() {
        let mut unread = envelope("42", &[PimFlagIana::Flagged], alice(), "Lunch on Friday?");
        unread.has_attachment = Some(true);

        let bob = address(None, "bob@example.org");
        let flags = [PimFlagIana::Seen, PimFlagIana::Answered];
        let mut answered = envelope("41", &flags, bob, "Re: the report");
        answered.has_attachment = Some(false);

        let carol = address(Some("Carol"), "carol@example.org");
        let mut seen = envelope("40", &[PimFlagIana::Seen], carol, "");
        seen.date = None;

        let envelopes = listed((1, 25), vec![unread, answered, seen], false, false);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     1, envelopes 1 to 3, the last

42  * !@  2026-11-11 10:00  Alice            Lunch on Friday?
41   R    2026-11-11 10:00  bob@example.org  Re: the report
40        -                 Carol            -
";
        assert_eq!(envelopes.to_string(), expected);
    }

    /// The header names the envelopes the page holds, then the flag
    /// reaching the next page while one follows, its values in one column.
    #[test]
    fn the_header_tells_where_the_page_stands() {
        let seen = [PimFlagIana::Seen];
        let page = vec![
            envelope("4", &seen, alice(), "Hi"),
            envelope("3", &seen, alice(), "Re: Hi"),
        ];
        let envelopes = listed((2, 2), page, true, false);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     2, envelopes 3 to 4

4        2026-11-11 10:00  Alice  Hi
3        2026-11-11 10:00  Alice  Re: Hi

Next page: --page 3
";
        assert_eq!(envelopes.to_string(), expected);

        let page = vec![envelope("4", &seen, alice(), "Hi")];
        let envelopes = listed((3, 2), page, false, false);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     3, envelope 5, the last

4        2026-11-11 10:00  Alice  Hi
";
        assert_eq!(envelopes.to_string(), expected);

        let envelopes = listed((4, 2), Vec::new(), false, false);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     4, empty
";
        assert_eq!(envelopes.to_string(), expected);
    }

    /// Each envelope the page could not list prints an aligned `Error:` line
    /// after the items and a blank line, `-` for an absent id or code.
    #[test]
    fn an_item_error_prints_after_the_items() {
        let page = vec![envelope("4", &[PimFlagIana::Seen], alice(), "Hi")];
        let mut envelopes = listed((1, 2), page, true, false);
        envelopes.errors = vec![
            ItemError {
                id: None,
                code: Some(ErrorCode::MessageUnreadable),
                error: String::from("Cannot decode a line of the FETCH response"),
                sources: Vec::new(),
            },
            ItemError {
                id: Some(String::from("3")),
                code: None,
                error: String::from("Gone"),
                sources: Vec::new(),
            },
        ];

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     1, envelope 1

4        2026-11-11 10:00  Alice  Hi

Next page: --page 2

Error:  -  message-unreadable  Cannot decode a line of the FETCH response
Error:  3  -                   Gone
";
        assert_eq!(envelopes.to_string(), expected);

        let json = serde_json::to_value(&envelopes).unwrap();
        assert_eq!(json["errors"][0]["id"], serde_json::Value::Null);
        assert_eq!(json["errors"][0]["code"], "message-unreadable");
    }

    /// A search names its query under the mailbox.
    #[test]
    fn a_search_names_its_query() {
        let mut envelopes = listed((1, 25), Vec::new(), false, false);
        envelopes.query = Some(String::from("from alice order by date asc"));

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Query:    from alice order by date asc
Page:     1, empty
";
        assert_eq!(envelopes.to_string(), expected);
    }

    /// Under `--recipient`, the addresses read as recipients, and an
    /// envelope without any prints none.
    #[test]
    fn recipients_print_after_to() {
        let me = || address(None, "me@example.org");
        let mut sent = envelope("2", &[PimFlagIana::Seen], me(), "Hi");
        sent.to = vec![address(Some("Bob"), "bob@example.org")];
        let mut draft = envelope("1", &[PimFlagIana::Seen], me(), "Notes");
        draft.date = None;

        let envelopes = listed((1, 25), vec![sent, draft], false, true);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     1, envelopes 1 to 2, the last

2        2026-11-11 10:00  to Bob  Hi
1        -                 -       Notes
";
        assert_eq!(envelopes.to_string(), expected);
    }

    #[test]
    fn control_characters_from_the_sender_are_not_printed() {
        let envelope = PimEnvelope {
            id: String::from("1"),
            subject: Some(String::from("Hi\x1b]52;c;ZWNobyBoaQ==\x07\x1b[2J")),
            from: vec![address(Some("Eve\x1b[8m"), "eve@example.org")],
            ..Default::default()
        };

        let output = listed((1, 25), vec![envelope], false, false).to_string();

        assert!(!output.contains('\x1b'), "{output:?}");
        assert!(!output.contains('\x07'), "{output:?}");
        assert!(output.contains("Hi"), "{output:?}");
    }
}
