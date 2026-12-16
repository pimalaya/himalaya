//! # IMAP backend
//!
//! The IMAP adapter of the unified client, glue over the
//! io-imap session [`ImapClient`] already wraps.
//!
//! Each method takes and returns the CLI's own [`crate::unified::email`]
//! types, so the work here is converting between those and io-imap's wire
//! types.

use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
    str::from_utf8,
};

use crate::{
    error::{ErrorCode, ItemError, unknown_mailbox},
    imap::{
        client::ImapClient,
        utils::{output_data, to_addresses},
    },
    unified::{
        email::{
            envelope::{
                Envelope, EnvelopePage, normalize_message_id, page_follows, parse_message_ids,
                parse_rfc2822_date,
            },
            flag::{Flag, IanaFlag},
            mailbox::{Mailbox, MailboxIndex, MailboxRole},
            outcome::Outcome,
            search::{
                error::unsupported,
                filter::query::SearchEmailsFilterQuery,
                query::SearchEmailsQuery,
                sort::query::{
                    SearchEmailsSorter, SearchEmailsSorterKind, SearchEmailsSorterOrder,
                },
            },
        },
        message::{header, part},
    },
};
use anyhow::{Result, anyhow};
use chrono::{DateTime, FixedOffset};
use io_imap::{
    client::{ImapRun, error::ImapClientError},
    rfc3501::{
        fetch::ImapMessageFetchOptions,
        search::ImapMessageSearchOptions,
        select::{ImapMailboxSelectData, ImapMailboxSelectOptions},
    },
    rfc5256::sort::ImapMessageSortOptions,
    send::ImapCommandOutput,
    types::{
        body::{BodyStructure, SpecificFields},
        core::{AString, Atom, Vec1},
        datetime::NaiveDate as ImapNaiveDate,
        extensions::sort::{SortCriterion, SortKey},
        fetch::{MacroOrMessageDataItemNames, MessageDataItem, MessageDataItemName},
        flag::{FlagFetch, FlagNameAttribute},
        mailbox::{ListMailbox, Mailbox as ImapMailbox},
        response::{Code, StatusKind},
        search::SearchKey,
        sequence::SequenceSet,
        status::{StatusDataItem, StatusDataItemName},
    },
};

impl ImapClient {
    /// Lists every selectable mailbox, following each with a `STATUS`
    /// when counts were asked for.
    ///
    /// A `LIST` line that does not decode is an item error naming no
    /// mailbox, and a mailbox whose `STATUS` the server refuses or that
    /// does not decode is listed without counts, beside its error.
    pub fn list_mailboxes(&mut self, with_counts: bool) -> Result<Outcome<Vec<Mailbox>>> {
        let reference: ImapMailbox<'static> = ""
            .try_into()
            .map_err(|_| anyhow!("Invalid IMAP list reference"))?;
        let pattern: ListMailbox<'static> = "*"
            .try_into()
            .map_err(|_| anyhow!("Invalid IMAP list pattern"))?;

        let output = self
            .app
            .imap_mailbox_list(&mut self.session, reference, pattern)?;
        let mut errors: Vec<ItemError> = output
            .skipped
            .iter()
            .map(|_| unreadable_mailbox(None, "Cannot decode a line of the LIST response"))
            .collect();
        let rows = output_data("LIST", output);

        let mut mailboxes: Vec<Mailbox> = rows
            .into_iter()
            .filter(is_selectable)
            .map(mailbox_from)
            .collect();

        if with_counts {
            for mailbox in &mut mailboxes {
                let mbox = parse_mailbox(&mailbox.id)?;
                let names = vec![StatusDataItemName::Messages, StatusDataItemName::Unseen];
                let output = match self.app.imap_mailbox_status(&mut self.session, mbox, names) {
                    Ok(output) => output,
                    Err(err) if err.status().is_some() => {
                        errors.push(status_refusal(&mailbox.id, err));
                        continue;
                    }
                    Err(err) => return Err(err.into()),
                };

                let undecoded = !output.skipped.is_empty();
                let items = output_data("STATUS", output);
                if items.is_empty() && undecoded {
                    let error = "Cannot decode the STATUS response";
                    errors.push(unreadable_mailbox(Some(&mailbox.id), error));
                    continue;
                }

                apply_status(mailbox, items);
            }
        }

        Ok(Outcome {
            value: mailboxes,
            errors,
        })
    }

    /// Maps a role (`sent`, `trash`...) onto its special-use mailbox, one
    /// literally named so winning; other names pass through untouched.
    pub fn resolve_mailbox_id(&mut self, mailbox: &str) -> Result<String> {
        match MailboxRole::known(mailbox) {
            None | Some(MailboxRole::Inbox) => Ok(mailbox.to_string()),
            Some(_) => MailboxIndex(self.list_mailboxes(false)?.value).resolve(mailbox),
        }
    }

    /// Lists envelopes most recent first, the whole mailbox when neither
    /// page nor page size is given.
    pub fn list_envelopes(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        with_attachment: bool,
    ) -> Result<Outcome<Vec<Envelope>>> {
        self.list_envelopes_counted(mailbox, page, page_size, with_attachment)
            .map(|(listed, _)| listed.map(|page| page.envelopes))
    }

    /// Sends `NOOP`, keeping an idle connection from the server's
    /// autologout.
    pub fn keep_alive(&mut self) -> Result<()> {
        self.app.imap_noop(&mut self.session)?;
        Ok(())
    }

    /// [`Self::list_envelopes`] beside the mailbox's message count, the
    /// `EXISTS` of the `SELECT` the listing sends anyway.
    pub fn list_envelopes_counted(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        with_attachment: bool,
    ) -> Result<(Outcome<EnvelopePage>, Option<u64>)> {
        let select = self.select_mailbox(mailbox)?;
        let exists = output_data("SELECT", select).exists;
        let total = exists.map(u64::from);

        let Some(window) = compute_window(exists.unwrap_or(0), page, page_size) else {
            return Ok((Outcome::from(EnvelopePage::default()), total));
        };
        let more = page_follows(total.unwrap_or(0), page, page_size);
        let sequence_set: SequenceSet = window
            .as_str()
            .try_into()
            .map_err(|_| anyhow!("Invalid IMAP sequence-set window `{window}`"))?;

        let output = self.app.imap_message_fetch(
            &mut self.session,
            sequence_set,
            build_item_names(with_attachment),
            ImapMessageFetchOptions::default(),
        )?;

        let Outcome { value, errors } = fetched_messages(output);
        let envelopes: Vec<Envelope> = value
            .into_iter()
            .rev()
            .map(|(seq, items)| envelope_from(seq.get(), items.into_inner()))
            .collect();

        let ids: Vec<&str> = envelopes.iter().map(|e| e.id.as_str()).collect();
        let errors = Outcome { value: (), errors }.sorted_by(&ids).errors;

        let listed = Outcome {
            value: EnvelopePage { envelopes, more },
            errors,
        };

        Ok((listed, total))
    }

    /// Searches a mailbox with the unified query.
    ///
    /// A UID `SORT`, or its client-side fallback, is constrained by the
    /// translated query, paginated, then fetched and reordered back into
    /// the order the sort gave.
    pub fn search_envelopes(
        &mut self,
        mailbox: &str,
        query: Option<&SearchEmailsQuery>,
        page: Option<u32>,
        page_size: Option<u32>,
        with_attachment: bool,
    ) -> Result<Outcome<EnvelopePage>> {
        let select = self.select_mailbox(mailbox)?;
        if output_data("SELECT", select).exists.unwrap_or(0) == 0 {
            return Ok(Outcome::from(EnvelopePage::default()));
        }

        let search_criteria = search_keys(query.and_then(|q| q.filter.as_ref()))?;
        let sort_criteria = sort_criteria(query.and_then(|q| q.sort.as_deref()));
        let fallback = self.sort_fallback();

        let uids = self.app.imap_message_sort(
            &mut self.session,
            sort_criteria,
            search_criteria.clone(),
            ImapMessageSortOptions {
                uid: true,
                fallback,
            },
        )?;
        let mut uids = output_data("SORT", uids);
        let instants = root_instants(query.and_then(|q| q.filter.as_ref()));
        if !instants.is_empty() {
            let outside = self.outside_instants(&search_criteria, &instants)?;
            uids.retain(|uid| !outside.contains(uid));
        }
        let (page_uids, more) = paginate_uids(&uids, page, page_size);
        if page_uids.is_empty() {
            return Ok(Outcome::from(EnvelopePage::default()));
        }
        let uid_str = page_uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let sequence_set: SequenceSet = uid_str
            .as_str()
            .try_into()
            .map_err(|_| anyhow!("Invalid IMAP UID set `{uid_str}`"))?;

        let output = self.app.imap_message_fetch(
            &mut self.session,
            sequence_set,
            build_item_names(with_attachment),
            ImapMessageFetchOptions {
                uid: true,
                ..Default::default()
            },
        )?;

        let Outcome { value, errors } = fetched_messages(output);
        let mut envelopes = reorder_envelopes(value, &page_uids);

        let ids = root_message_ids(query.and_then(|q| q.filter.as_ref()));
        envelopes.retain(|envelope| {
            let id = envelope.message_id.as_deref();
            ids.iter().all(|wanted| id == Some(*wanted))
        });

        let order: Vec<String> = page_uids.iter().map(u32::to_string).collect();
        let order: Vec<&str> = order.iter().map(String::as_str).collect();
        let errors = Outcome { value: (), errors }.sorted_by(&order).errors;

        Ok(Outcome {
            value: EnvelopePage { envelopes, more },
            errors,
        })
    }

    /// The UIDs under `criteria` that an instant does not hold: those of
    /// each [`InstantBand`] dated on its wrong side, or undated.
    fn outside_instants(
        &mut self,
        criteria: &Vec1<SearchKey<'static>>,
        instants: &[&SearchEmailsFilterQuery],
    ) -> Result<BTreeSet<NonZeroU32>> {
        let mut banded = BTreeSet::new();

        for instant in instants {
            let (SearchEmailsFilterQuery::AfterInstant(at)
            | SearchEmailsFilterQuery::BeforeInstant(at)) = instant
            else {
                continue;
            };
            let band = InstantBand::of(at);
            let mut keys = criteria.as_ref().to_vec();
            keys.push(SearchKey::SentSince(imap_date(band.first)?));
            keys.push(SearchKey::SentBefore(imap_date(band.end)?));
            let keys = Vec1::try_from(keys).map_err(|_| anyhow!("Empty IMAP search"))?;
            let found = self.app.imap_message_search(
                &mut self.session,
                keys,
                ImapMessageSearchOptions { uid: true },
            )?;
            banded.extend(output_data("SEARCH", found));
        }

        let banded: Vec<NonZeroU32> = banded.into_iter().collect();
        let mut outside = BTreeSet::new();

        for chunk in banded.chunks(255) {
            let set = chunk
                .iter()
                .map(|uid| uid.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let set: SequenceSet = set
                .as_str()
                .try_into()
                .map_err(|_| anyhow!("Invalid IMAP UID set `{set}`"))?;
            let names = vec![MessageDataItemName::Uid, MessageDataItemName::Envelope];
            let output = self.app.imap_message_fetch(
                &mut self.session,
                set,
                MacroOrMessageDataItemNames::MessageDataItemNames(names),
                ImapMessageFetchOptions {
                    uid: true,
                    ..Default::default()
                },
            )?;

            let envelopes = output_data("FETCH", output)
                .into_iter()
                .map(|(seq, items)| envelope_from(seq.get(), items.into_inner()));
            outside.extend(outside_uids(envelopes, instants));
        }

        Ok(outside)
    }

    /// Explains the server's refusal of a command addressing `mailbox`.
    ///
    /// `NONEXISTENT` (RFC 5530 §3), `TRYCREATE` (RFC 3501 §6.3.11) or a plain
    /// `NO` whose `LIST` finds nothing is `mailbox-not-found`.
    fn explain(&mut self, mailbox: &str, err: ImapClientError) -> anyhow::Error {
        let Some(status) = err.status().filter(|s| s.kind == StatusKind::No) else {
            return err.into();
        };
        if status.code.as_ref().is_some_and(names_no_mailbox) {
            return missing_mailbox(mailbox, err);
        }
        if status.code.is_some() {
            return err.into();
        }

        let Ok(names) = self.mailbox_names() else {
            return err.into();
        };

        if !names.iter().any(|known| same_name(known, mailbox)) {
            return missing_mailbox(mailbox, err);
        }

        err.into()
    }

    /// `SELECT`s `mailbox`, a refusal explained as [`Self::explain`] does.
    fn select_mailbox(
        &mut self,
        mailbox: &str,
    ) -> Result<ImapCommandOutput<ImapMailboxSelectData>> {
        let mbox = parse_mailbox(mailbox)?;
        let selected = self.app.imap_mailbox_select(
            &mut self.session,
            mbox,
            ImapMailboxSelectOptions::default(),
        );
        selected.map_err(|err| self.explain(mailbox, err))
    }

    /// The full name of every mailbox of the server, the ones that cannot
    /// be selected included.
    fn mailbox_names(&mut self) -> Result<Vec<String>> {
        let rows = self.mailbox_rows()?;
        Ok(rows.into_iter().map(|(name, _)| name).collect())
    }

    /// Every mailbox name the server lists, with whether it can hold
    /// others (no `\Noinferiors`, RFC 3501 section 7.2.2).
    fn mailbox_rows(&mut self) -> Result<Vec<(String, bool)>> {
        let reference: ImapMailbox<'static> = ""
            .try_into()
            .map_err(|_| anyhow!("Invalid IMAP list reference"))?;
        let pattern: ListMailbox<'static> = "*"
            .try_into()
            .map_err(|_| anyhow!("Invalid IMAP list pattern"))?;

        let rows = output_data(
            "LIST",
            self.app
                .imap_mailbox_list(&mut self.session, reference, pattern)?,
        )
        .into_iter()
        .map(|(mailbox, _, attrs)| {
            let name = match mailbox {
                ImapMailbox::Inbox => String::from("INBOX"),
                ImapMailbox::Other(other) => {
                    String::from_utf8_lossy(other.inner().as_ref()).into_owned()
                }
            };
            (name, !attrs.contains(&FlagNameAttribute::Noinferiors))
        })
        .collect();

        Ok(rows)
    }
}

/// One `LIST` row: a mailbox, its delimiter and its attributes.
type ListRow = (
    ImapMailbox<'static>,
    Option<io_imap::types::core::QuotedChar>,
    Vec<FlagNameAttribute<'static>>,
);

/// Drops `\Noselect` containers (RFC 3501 section 6.3.8): they cannot hold
/// messages and would error out on any later unified-API op.
fn is_selectable(row: &ListRow) -> bool {
    !row.2.contains(&FlagNameAttribute::Noselect)
}

/// Converts one `LIST` row into the unified [`Mailbox`] shape.
///
/// The role is the reserved `INBOX`, else the first special-use attribute
/// the row carries (RFC 6154 §2 lets a plain `LIST` return them).
fn mailbox_from(row: ListRow) -> Mailbox {
    let role = match row.0 {
        ImapMailbox::Inbox => Some(MailboxRole::Inbox),
        ImapMailbox::Other(_) => {
            row.2
                .iter()
                .find_map(|attr| match MailboxRole::known(&attr.to_string())? {
                    MailboxRole::Subscribed => None,
                    role => Some(role),
                })
        }
    };
    let name = match row.0 {
        ImapMailbox::Inbox => "Inbox".to_string(),
        ImapMailbox::Other(other) => String::from_utf8_lossy(other.inner().as_ref()).into_owned(),
    };

    Mailbox {
        id: name.clone(),
        name,
        role,
        total: None,
        unread: None,
    }
}

/// Folds a `STATUS` response into the matching mailbox row.
fn apply_status(mailbox: &mut Mailbox, items: Vec<StatusDataItem>) {
    for item in items {
        match item {
            StatusDataItem::Messages(n) => mailbox.total = Some(u64::from(n)),
            StatusDataItem::Unseen(n) => mailbox.unread = Some(u64::from(n)),
            _ => {}
        }
    }
}

/// The `FETCH` item names a listing asks for, `BODYSTRUCTURE` included
/// only when the caller asks whether each message has an attachment.
fn build_item_names(with_attachment: bool) -> MacroOrMessageDataItemNames<'static> {
    let mut names = vec![
        MessageDataItemName::Uid,
        MessageDataItemName::Flags,
        MessageDataItemName::Envelope,
        MessageDataItemName::Rfc822Size,
    ];
    if with_attachment {
        names.push(MessageDataItemName::BodyStructure);
    }
    MacroOrMessageDataItemNames::MessageDataItemNames(names)
}

/// The sequence set of one page, `None` when the window is empty. Page 1
/// is the most recent one.
fn compute_window(exists: u32, page: Option<u32>, page_size: Option<u32>) -> Option<String> {
    if exists == 0 {
        return None;
    }
    let page = page.unwrap_or(1).max(1);
    let Some(size) = page_size else {
        return Some("1:*".to_string());
    };
    if size == 0 {
        return None;
    }
    let skip = (page - 1).saturating_mul(size);
    if skip >= exists {
        return None;
    }
    let end = exists - skip;
    let start = end.saturating_sub(size - 1).max(1);
    Some(format!("{start}:{end}"))
}

/// Folds one `FETCH` row into a unified [`Envelope`].
pub(crate) fn envelope_from(seq: u32, items: Vec<MessageDataItem<'static>>) -> Envelope {
    let mut id = String::new();
    let mut message_id: Option<String> = None;
    let mut in_reply_to = Vec::new();
    let mut flags = BTreeSet::new();
    let mut subject = None;
    let mut from = Vec::new();
    let mut to = Vec::new();
    let mut date: Option<DateTime<FixedOffset>> = None;
    let mut size: Option<u64> = None;
    let mut has_attachment: Option<bool> = None;

    for item in items {
        match item {
            MessageDataItem::Uid(uid) => id = uid.get().to_string(),
            MessageDataItem::Flags(fs) => {
                flags = fs.into_iter().filter_map(flag_from_fetch).collect();
            }
            MessageDataItem::Envelope(env) => {
                if let Some(s) = env.subject.into_option() {
                    subject = Some(header::decode_bytes(s.as_ref()));
                }
                if let Some(d) = env.date.into_option() {
                    date = parse_rfc2822_date(&bytes_to_string(d.as_ref()));
                }
                if let Some(m) = env.message_id.into_option() {
                    message_id = normalize_message_id(&bytes_to_string(m.as_ref()));
                }
                if let Some(m) = env.in_reply_to.into_option() {
                    in_reply_to = parse_message_ids(&bytes_to_string(m.as_ref()));
                }
                from = to_addresses(&env.from);
                to = to_addresses(&env.to);
            }
            MessageDataItem::Rfc822Size(n) => size = Some(u64::from(n)),
            MessageDataItem::BodyStructure(structure) => {
                has_attachment = Some(body_structure_has_attachment(&structure));
            }
            _ => {}
        }
    }

    if id.is_empty() {
        id = seq.to_string();
    }

    Envelope {
        id,
        message_id,
        in_reply_to,
        flags,
        subject,
        from,
        to,
        date,
        size,
        has_attachment,
    }
}

/// Converts a fetched flag into a unified [`Flag`], dropping the
/// non-flag fetch items.
fn flag_from_fetch(fetch: FlagFetch<'_>) -> Option<Flag> {
    let FlagFetch::Flag(flag) = fetch else {
        return None;
    };
    Some(Flag::from_raw(flag.to_string()))
}

/// Whether a body structure holds an attachment, see
/// [`part::marks_attachment`].
fn body_structure_has_attachment(structure: &BodyStructure<'_>) -> bool {
    part_has_attachment(structure, false)
}

/// Whether a part of a body structure, or one under it, marks the message.
fn part_has_attachment(structure: &BodyStructure<'_>, is_protocol_part: bool) -> bool {
    match structure {
        BodyStructure::Single {
            body,
            extension_data,
        } => {
            let mime = match &body.specific {
                SpecificFields::Basic { r#type, subtype } => {
                    part::media_type(r#type.as_ref(), subtype.as_ref())
                }
                SpecificFields::Message { .. } => "message/rfc822".to_string(),
                SpecificFields::Text { .. } => "text/plain".to_string(),
            };
            let disposition = extension_data
                .as_ref()
                .and_then(|ext| ext.tail.as_ref())
                .and_then(|disposition| disposition.disposition.as_ref())
                .map(|(kind, _)| kind.as_ref());
            part::marks_attachment(
                &mime,
                disposition,
                body.basic.id.0.is_some(),
                is_protocol_part,
            )
        }
        BodyStructure::Multi {
            bodies, subtype, ..
        } => bodies.as_ref().iter().enumerate().any(|(index, body)| {
            part_has_attachment(body, part::is_protocol_part(subtype.as_ref(), index + 1))
        }),
    }
}

/// Parses a unified mailbox name into an IMAP Mailbox token.
pub(crate) fn parse_mailbox(name: &str) -> Result<ImapMailbox<'static>> {
    String::from(name)
        .try_into()
        .map_err(|_| anyhow!("Invalid IMAP mailbox `{name}`"))
}

/// Whether two full mailbox names name the same mailbox, `INBOX` being
/// case-insensitive (RFC 3501 section 5.1).
fn same_name(left: &str, right: &str) -> bool {
    left == right || (left.eq_ignore_ascii_case("INBOX") && right.eq_ignore_ascii_case("INBOX"))
}

/// Whether `code` says the mailbox does not exist: `NONEXISTENT` (RFC 5530
/// §3) or `TRYCREATE` (RFC 3501 §6.3.11, RFC 6851 §3.3).
fn names_no_mailbox(code: &Code<'_>) -> bool {
    match code {
        Code::TryCreate => true,
        Code::Other(code) => code.inner().eq_ignore_ascii_case(b"NONEXISTENT"),
        _ => false,
    }
}

/// The failure of a command addressing `mailbox`, which the server does
/// not hold, under `mailbox-not-found`, its refusal `err` kept.
fn missing_mailbox(mailbox: &str, err: ImapClientError) -> anyhow::Error {
    unknown_mailbox(format!("IMAP mailbox `{mailbox}` not found"), err)
}

/// The item error of mailbox `id` whose `STATUS` was refused with `err`:
/// `mailbox-not-found` for a missing one, `mailbox-unreadable` otherwise.
fn status_refusal(id: &str, err: ImapClientError) -> ItemError {
    let gone = err
        .status()
        .and_then(|status| status.code.as_ref())
        .is_some_and(names_no_mailbox);
    let err = anyhow!(err).context("Cannot count the messages");
    let mut error = ItemError::new(Some(id), &err);
    error.code = Some(match gone {
        true => ErrorCode::MailboxNotFound,
        false => ErrorCode::MailboxUnreadable,
    });
    error
}

/// The UIDs of `envelopes` one of `instants` does not hold: those dated
/// on its wrong side, and the undated.
fn outside_uids(
    envelopes: impl IntoIterator<Item = Envelope>,
    instants: &[&SearchEmailsFilterQuery],
) -> Vec<NonZeroU32> {
    let mut outside = Vec::new();

    for envelope in envelopes {
        let Some(uid) = envelope.id.parse().ok() else {
            continue;
        };
        let holds = instants
            .iter()
            .all(|instant| match (instant, envelope.date) {
                (SearchEmailsFilterQuery::AfterInstant(at), Some(date)) => date > *at,
                (SearchEmailsFilterQuery::BeforeInstant(at), Some(date)) => date < *at,
                _ => false,
            });
        if !holds {
            outside.push(uid);
        }
    }

    outside
}

/// The item error of a mailbox the client could not read, `None` for one
/// whose `LIST` line did not decode.
fn unreadable_mailbox(id: Option<&str>, error: &str) -> ItemError {
    ItemError {
        id: id.map(String::from),
        code: Some(ErrorCode::MailboxUnreadable),
        error: error.to_owned(),
        sources: Vec::new(),
    }
}

/// The messages a `FETCH` answered, beside an item error for each line
/// that did not decode whole.
///
/// A line decoded in part keeps its message with the items that did,
/// unless its UID is among the failed ones; a line skipped whole names
/// no message.
fn fetched_messages(output: ImapCommandOutput<FetchData>) -> Outcome<FetchData> {
    let partial = output.partial.clone();
    let skipped = output.skipped.len();
    let mut data = output_data("FETCH", output);
    let mut errors = Vec::new();

    for line in partial {
        let uid = line.uid.map(NonZeroU32::get).or_else(|| {
            let items = data.get(&line.seq)?;
            items.as_ref().iter().find_map(|item| match item {
                MessageDataItem::Uid(uid) => Some(uid.get()),
                _ => None,
            })
        });

        if uid.is_none() {
            data.remove(&line.seq);
        }

        let names: Vec<&str> = line.failed.iter().map(|item| item.name.as_str()).collect();
        errors.push(ItemError {
            id: uid.map(|uid| uid.to_string()),
            code: Some(ErrorCode::MessageUnreadable),
            error: format!("Cannot decode {} of the FETCH response", names.join(", ")),
            sources: Vec::new(),
        });
    }

    for _ in 0..skipped {
        errors.push(ItemError {
            id: None,
            code: Some(ErrorCode::MessageUnreadable),
            error: String::from("Cannot decode a line of the FETCH response"),
            sources: Vec::new(),
        });
    }

    Outcome {
        value: data,
        errors,
    }
}

/// The messages of a `FETCH` answer, by sequence number.
type FetchData = BTreeMap<NonZeroU32, Vec1<MessageDataItem<'static>>>;

/// Renders bytes as UTF-8, falling back to latin-1 when they are not.
fn bytes_to_string(bytes: &[u8]) -> String {
    from_utf8(bytes).map(str::to_string).unwrap_or_else(|_| {
        let mut out = String::with_capacity(bytes.len());
        for b in bytes {
            out.push(*b as char);
        }
        out
    })
}

/// The `SEARCH` keys of a unified filter, `ALL` when there is none, a
/// root `and` sent as the list of its keys.
fn search_keys(filter: Option<&SearchEmailsFilterQuery>) -> Result<Vec1<SearchKey<'static>>> {
    match filter {
        None => Ok(Vec1::from(SearchKey::All)),
        Some(filter) => match convert_filter(filter)? {
            SearchKey::And(keys) => Ok(keys),
            key => Ok(Vec1::from(key)),
        },
    }
}

/// The `SORT` criteria of a unified sort, `REVERSE DATE` when there is
/// none.
fn sort_criteria(sort: Option<&[SearchEmailsSorter]>) -> Vec1<SortCriterion> {
    let criteria: Vec<SortCriterion> = match sort {
        Some(chain) if !chain.is_empty() => chain.iter().map(convert_sorter).collect(),
        _ => vec![SortCriterion {
            reverse: true,
            key: SortKey::Date,
        }],
    };

    Vec1::try_from(criteria).expect("non-empty by construction")
}

/// Translates a unified filter into an IMAP search key, its negations
/// pushed down to the single keys.
///
/// `NOT` then only wraps a single key: iCloud reads `NOT OR a b` as all,
/// `NOT NOT a` as `NOT a`, and refuses `NOT (a b)`.
fn convert_filter(filter: &SearchEmailsFilterQuery) -> Result<SearchKey<'static>> {
    convert_filter_with(filter, false, true)
}

/// Translates `filter` or its negation; an instant is searched by its
/// [`InstantBand`] when `root` (on the root `and` chain), else refused.
fn convert_filter_with(
    filter: &SearchEmailsFilterQuery,
    negated: bool,
    root: bool,
) -> Result<SearchKey<'static>> {
    use SearchEmailsFilterQuery as Q;

    let key = match filter {
        Q::Not(inner) => return convert_filter_with(inner, !negated, false),
        Q::And(left, right) if !negated => {
            return Ok(and_key(
                convert_filter_with(left, false, root)?,
                convert_filter_with(right, false, root)?,
            ));
        }
        Q::And(left, right) => {
            return Ok(SearchKey::Or(
                Box::new(convert_filter_with(left, true, false)?),
                Box::new(convert_filter_with(right, true, false)?),
            ));
        }
        Q::Or(left, right) if !negated => {
            return Ok(SearchKey::Or(
                Box::new(convert_filter_with(left, false, false)?),
                Box::new(convert_filter_with(right, false, false)?),
            ));
        }
        Q::Or(left, right) => {
            return Ok(and_key(
                convert_filter_with(left, true, false)?,
                convert_filter_with(right, true, false)?,
            ));
        }
        Q::AfterInstant(_) | Q::BeforeInstant(_) if !root => {
            return Err(unsupported(
                filter,
                "IMAP searches days alone, so an instant holds on the chain of `and` from the root alone",
            ));
        }
        Q::AfterInstant(instant) => {
            SearchKey::SentSince(imap_date(InstantBand::of(instant).first)?)
        }
        Q::BeforeInstant(instant) => {
            SearchKey::SentBefore(imap_date(InstantBand::of(instant).end)?)
        }
        Q::Address(pattern) => return address_key(&pattern.text, negated),

        Q::Date(date) => SearchKey::SentOn(imap_date(*date)?),

        Q::AfterDate(date) => {
            let bumped = date.succ_opt().unwrap_or(*date);
            SearchKey::SentSince(imap_date(bumped)?)
        }

        Q::BeforeDate(date) => SearchKey::SentBefore(imap_date(*date)?),

        Q::From(pattern) => SearchKey::From(astring(&pattern.text)?),
        Q::To(pattern) => SearchKey::To(astring(&pattern.text)?),
        Q::Cc(pattern) => SearchKey::Cc(astring(&pattern.text)?),
        Q::Bcc(pattern) => SearchKey::Bcc(astring(&pattern.text)?),
        Q::Subject(pattern) => SearchKey::Subject(astring(&pattern.text)?),
        Q::Body(pattern) => SearchKey::Body(astring(&pattern.text)?),
        Q::Text(pattern) => SearchKey::Text(astring(&pattern.text)?),
        Q::MessageId(id) => message_id_key(id)?,
        Q::Attachment => {
            return Err(unsupported(
                filter,
                "IMAP SEARCH has no key for attachments",
            ));
        }
        Q::Flag(flag) => flag_key(flag)?,
    };

    if negated {
        Ok(SearchKey::Not(Box::new(key)))
    } else {
        Ok(key)
    }
}

/// The days whose messages may be sent on either side of an instant, a
/// `Date:` day being in its own offset (UTC-12:00 to UTC+14:00).
///
/// It runs from the day before the instant's UTC day to, excluded, the
/// second day after; a message dated outside lies on that side.
struct InstantBand {
    /// The first day of the band.
    first: chrono::NaiveDate,
    /// The day after its last.
    end: chrono::NaiveDate,
}

impl InstantBand {
    fn of(instant: &DateTime<FixedOffset>) -> Self {
        let day = instant.naive_utc().date();
        Self {
            first: day.pred_opt().unwrap_or(day),
            end: day.succ_opt().and_then(|day| day.succ_opt()).unwrap_or(day),
        }
    }
}

/// The instant clauses on the chain of `and` from the root, which a
/// message of their band is checked against once its date is fetched.
fn root_instants(filter: Option<&SearchEmailsFilterQuery>) -> Vec<&SearchEmailsFilterQuery> {
    match filter {
        Some(SearchEmailsFilterQuery::And(left, right)) => {
            let mut instants = root_instants(Some(left));
            instants.extend(root_instants(Some(right)));
            instants
        }
        Some(
            instant @ (SearchEmailsFilterQuery::AfterInstant(_)
            | SearchEmailsFilterQuery::BeforeInstant(_)),
        ) => vec![instant],
        _ => Vec::new(),
    }
}

/// The ids of the `message-id` clauses on the chain of `and` from the root,
/// which a fetched envelope is checked against.
fn root_message_ids(filter: Option<&SearchEmailsFilterQuery>) -> Vec<&str> {
    match filter {
        Some(SearchEmailsFilterQuery::And(left, right)) => {
            let mut ids = root_message_ids(Some(left));
            ids.extend(root_message_ids(Some(right)));
            ids
        }
        Some(SearchEmailsFilterQuery::MessageId(id)) => vec![id.as_str()],
        _ => Vec::new(),
    }
}

/// Joins two keys under `AND`, a side that is an `AND` already giving
/// its keys rather than a nested list.
fn and_key(left: SearchKey<'static>, right: SearchKey<'static>) -> SearchKey<'static> {
    let mut keys = Vec::new();

    for key in [left, right] {
        match key {
            SearchKey::And(inner) => keys.extend(inner.into_inner()),
            key => keys.push(key),
        }
    }

    SearchKey::And(Vec1::try_from(keys).expect("non-empty by construction"))
}

/// The `address` clause: an `OR` of `FROM`, `TO`, `CC` and `BCC`, or
/// negated, the four negated keys joined by `AND`.
fn address_key(pattern: &str, negated: bool) -> Result<SearchKey<'static>> {
    let keys = [
        SearchKey::From(astring(pattern)?),
        SearchKey::To(astring(pattern)?),
        SearchKey::Cc(astring(pattern)?),
        SearchKey::Bcc(astring(pattern)?),
    ];

    if negated {
        let keys = keys.map(|key| SearchKey::Not(Box::new(key)));
        let keys = Vec1::try_from(Vec::from(keys)).expect("non-empty by construction");
        return Ok(SearchKey::And(keys));
    }

    let [from, to, cc, bcc] = keys;
    let cc_or_bcc = SearchKey::Or(Box::new(cc), Box::new(bcc));
    let to_or_rest = SearchKey::Or(Box::new(to), Box::new(cc_or_bcc));
    Ok(SearchKey::Or(Box::new(from), Box::new(to_or_rest)))
}

/// The key of a `flag` clause, a keyword of the IANA registry going by
/// its canonical spelling: `flag junk` searches `$Junk`.
fn flag_key(flag: &Flag) -> Result<SearchKey<'static>> {
    let raw = match flag.iana() {
        Some(IanaFlag::Seen) => return Ok(SearchKey::Seen),
        Some(IanaFlag::Answered) => return Ok(SearchKey::Answered),
        Some(IanaFlag::Flagged) => return Ok(SearchKey::Flagged),
        Some(IanaFlag::Draft) => return Ok(SearchKey::Draft),
        Some(IanaFlag::Deleted) => return Ok(SearchKey::Deleted),
        Some(iana) => Flag::from_iana(iana).raw().to_owned(),
        None => flag.raw().to_owned(),
    };

    let keyword =
        Atom::try_from(raw.clone()).map_err(|_| anyhow!("Invalid IMAP keyword `{raw}`"))?;
    Ok(SearchKey::Keyword(keyword))
}

/// Translates one unified sorter into an IMAP sort criterion.
fn convert_sorter(sorter: &SearchEmailsSorter) -> SortCriterion {
    let SearchEmailsSorter(kind, order) = sorter;

    let key = match kind {
        SearchEmailsSorterKind::Date => SortKey::Date,
        SearchEmailsSorterKind::From => SortKey::From,
        SearchEmailsSorterKind::To => SortKey::To,
        SearchEmailsSorterKind::Subject => SortKey::Subject,
    };

    SortCriterion {
        reverse: matches!(order, SearchEmailsSorterOrder::Descending),
        key,
    }
}

/// Wraps a search pattern in an IMAP astring.
fn astring(pattern: &str) -> Result<AString<'static>> {
    AString::try_from(String::from(pattern))
        .map_err(|_| anyhow!("Invalid IMAP search pattern `{pattern}`"))
}

/// The `HEADER Message-ID` key of a bare id, sent in angle brackets.
///
/// RFC 3501 matches a substring, so the bracketed id matches where the
/// bare one does, and some servers (iCloud) match the whole value alone.
fn message_id_key(id: &str) -> Result<SearchKey<'static>> {
    Ok(SearchKey::Header(
        astring("Message-ID")?,
        astring(&format!("<{id}>"))?,
    ))
}

/// Converts a date into the IMAP wire date a search key takes.
fn imap_date(date: chrono::NaiveDate) -> Result<ImapNaiveDate> {
    ImapNaiveDate::try_from(date).map_err(|_| anyhow!("Invalid IMAP date `{date}`"))
}

/// Slices one page out of the sorted UIDs, keeping their order, beside
/// whether a page follows it.
///
/// A UID listed twice is kept at its first place: Fastmail can answer a
/// `SORT` under `OR` and `NOT` with one UID twice.
fn paginate_uids(
    uids: &[NonZeroU32],
    page: Option<u32>,
    page_size: Option<u32>,
) -> (Vec<u32>, bool) {
    let mut seen = BTreeSet::new();
    let uids: Vec<u32> = uids
        .iter()
        .map(|uid| uid.get())
        .filter(|uid| seen.insert(*uid))
        .collect();
    let total = uids.len();
    let more = page_follows(total as u64, page, page_size);
    let size = page_size.map(|n| n as usize);
    let start = ((page.unwrap_or(1).max(1) - 1) as usize).saturating_mul(size.unwrap_or(0));

    if start >= total {
        return (Vec::new(), more);
    }

    let end = match size {
        Some(n) => start.saturating_add(n).min(total),
        None => total,
    };

    (uids[start..end].to_vec(), more)
}

/// Reorders a `FETCH` response into the requested UID order, dropping the
/// UIDs the server skipped.
fn reorder_envelopes(
    data: BTreeMap<NonZeroU32, Vec1<MessageDataItem<'static>>>,
    order: &[u32],
) -> Vec<Envelope> {
    let by_uid: BTreeMap<u32, Envelope> = data
        .into_iter()
        .map(|(seq, items)| {
            let items = items.into_inner();
            let uid = items.iter().find_map(|item| match item {
                MessageDataItem::Uid(u) => Some(u.get()),
                _ => None,
            });
            let envelope = envelope_from(seq.get(), items);
            (uid.unwrap_or(seq.get()), envelope)
        })
        .collect();

    order
        .iter()
        .filter_map(|u| by_uid.get(u).cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use chrono::{DateTime, NaiveDate};
    use clap::ValueEnum;
    use io_pimdir::search::query::PimdirQuery;
    use jiff::tz::TimeZone;
    use pimalaya_cli::error::code_of;

    use io_imap::{
        client::error::ImapClientError,
        codec::{CommandCodec, ResponseCodec, decode::Decoder, encode::Encoder},
        send::{
            ImapCommandError, ImapCommandFailure, ImapCommandOutput, ImapFetchFailedItem,
            ImapFetchPartial, ImapStatusError,
        },
        types::{
            command::{Command, CommandBody},
            core::Atom,
            fetch::MessageDataItem,
            response::{Code, Data, Response, StatusKind},
            secret::Secret,
        },
    };

    use crate::{
        error::ErrorCode,
        imap::backend::{
            FetchData, SearchKey, body_structure_has_attachment, compute_window, convert_filter,
            envelope_from, fetched_messages, outside_uids, paginate_uids, root_message_ids,
            search_keys, status_refusal,
        },
        unified::email::{
            envelope::{Envelope, page_follows},
            search::{
                filter::query::SearchEmailsFilterQuery,
                query::{SearchEmailsOrder, SearchEmailsQuery},
            },
        },
    };

    #[test]
    fn copies_addresses_and_before_become_search_keys() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let before = convert_filter(&SearchEmailsFilterQuery::BeforeDate(day)).unwrap();
        let address = convert_filter(&SearchEmailsFilterQuery::Address("eve".into())).unwrap();

        assert!(matches!(before, SearchKey::SentBefore(_)));
        assert!(matches!(
            convert_filter(&SearchEmailsFilterQuery::Cc("c".into())).unwrap(),
            SearchKey::Cc(_)
        ));
        assert!(matches!(address, SearchKey::Or(..)));
    }

    /// Reads `text` as pimdir SEARCH §8, then an optional ` sort:<order>`,
    /// at 2026-11-21T12:00:00Z in UTC.
    fn search_query(text: &str) -> SearchEmailsQuery {
        let (text, order) = match text
            .rsplit_once(" sort:")
            .or(text.strip_prefix("sort:").map(|o| ("", o)))
        {
            Some((text, order)) => (
                text,
                Some(SearchEmailsOrder::from_str(order, false).unwrap()),
            ),
            None => (text, None),
        };
        let query = match text.trim().is_empty() {
            true => None,
            false => Some(PimdirQuery::parse(text).unwrap()),
        };
        SearchEmailsQuery::new(query, order, 1_795_262_400, TimeZone::UTC).unwrap()
    }

    /// The `UID SEARCH` line a query's filter is sent as.
    fn search_line(query: &str) -> String {
        let query = search_query(query);
        let criteria = search_keys(query.filter.as_ref()).unwrap();
        let body = CommandBody::Search {
            charset: None,
            criteria,
            uid: true,
        };
        let command = Command::new("A", body).unwrap();
        let bytes = CommandCodec::default().encode(&command).dump();
        String::from_utf8(bytes).unwrap().trim_end().to_owned()
    }

    #[test]
    fn negations_reach_single_keys_only() {
        assert_eq!(
            search_line("not (from:alice or from:bob)"),
            "A UID SEARCH NOT FROM alice NOT FROM bob",
        );
        assert_eq!(search_line("not not from:alice"), "A UID SEARCH FROM alice");
        assert_eq!(
            search_line("not (from:alice is:flagged)"),
            "A UID SEARCH OR NOT FROM alice NOT FLAGGED",
        );
        assert_eq!(
            search_line("not with:eve"),
            "A UID SEARCH NOT FROM eve NOT TO eve NOT CC eve NOT BCC eve",
        );
        assert_eq!(
            search_line("with:eve"),
            "A UID SEARCH OR FROM eve OR TO eve OR CC eve BCC eve",
        );
        assert_eq!(
            search_line("from:a not (subject:b or not (to:c cc:d))"),
            "A UID SEARCH FROM a NOT SUBJECT b TO c CC d",
        );
    }

    /// IMAP matches a substring: a prefix is sent as its stem, a phrase as
    /// one string.
    #[test]
    fn a_prefix_is_its_stem_and_a_phrase_one_string() {
        assert_eq!(search_line("subject:repo*"), "A UID SEARCH SUBJECT repo");
        assert_eq!(search_line("quart*"), "A UID SEARCH TEXT quart");
        assert_eq!(
            search_line("subject:\"report weekly\""),
            "A UID SEARCH SUBJECT \"report weekly\"",
        );
    }

    #[test]
    fn a_message_id_is_a_header_key_rechecked_on_the_root_chain() {
        assert_eq!(
            search_line("mid:<a@b.org> from:c"),
            "A UID SEARCH HEADER Message-ID <a@b.org> FROM c",
        );

        let query = search_query("mid:a@b.org (mid:c@d.org or from:e)");
        assert_eq!(root_message_ids(query.filter.as_ref()), ["a@b.org"]);
    }

    /// A `mid:` search sends the bracketed id, the form every server
    /// matches, whether the query brackets it or not.
    #[test]
    fn a_message_id_search_sends_the_bracketed_id() {
        for query in ["mid:a@b.org", "mid:<a@b.org>"] {
            assert_eq!(
                search_line(query),
                "A UID SEARCH HEADER Message-ID <a@b.org>",
                "{query}"
            );
        }
    }

    /// An instant on the root `and` chain is searched by its band, refused
    /// under `or` or `not`, where no check of the fetched dates holds.
    #[test]
    fn an_instant_is_searched_by_its_band_on_the_root_chain_alone() {
        assert_eq!(
            search_line("date:2026-11-14T10:00:01+01:00.. from:c"),
            "A UID SEARCH SENTSINCE \"13-Nov-2026\" FROM c",
        );
        assert_eq!(
            search_line("date:..2026-11-14T09:59:59+01:00"),
            "A UID SEARCH SENTBEFORE \"16-Nov-2026\"",
        );

        for query in [
            "date:2026-11-14T10:00:01Z.. or from:c",
            "not date:..2026-11-14T09:59:59Z",
        ] {
            let query = search_query(query);
            let err = search_keys(query.filter.as_ref()).unwrap_err();
            let code = code_of::<crate::error::ErrorCode>(&err);
            assert_eq!(code, Some(crate::error::ErrorCode::SearchUnsupported));
        }
    }

    #[test]
    fn a_uid_the_server_sorts_twice_is_listed_once() {
        let uids = [1, 1, 7, 3, 1].map(|uid| NonZeroU32::new(uid).unwrap());

        assert_eq!(paginate_uids(&uids, Some(1), Some(2)), (vec![1, 7], true));
        assert_eq!(paginate_uids(&uids, Some(2), Some(2)), (vec![3], false));
        assert_eq!(
            paginate_uids(&uids, Some(1), Some(3)),
            (vec![1, 7, 3], false)
        );
    }

    #[test]
    fn a_registry_keyword_is_searched_by_its_canonical_spelling() {
        assert_eq!(
            search_line("tag:important"),
            "A UID SEARCH KEYWORD $Important"
        );
        assert_eq!(search_line("tag:junk"), "A UID SEARCH KEYWORD $Junk");
        assert_eq!(
            search_line("tag:Forwarded"),
            "A UID SEARCH KEYWORD $Forwarded"
        );
        assert_eq!(search_line("tag:custom"), "A UID SEARCH KEYWORD custom");
    }

    #[test]
    fn an_attachment_clause_is_refused_with_its_code() {
        let err = convert_filter(&SearchEmailsFilterQuery::Attachment).unwrap_err();

        assert_eq!(
            code_of::<ErrorCode>(&err),
            Some(ErrorCode::SearchUnsupported)
        );
        assert!(err.to_string().contains("`has:attachment`"), "{err}");
    }

    #[test]
    fn an_envelope_reads_its_header_strings_as_message_read_does() {
        const LINE: &[u8] = b"* 1 FETCH (UID 7 ENVELOPE (NIL \
            \"=?UTF-8?Q?=F0=9F?= =?UTF-8?Q?=98=82?=\" \
            (({24}\r\n\x93Ann\x94 =?UTF-8?Q?=C3=A9?= NIL \"a\" \"example.org\")) \
            NIL NIL NIL NIL NIL NIL NIL))\r\n";

        let (_, response) = ResponseCodec::new().decode(LINE).unwrap();
        let Response::Data(Data::Fetch { items, .. }) = response else {
            panic!("not a FETCH answer");
        };
        let envelope = envelope_from(1, items.into_inner());

        assert_eq!(envelope.subject.as_deref(), Some("\u{1f602}"));
        assert_eq!(
            envelope.from[0].name.as_deref(),
            Some("\u{201c}Ann\u{201d} \u{e9}")
        );
        assert_eq!(envelope.from[0].email, "a@example.org");
    }

    /// ENVELOPE group markers (RFC 3501 §7.4.2) are no address: a group
    /// lists its members alone, an empty one none, as on Maildir and mbox.
    #[test]
    fn an_envelope_group_lists_its_members_alone() {
        const LINE: &[u8] = b"* 1 FETCH (UID 7 ENVELOPE (NIL NIL \
            ((NIL NIL \"a\" \"x.org\")) NIL NIL \
            ((NIL NIL \"undisclosed-recipients\" NIL)(NIL NIL NIL NIL)\
            (NIL NIL \"Team\" NIL)(\"Bob\" NIL \"b\" \"x.org\")(NIL NIL NIL NIL)) \
            NIL NIL NIL NIL))\r\n";

        let (_, response) = ResponseCodec::new().decode(LINE).unwrap();
        let Response::Data(Data::Fetch { items, .. }) = response else {
            panic!("not a FETCH answer");
        };
        let envelope = envelope_from(1, items.into_inner());

        let to: Vec<(Option<&str>, &str)> = envelope
            .to
            .iter()
            .map(|address| (address.name.as_deref(), address.email.as_str()))
            .collect();
        assert_eq!(to, [(Some("Bob"), "b@x.org")]);
    }

    /// What `hasAttachment` reads off an untagged `FETCH` answer.
    fn has_attachment(body_structure: &str) -> bool {
        let line = format!("* 1 FETCH (BODYSTRUCTURE {body_structure})\r\n");
        let (_, response) = ResponseCodec::new().decode(line.as_bytes()).unwrap();
        let Response::Data(Data::Fetch { items, .. }) = response else {
            panic!("not a FETCH answer: {line}");
        };
        let structure = items
            .as_ref()
            .iter()
            .find_map(|item| match item {
                MessageDataItem::BodyStructure(structure) => Some(structure),
                _ => None,
            })
            .unwrap();
        body_structure_has_attachment(structure)
    }

    /// The `FETCH` answer of `lines` as io-imap hands it over, beside the
    /// lines decoded in `partial` and the `skipped` ones that did not decode.
    fn fetch_output(
        lines: &[&'static str],
        partial: Vec<ImapFetchPartial>,
        skipped: usize,
    ) -> ImapCommandOutput<FetchData> {
        let mut data = FetchData::new();

        for line in lines {
            let (_, response) = ResponseCodec::new().decode(line.as_bytes()).unwrap();
            let Response::Data(Data::Fetch { seq, items }) = response else {
                panic!("not a FETCH answer: {line}");
            };
            data.insert(seq, items);
        }

        let raw = || Secret::new(Box::<[u8]>::from(b"* 9 FETCH (oops)\r\n".as_slice()));

        ImapCommandOutput {
            data,
            alerts: Vec::new(),
            skipped: (0..skipped).map(|_| raw()).collect(),
            partial,
        }
    }

    /// A line io-imap decoded in part, its `failed` items named.
    fn partial(seq: u32, uid: Option<u32>, failed: &str) -> ImapFetchPartial {
        ImapFetchPartial {
            seq: NonZeroU32::new(seq).unwrap(),
            uid: uid.and_then(NonZeroU32::new),
            failed: vec![ImapFetchFailedItem {
                name: String::from(failed),
                raw: Secret::new(Box::<[u8]>::from(failed.as_bytes())),
            }],
        }
    }

    /// A line decoded in part lists its message beside an item error; a
    /// line whose UID failed, or that does not scan, lists none.
    #[test]
    fn a_line_decoded_in_part_lists_its_message_beside_its_error() {
        let lines = [
            "* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n",
            "* 2 FETCH (UID 2 FLAGS ())\r\n",
            "* 3 FETCH (FLAGS ())\r\n",
        ];
        let failed = vec![
            partial(2, Some(2), "BODYSTRUCTURE"),
            partial(3, None, "UID"),
        ];
        let outcome = fetched_messages(fetch_output(&lines, failed, 1));

        let seqs: Vec<u32> = outcome.value.keys().map(|seq| seq.get()).collect();
        assert_eq!(seqs, [1, 2]);

        let errors: Vec<_> = outcome
            .errors
            .iter()
            .map(|error| (error.id.as_deref(), error.code, error.error.as_str()))
            .collect();
        let unreadable = Some(ErrorCode::MessageUnreadable);
        assert_eq!(
            errors,
            [
                (
                    Some("2"),
                    unreadable,
                    "Cannot decode BODYSTRUCTURE of the FETCH response"
                ),
                (None, unreadable, "Cannot decode UID of the FETCH response"),
                (
                    None,
                    unreadable,
                    "Cannot decode a line of the FETCH response"
                ),
            ]
        );
    }

    /// A refused `STATUS` of a missing mailbox is `mailbox-not-found`, any
    /// other refusal `mailbox-unreadable`, each naming the mailbox.
    #[test]
    fn a_refused_status_is_an_unreadable_mailbox() {
        let refused = |code: Option<Code<'static>>| {
            let status = ImapStatusError {
                kind: StatusKind::No,
                code,
                text: String::from("denied"),
            };

            ImapClientError::Command(ImapCommandError {
                command: "STATUS",
                failure: ImapCommandFailure::No(Box::new(status)),
            })
        };

        let error = status_refusal("Locked", refused(None));
        assert_eq!(error.id.as_deref(), Some("Locked"));
        assert_eq!(error.code, Some(ErrorCode::MailboxUnreadable));
        assert!(
            error.error.starts_with("Cannot count the messages"),
            "{error:?}"
        );

        let error = status_refusal("Gone", refused(Some(Code::TryCreate)));
        assert_eq!(error.id.as_deref(), Some("Gone"));
        assert_eq!(error.code, Some(ErrorCode::MailboxNotFound));
    }

    /// An instant keeps messages by their fetched dates: `after` 10:00 keeps
    /// those of 11:00 and 12:00, not 09:00 nor an undated one.
    #[test]
    fn an_instant_keeps_the_messages_on_its_side() {
        let envelope = |uid: &str, hour: Option<u32>| Envelope {
            id: String::from(uid),
            date: hour.map(|hour| {
                let date = format!("2026-11-14T{hour:02}:00:00+01:00");
                DateTime::parse_from_rfc3339(&date).unwrap()
            }),
            ..Envelope::default()
        };
        let envelopes = [
            envelope("1", Some(9)),
            envelope("2", Some(11)),
            envelope("3", Some(12)),
            envelope("4", None),
            envelope("x", Some(9)),
        ];
        let at = DateTime::parse_from_rfc3339("2026-11-14T10:00:01+01:00").unwrap();
        let after = SearchEmailsFilterQuery::AfterInstant(at);

        let outside = outside_uids(envelopes.clone(), &[&after]);
        let outside: Vec<u32> = outside.into_iter().map(NonZeroU32::get).collect();
        assert_eq!(outside, [1, 4]);

        let before = SearchEmailsFilterQuery::BeforeInstant(at);
        let outside = outside_uids(envelopes, &[&before]);
        let outside: Vec<u32> = outside.into_iter().map(NonZeroU32::get).collect();
        assert_eq!(outside, [2, 3, 4]);
    }

    /// A listing fetches the window counted back from the `EXISTS` of
    /// its `SELECT`, page 1 the most recent.
    #[test]
    fn a_listing_counts_the_mailbox_from_its_select() {
        assert_eq!(compute_window(3, Some(1), Some(2)).as_deref(), Some("2:3"));
        assert_eq!(compute_window(3, Some(2), Some(2)).as_deref(), Some("1:1"));
        assert_eq!(compute_window(3, None, None).as_deref(), Some("1:*"));
        assert_eq!(compute_window(3, Some(3), Some(2)), None);
        assert_eq!(compute_window(3, Some(1), Some(0)), None);
        assert_eq!(compute_window(0, Some(1), Some(2)), None);
    }

    /// A page reaching the last message of the `EXISTS` names no next
    /// page.
    #[test]
    fn a_page_reaching_the_last_message_has_no_next() {
        assert!(page_follows(4, Some(1), Some(2)));
        assert!(!page_follows(4, Some(2), Some(2)));
        assert!(!page_follows(4, Some(1), Some(4)));
        assert!(!page_follows(4, Some(3), Some(2)));
        assert!(!page_follows(4, None, None));
    }

    /// The `BODYSTRUCTURE` answers of Dovecot 2.4.5 for the unified
    /// attachment rows.
    mod attachment_rows {
        use super::has_attachment;

        const TEXT: &str =
            r#"("text" "plain" ("charset" "utf-8") NIL NIL "7bit" 5 0 NIL NIL NIL NIL)"#;

        #[test]
        fn a_part_disposed_as_attachment_counts() {
            assert!(has_attachment(&format!(
                r#"({TEXT}("application" "pdf" ("name" "a.pdf") NIL NIL "base64" 12 NIL ("attachment" ("filename" "a.pdf")) NIL NIL) "mixed" ("boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn a_single_binary_part_without_disposition_counts() {
            assert!(has_attachment(
                r#"("application" "pdf" ("name" "a.pdf") NIL NIL "base64" 14 NIL NIL NIL NIL)"#
            ));
        }

        #[test]
        fn an_attached_message_without_disposition_counts() {
            assert!(has_attachment(&format!(
                r#"({TEXT}("message" "rfc822" NIL NIL NIL "7bit" 44 (NIL "inner" ((NIL NIL "c" "example.org")) ((NIL NIL "c" "example.org")) ((NIL NIL "c" "example.org")) NIL NIL NIL NIL NIL) ("text" "plain" ("charset" "us-ascii") NIL NIL "7bit" 5 0 NIL NIL NIL NIL) 3 NIL NIL NIL NIL) "mixed" ("boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn a_binary_part_disposed_inline_does_not_count() {
            assert!(!has_attachment(&format!(
                r#"({TEXT}("application" "pdf" ("name" "a.pdf") NIL NIL "base64" 12 NIL ("inline" ("filename" "a.pdf")) NIL NIL) "mixed" ("boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn an_image_disposed_inline_does_not_count() {
            assert!(!has_attachment(
                r#"(("text" "html" ("charset" "utf-8") NIL NIL "7bit" 17 0 NIL NIL NIL NIL)("image" "png" NIL "<i>" NIL "base64" 12 NIL ("inline" NIL) NIL NIL) "related" ("boundary" "b") NIL NIL NIL)"#
            ));
        }

        #[test]
        fn a_text_part_disposed_as_attachment_counts() {
            assert!(has_attachment(&format!(
                r#"({TEXT}("text" "csv" ("name" "a.csv" "charset" "us-ascii") NIL NIL "7bit" 3 0 NIL ("attachment" ("filename" "a.csv")) NIL NIL) "mixed" ("boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn a_text_body_does_not_count() {
            assert!(!has_attachment(
                r#"("text" "plain" ("charset" "utf-8") NIL NIL "7bit" 7 1 NIL NIL NIL NIL)"#
            ));
        }

        #[test]
        fn the_bodies_of_an_alternative_do_not_count() {
            assert!(!has_attachment(&format!(
                r#"({TEXT}("text" "html" ("charset" "utf-8") NIL NIL "7bit" 12 0 NIL NIL NIL NIL) "alternative" ("boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn an_image_named_by_a_content_id_does_not_count() {
            assert!(!has_attachment(
                r#"(("text" "html" ("charset" "utf-8") NIL NIL "7bit" 17 0 NIL NIL NIL NIL)("image" "png" NIL "<i>" NIL "base64" 12 NIL NIL NIL NIL) "related" ("boundary" "b") NIL NIL NIL)"#
            ));
        }

        #[test]
        fn a_bare_image_counts() {
            assert!(has_attachment(&format!(
                r#"({TEXT}("image" "png" ("name" "a.png") NIL NIL "base64" 12 NIL NIL NIL NIL) "mixed" ("boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn a_bare_signature_does_not_count() {
            assert!(!has_attachment(&format!(
                r#"({TEXT}("application" "pgp-signature" ("name" "signature.asc") NIL NIL "7bit" 29 NIL NIL NIL NIL) "signed" ("protocol" "application/pgp-signature" "micalg" "pgp-sha256" "boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn a_signature_disposed_as_attachment_does_not_count() {
            assert!(!has_attachment(&format!(
                r#"({TEXT}("application" "pkcs7-signature" ("name" "smime.p7s") NIL NIL "base64" 12 NIL ("attachment" ("filename" "smime.p7s")) NIL NIL) "signed" ("protocol" "application/pkcs7-signature" "micalg" "sha-256" "boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn an_attachment_under_a_signature_counts() {
            assert!(has_attachment(&format!(
                r#"(({TEXT}("application" "pdf" ("name" "a.pdf") NIL NIL "base64" 12 NIL ("attachment" ("filename" "a.pdf")) NIL NIL) "mixed" ("boundary" "c") NIL NIL NIL)("application" "pgp-signature" ("name" "signature.asc") NIL NIL "7bit" 29 NIL NIL NIL NIL) "signed" ("protocol" "application/pgp-signature" "micalg" "pgp-sha256" "boundary" "b") NIL NIL NIL)"#
            )));
        }

        #[test]
        fn the_parts_of_an_encrypted_message_do_not_count() {
            assert!(!has_attachment(
                r#"(("application" "pgp-encrypted" NIL NIL NIL "7bit" 10 NIL NIL NIL NIL)("application" "octet-stream" NIL NIL NIL "7bit" 27 NIL NIL NIL NIL) "encrypted" ("protocol" "application/pgp-encrypted" "boundary" "b") NIL NIL NIL)"#
            ));
        }

        #[test]
        fn an_unknown_disposition_counts() {
            assert!(has_attachment(&format!(
                r#"({TEXT}("text" "plain" ("charset" "us-ascii") NIL NIL "7bit" 3 0 NIL ("x-foo" NIL) NIL NIL) "mixed" ("boundary" "b") NIL NIL NIL)"#
            )));
        }

        /// Dovecot answers an empty type for a `Content-Type` it cannot read.
        #[test]
        fn an_invalid_content_type_reads_as_text() {
            assert!(!has_attachment(&format!(
                r#"({TEXT}("" "" NIL NIL NIL "base64" 12 NIL NIL NIL NIL) "mixed" ("boundary" "b") NIL NIL NIL)"#
            )));
        }

        /// RFC 3501 lets a server omit the extension data; a part then
        /// has no disposition to read.
        #[test]
        fn a_part_without_extension_data_reads_as_having_no_disposition() {
            assert!(has_attachment(
                r#"("application" "pdf" NIL NIL NIL "base64" 14)"#
            ));
            assert!(!has_attachment(r#"("text" "csv" NIL NIL NIL "7bit" 3 0)"#));
        }

        #[test]
        fn a_multipart_sent_as_a_single_part_does_not_count() {
            assert!(!has_attachment(
                r#"("multipart" "mixed" NIL NIL NIL "7bit" 3)"#
            ));
        }

        /// RFC 3501 leaves the case of the media type to the server.
        #[test]
        fn the_case_of_the_media_type_does_not_matter() {
            assert!(!has_attachment(
                r#"("TEXT" "PLAIN" ("CHARSET" "UTF-8") NIL NIL "7BIT" 7 1 NIL NIL NIL NIL)"#
            ));
            assert!(has_attachment(
                r#"("APPLICATION" "PDF" NIL NIL NIL "BASE64" 14 NIL NIL NIL NIL)"#
            ));
            assert!(!has_attachment(
                r#"("APPLICATION" "PDF" NIL NIL NIL "BASE64" 14 NIL ("INLINE" NIL) NIL NIL)"#
            ));
        }
    }

    /// A plain `LIST` row carrying a special-use attribute gives its role,
    /// `INBOX` its own, and the other attributes none.
    #[test]
    fn a_special_use_attribute_gives_the_role() {
        use io_imap::types::{flag::FlagNameAttribute, mailbox::Mailbox as ImapMailbox};

        use crate::unified::email::mailbox::MailboxRole;

        let row = |name: &str, attrs: &[&str]| {
            let attrs = attrs
                .iter()
                .map(|attr| FlagNameAttribute::from(Atom::try_from(attr.to_string()).unwrap()))
                .collect();
            (
                ImapMailbox::try_from(name.to_string()).unwrap(),
                None,
                attrs,
            )
        };

        let role = |name, attrs| super::mailbox_from(row(name, attrs)).role;

        assert_eq!(role("INBOX", &[]), Some(MailboxRole::Inbox));
        assert_eq!(
            role("Deleted Messages", &["HasNoChildren", "Trash"]),
            Some(MailboxRole::Trash)
        );
        assert_eq!(role("Sent Messages", &["Sent"]), Some(MailboxRole::Sent));
        assert_eq!(role("Lists", &["HasChildren", "Subscribed"]), None);
    }
}
