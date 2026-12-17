//! # Output
//!
//! The output of the unified commands over the contract: the contract's
//! answers converted into Himalaya's JSON and plain tables, as v3 printed
//! them.

use std::fmt;

use chrono::{DateTime, FixedOffset, Local};
use io_pim::mail::{
    envelope::{PimAddress, PimEnvelope, PimEnvelopes},
    flag::{PimFlagIana, PimFlagOp},
    mailbox::PimMailboxes,
};
use pimalaya_cli::{
    listing::{Listing, ListingPage},
    sanitize,
};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    error::{ItemError, write_item_errors},
    listing::counts,
    pim::item_errors,
    unified::email::mailbox::{Mailbox, MailboxRole},
};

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
        let mailboxes = listing.mailboxes.into_iter().map(|m| Mailbox {
            id: m.id,
            name: m.name,
            role: m.role.map(|role| MailboxRole::parse(role.name())),
            total: m.total,
            unread: m.unread,
        });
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

/// The `mailbox create` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxCreateOutput {
    /// The new mailbox's id, `null` when the backend queued the creation
    /// for its sync engine, the id arriving with the sync.
    pub id: Option<String>,
    /// Its full name, the parent's path joined where the backend names
    /// the hierarchy by path.
    pub name: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxCreateOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = sanitize::text(&self.name);
        match &self.id {
            _ if self.queued => writeln!(f, "Mailbox `{name}` queued for creation"),
            Some(id) => writeln!(
                f,
                "Successfully created mailbox `{name}` as `{}`",
                sanitize::text(id)
            ),
            None => writeln!(f, "Successfully created mailbox `{name}`"),
        }
    }
}

/// The `mailbox rename` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxRenameOutput {
    /// The mailbox's id once renamed, which a backend naming mailboxes by
    /// path changes, `null` when the backend queued the rename.
    pub id: Option<String>,
    /// Its new full name, the parent kept where the backend names the
    /// hierarchy by path.
    pub name: String,
    /// The mailbox as it was given, for the confirmation.
    #[serde(skip)]
    pub mailbox: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxRenameOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (mailbox, name) = (sanitize::text(&self.mailbox), sanitize::text(&self.name));
        if self.queued {
            return writeln!(f, "Rename of mailbox `{mailbox}` to `{name}` queued");
        }
        writeln!(f, "Successfully renamed mailbox `{mailbox}` to `{name}`")
    }
}

/// The `mailbox delete` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxDeleteOutput {
    /// The id of the mailbox deleted.
    pub id: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxDeleteOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = sanitize::text(&self.id);
        if self.queued {
            return writeln!(f, "Deletion of mailbox `{id}` queued");
        }
        writeln!(f, "Successfully deleted mailbox `{id}`")
    }
}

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
    #[schemars(with = "Vec<crate::unified::email::envelope::Envelope>")]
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

/// An envelope.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    /// The id commands take.
    pub id: String,
    /// The bare `Message-ID`.
    pub message_id: Option<String>,
    /// The bare ids of `In-Reply-To`.
    pub in_reply_to: Vec<String>,
    /// The flags.
    pub flags: Vec<Flag>,
    /// The subject.
    pub subject: Option<String>,
    /// The senders.
    pub from: Vec<Address>,
    /// The recipients.
    pub to: Vec<Address>,
    /// The date.
    pub date: Option<DateTime<FixedOffset>>,
    /// The size, in octets.
    pub size: Option<u64>,
    /// Whether the message holds an attachment, `null` when not asked.
    pub has_attachment: Option<bool>,
}

/// A flag, serialized as v3's [`crate::unified::email::flag::Flag`].
#[derive(Serialize)]
pub struct Flag {
    /// The flag as the backend spells it.
    pub raw: String,
    /// The IANA keyword it stands for.
    pub iana: Option<&'static str>,
}

/// The `flag add`, `flag remove` and `flag set` output, naming the flags
/// written.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlagOutput {
    /// What the write did, for the confirmation.
    #[serde(skip)]
    pub op: PimFlagOp,
    /// The flags written.
    #[schemars(with = "Vec<crate::unified::email::flag::Flag>")]
    pub flags: Vec<Flag>,
    /// How many of the given messages were acted on.
    pub count: usize,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// The error of each message not acted on, in the order given.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for FlagOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.count;
        let flags = Vec::from_iter(self.flags.iter().map(|flag| flag.raw.as_str()));
        let flags = flags.join(", ");
        let line = match (self.op, self.queued) {
            (PimFlagOp::Add, false) => "Successfully added flags to",
            (PimFlagOp::Add, true) => "Flags queued for adding on",
            (PimFlagOp::Remove, false) => "Successfully removed flags from",
            (PimFlagOp::Remove, true) => "Flags queued for removal from",
            (PimFlagOp::Set, false) => "Successfully set flags on",
            (PimFlagOp::Set, true) => "Flags queued for setting on",
        };
        writeln!(f, "{line} {count} message(s): {flags}")?;
        write_item_errors(f, &self.errors)
    }
}

/// An address.
#[derive(Serialize)]
pub struct Address {
    /// The display name.
    pub name: Option<String>,
    /// The address.
    pub email: String,
}

/// How the plain listing prints an envelope: its date format, whether in
/// the local zone, and whether the recipients stand for the senders.
pub(crate) struct Rows<'a> {
    pub(crate) datetime_fmt: &'a str,
    pub(crate) local_tz: bool,
    pub(crate) recipient: bool,
}

impl Rows<'_> {
    /// The cells of an envelope, sanitized: its id, its flags, its date,
    /// its senders or `to` its recipients, its subject.
    ///
    /// The flags read `*` unread, `R` answered, `!` flagged, `@` attachment.
    pub(crate) fn row(&self, envelope: &PimEnvelope) -> [String; 5] {
        let has = |iana| envelope.flags.iter().any(|flag| flag.iana == Some(iana));
        let marks = [
            (!has(PimFlagIana::Seen), '*'),
            (has(PimFlagIana::Answered), 'R'),
            (has(PimFlagIana::Flagged), '!'),
            (envelope.has_attachment == Some(true), '@'),
        ];
        let flags = marks.map(|(on, mark)| if on { mark } else { ' ' });

        let date = match envelope.date {
            None => String::new(),
            Some(date) if self.local_tz => {
                let date = date.with_timezone(&Local);
                date.format(self.datetime_fmt).to_string()
            }
            Some(date) => date.format(self.datetime_fmt).to_string(),
        };

        let names = |addresses: &[PimAddress]| {
            let names = addresses.iter().map(|address| match &address.name {
                Some(name) if !name.is_empty() => name.as_str(),
                _ => address.email.as_str(),
            });
            names.collect::<Vec<_>>().join(", ")
        };
        let names = match (self.recipient, envelope.to.is_empty()) {
            (false, _) => names(&envelope.from),
            (true, true) => String::new(),
            (true, false) => format!("to {}", names(&envelope.to)),
        };

        let subject = envelope.subject.as_deref().unwrap_or_default();
        let cells = [&envelope.id, &names, subject].map(|text| sanitize::text(text).into_owned());
        let [id, names, subject] = cells;
        [id, String::from_iter(flags), date, names, subject]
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
        let rows = Vec::from_iter(listing.envelopes.iter().map(|envelope| rows.row(envelope)));
        let address = |a: PimAddress| Address {
            name: a.name,
            email: a.email,
        };
        let envelopes = listing.envelopes.into_iter().map(|e| Envelope {
            id: e.id,
            message_id: e.message_id,
            in_reply_to: e.in_reply_to,
            flags: Vec::from_iter(e.flags.into_iter().map(|flag| Flag {
                raw: flag.raw,
                iana: flag.iana.map(PimFlagIana::name),
            })),
            subject: e.subject,
            from: e.from.into_iter().map(address).collect(),
            to: e.to.into_iter().map(address).collect(),
            date: e.date,
            size: e.size,
            has_attachment: e.has_attachment,
        });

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
            envelopes: envelopes.collect(),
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

/// The `message copy` and `message move` output: how many messages were
/// copied or moved.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CopyOutput {
    /// Whether the messages were moved rather than copied.
    #[serde(skip)]
    pub moved: bool,
    /// How many of the given messages were copied or moved.
    pub count: usize,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// The error of each message not acted on, in the order given.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for CopyOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.count;
        let verb = if self.moved { "moving" } else { "copying" };
        let done = if self.moved { "moved" } else { "copied" };

        if self.queued {
            writeln!(f, "{count} message(s) queued for {verb}")?;
        } else {
            writeln!(f, "{count} message(s) successfully {done}")?;
        }

        write_item_errors(f, &self.errors)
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

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use io_pim::mail::{
        envelope::{PimAddress, PimEnvelope, PimEnvelopes},
        flag::{PimFlag, PimFlagIana},
    };

    use crate::{
        error::{ErrorCode, ItemError},
        pim::output::{EnvelopeListOutput, Rows},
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
