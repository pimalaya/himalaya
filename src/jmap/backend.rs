//! # JMAP backend
//!
//! The JMAP adapter of the unified client, glue over the
//! io-jmap client [`JmapClient`] wraps.
//!
//! The unified mailbox argument is always an opaque JMAP id, the client
//! having mapped human names up front with
//! [`JmapClient::resolve_mailbox_id`], so nothing here resolves a name.

use anyhow::Result;
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveTime, TimeDelta};
use io_jmap::{
    client::JmapRun,
    rfc8620::{filter::JmapFilter, get::JmapUnparsed},
    rfc8621::{
        email::{
            JmapEmail, JmapEmailAddress, JmapEmailProperty,
            query::{
                JmapEmailComparator, JmapEmailFilter, JmapEmailQueryOptions, JmapEmailQueryOutput,
                JmapEmailSortProperty,
            },
        },
        mailbox::{JmapMailbox, get::JmapMailboxGetOptions},
        vacation_response::{JMAP_VACATION_RESPONSE_CAPABILITY, set::JmapVacationResponseUpdate},
    },
};
use pimalaya_cli::sanitize;

use crate::{
    error::{ErrorCode, ItemError},
    jmap::client::JmapClient,
    unified::{
        capability,
        email::{
            address::Address,
            envelope::{Envelope, EnvelopePage, normalize_message_id, page_follows},
            flag::{Flag, IanaFlag},
            mailbox::{Mailbox, MailboxRole},
            outcome::Outcome,
            search::{
                filter::query::SearchEmailsFilterQuery,
                query::SearchEmailsQuery,
                sort::query::{
                    SearchEmailsSorter, SearchEmailsSorterKind, SearchEmailsSorterOrder,
                },
            },
            vacation::{Vacation, VacationPatch, format_date, normalize_date},
        },
    },
};

impl JmapClient {
    /// Lists every mailbox in the primary mail account. JMAP returns
    /// counts inline, surfaced only when `with_counts` is set.
    ///
    /// A mailbox that does not deserialize is an item error.
    pub fn list_mailboxes(&mut self, with_counts: bool) -> Result<Outcome<Vec<Mailbox>>> {
        let output = self.app.jmap_mailbox_get(
            &mut self.state,
            JmapMailboxGetOptions {
                ids: None,
                properties: None,
            },
        )?;

        let mailboxes = output
            .mailboxes
            .into_iter()
            .map(|mailbox| mailbox_from(mailbox, with_counts))
            .collect();

        Ok(Outcome {
            value: mailboxes,
            errors: unparsed(output.unparsed, ErrorCode::MailboxUnreadable),
        })
    }

    /// Lists envelopes from `mailbox` (a JMAP mailbox id), newest `sentAt`
    /// first, batching `Email/query` + `Email/get` in one round-trip.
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

    /// Lists envelopes as [`Self::list_envelopes`] does, beside the `total`
    /// the same `Email/query` computes.
    pub fn list_envelopes_counted(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<(Outcome<EnvelopePage>, Option<u64>)> {
        let query = envelope_query(mailbox, page, page_size);
        let output = self.app.jmap_email_query(&mut self.state, query)?;

        let total = output.total;
        let more = query_follows(&output, page, page_size);
        let envelopes = output.emails.into_iter().map(envelope_from).collect();

        let listed = Outcome {
            value: EnvelopePage { envelopes, more },
            errors: unparsed(output.unparsed, ErrorCode::MessageUnreadable),
        };

        Ok((listed, total))
    }

    /// Searches a mailbox with an `Email/query` chained into an
    /// `Email/get`.
    ///
    /// A date clause over-approximates on the wire, JMAP filtering
    /// `receivedAt` where the unified query means `sentAt`, so it is
    /// rechecked client-side and the page is cut after that trim.
    pub fn search_envelopes(
        &mut self,
        mailbox: &str,
        query: Option<&SearchEmailsQuery>,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<Outcome<EnvelopePage>> {
        let Converted {
            filter,
            sort,
            post_filters,
        } = build(query, mailbox.to_string());

        let paginate_client_side = !post_filters.is_empty();
        let (position, limit) = if paginate_client_side {
            (None, None)
        } else {
            compute_position_limit(page, page_size)
        };

        let output = self.app.jmap_email_query(
            &mut self.state,
            JmapEmailQueryOptions {
                filter: Some(filter),
                sort: Some(sort),
                position,
                limit,
                calculate_total: !paginate_client_side,
                properties: Some(envelope_properties()),
                ..Default::default()
            },
        )?;

        let mut more = query_follows(&output, page, page_size);
        let mut envelopes: Vec<Envelope> = output.emails.into_iter().map(envelope_from).collect();
        let mut errors = unparsed(output.unparsed, ErrorCode::MessageUnreadable);
        if paginate_client_side {
            envelopes.retain(|envelope| post_match(envelope, &post_filters));
            more = page_follows(envelopes.len() as u64, page, page_size);
            envelopes = paginate(envelopes, page, page_size);

            if page.unwrap_or(1) > 1 {
                errors.clear();
            }
        }

        Ok(Outcome {
            value: EnvelopePage { envelopes, more },
            errors,
        })
    }

    /// Reads the auto-reply (`VacationResponse/get`), the default one
    /// when the server holds none.
    ///
    /// A server whose session lacks `urn:ietf:params:jmap:vacationresponse`
    /// (RFC 8621 section 8) is refused under `capability-missing`: the
    /// dynamic tier of `vacation`.
    pub fn get_vacation(&mut self) -> Result<Vacation> {
        self.require_vacation()?;

        let Some(vacation) = self.app.jmap_vacation_response_get(&mut self.state)? else {
            return Ok(Vacation::default());
        };

        Ok(Vacation {
            enabled: vacation.is_enabled,
            start: vacation.from_date.map(normalize_date),
            end: vacation.to_date.map(normalize_date),
            subject: vacation.subject,
            text: vacation.text_body,
            html: vacation.html_body,
        })
    }

    /// Changes what `patch` names of the auto-reply
    /// (`VacationResponse/set`), returning it as it then stands.
    pub fn set_vacation(&mut self, patch: VacationPatch) -> Result<Vacation> {
        self.require_vacation()?;

        let update = JmapVacationResponseUpdate {
            is_enabled: patch.enabled,
            from_date: patch.from.map(|date| date.map(format_date)),
            to_date: patch.to.map(|date| date.map(format_date)),
            subject: patch.subject,
            text_body: patch.text,
            html_body: patch.html,
        };

        self.app
            .jmap_vacation_response_set(&mut self.state, update)?;
        self.get_vacation()
    }

    /// Refuses the auto-reply on a server not advertising it.
    fn require_vacation(&mut self) -> Result<()> {
        let served = self.state.session.as_ref().is_some_and(|session| {
            session
                .capabilities
                .contains_key(JMAP_VACATION_RESPONSE_CAPABILITY)
        });

        if !served {
            return Err(capability::missing(
                "Cannot `vacation` over jmap: the server does not advertise \
                 `urn:ietf:params:jmap:vacationresponse`",
            ));
        }

        Ok(())
    }
}

/// The `Email/query` of a listing of `mailbox`: the newest first, the
/// window of `page`, its total and the envelope properties.
fn envelope_query(
    mailbox: &str,
    page: Option<u32>,
    page_size: Option<u32>,
) -> JmapEmailQueryOptions {
    let (position, limit) = compute_position_limit(page, page_size);
    let filter = JmapEmailFilter {
        in_mailbox: Some(mailbox.to_string()),
        ..Default::default()
    };

    JmapEmailQueryOptions {
        filter: Some(JmapFilter::from(filter)),
        sort: Some(vec![sent_at_desc()]),
        position,
        limit,
        calculate_total: true,
        properties: Some(envelope_properties()),
        ..Default::default()
    }
}

/// The item error of each id a get's server did not find, coded `code`.
pub(crate) fn not_found_errors(ids: Vec<String>, code: ErrorCode) -> Vec<ItemError> {
    let error = |id| ItemError {
        id: Some(id),
        code: Some(code),
        error: String::from("The JMAP server found no object with this id"),
        sources: Vec::new(),
    };

    ids.into_iter().map(error).collect()
}

/// The item error of each object a get could not deserialize, coded
/// `code`.
fn unparsed(objects: Vec<JmapUnparsed>, code: ErrorCode) -> Vec<ItemError> {
    objects
        .into_iter()
        .map(|object| ItemError {
            id: object.id,
            code: Some(code),
            error: String::from("Cannot read the object the JMAP server answered"),
            sources: vec![sanitize::text(&object.error).into_owned()],
        })
        .collect()
}

/// Converts a JMAP mailbox into the unified [`Mailbox`] shape.
fn mailbox_from(mailbox: JmapMailbox, with_counts: bool) -> Mailbox {
    Mailbox {
        id: mailbox.id.unwrap_or_default(),
        name: mailbox.name.unwrap_or_default(),
        role: mailbox
            .role
            .map(|role| MailboxRole::parse(&role.to_string())),
        total: with_counts.then_some(u64::from(mailbox.total_emails)),
        unread: with_counts.then_some(u64::from(mailbox.unread_emails)),
    }
}

/// Maps a unified [`Flag`] to its JMAP keyword (RFC 8621 §4.1.1).
fn keyword_from(flag: &Flag) -> String {
    match flag.iana() {
        Some(IanaFlag::Seen) => "$seen".into(),
        Some(IanaFlag::Answered) => "$answered".into(),
        Some(IanaFlag::Flagged) => "$flagged".into(),
        Some(IanaFlag::Draft) => "$draft".into(),
        Some(IanaFlag::Deleted) => "$deleted".into(),
        Some(IanaFlag::Forwarded) => "$forwarded".into(),
        Some(IanaFlag::Junk) => "$junk".into(),
        Some(IanaFlag::NotJunk) => "$notjunk".into(),
        Some(IanaFlag::Phishing) => "$phishing".into(),
        Some(IanaFlag::Important) => "$important".into(),
        Some(IanaFlag::MdnSent) => "$mdnsent".into(),
        None => flag.raw().to_string(),
    }
}

/// `Email/get` properties for an [`Envelope`]; uses `sentAt`
/// (author-claimed Date:) for cross-backend consistency.
fn envelope_properties() -> Vec<JmapEmailProperty> {
    vec![
        JmapEmailProperty::Id,
        JmapEmailProperty::Keywords,
        JmapEmailProperty::Subject,
        JmapEmailProperty::From,
        JmapEmailProperty::To,
        JmapEmailProperty::SentAt,
        JmapEmailProperty::Size,
        JmapEmailProperty::HasAttachment,
        JmapEmailProperty::MessageId,
        JmapEmailProperty::InReplyTo,
    ]
}

/// Translates 1-indexed `(page, page_size)` to JMAP `(position, limit)`.
fn compute_position_limit(page: Option<u32>, page_size: Option<u32>) -> (Option<u64>, Option<u64>) {
    let Some(size) = page_size else {
        return (None, None);
    };
    let page = page.unwrap_or(1).max(1);
    let position = u64::from(page - 1).saturating_mul(u64::from(size));
    (Some(position), Some(u64::from(size)))
}

/// Whether a page follows the one an `Email/query` answered: below its
/// `total`, else while the page came back full.
fn query_follows(output: &JmapEmailQueryOutput, page: Option<u32>, page_size: Option<u32>) -> bool {
    let listed = output.emails.len() + output.unparsed.len() + output.not_found.len();
    let Some(size) = page_size else {
        return false;
    };

    let page = page.unwrap_or(1);
    query_page_follows(output.total, listed, page.into(), size.into())
}

/// Whether a page follows: below the `total`, else while the page came back
/// full; never for a page size of 0.
pub(crate) fn query_page_follows(total: Option<u64>, listed: usize, page: u64, size: u64) -> bool {
    if size == 0 {
        return false;
    }

    match total {
        Some(total) => page.max(1).saturating_mul(size) < total,
        None => listed as u64 >= size,
    }
}

/// Folds a JMAP email object into the unified [`Envelope`] shape.
///
/// The first non-empty `messageId` entry is canonical, RFC 5322 allowing
/// several header instances.
pub(crate) fn envelope_from(email: JmapEmail) -> Envelope {
    let id = email.id.unwrap_or_default();
    let flags = email
        .keywords
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(keyword, set)| set.then(|| Flag::from_raw(keyword)))
        .collect();
    let subject = email.subject;
    let from = email
        .from
        .unwrap_or_default()
        .into_iter()
        .map(address_from)
        .collect();
    let to = email
        .to
        .unwrap_or_default()
        .into_iter()
        .map(address_from)
        .collect();
    let date = email.sent_at.as_deref().and_then(parse_rfc3339);
    let size = email.size;
    let has_attachment = email.has_attachment;
    let message_id = email
        .message_id
        .and_then(|ids| ids.into_iter().find_map(|s| normalize_message_id(&s)));
    let in_reply_to = email
        .in_reply_to
        .unwrap_or_default()
        .iter()
        .filter_map(|id| normalize_message_id(id))
        .collect();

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

fn address_from(addr: JmapEmailAddress) -> Address {
    Address {
        name: addr.name,
        email: addr.email,
    }
}

pub(crate) fn parse_rfc3339(raw: &str) -> Option<DateTime<FixedOffset>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed).ok()
}

/// Residual client-side predicate left after the JMAP filter ran.
enum PostFilter {
    Date(NaiveDate),
    AfterDate(NaiveDate),
    BeforeDate(NaiveDate),
    AfterInstant(DateTime<FixedOffset>),
    BeforeInstant(DateTime<FixedOffset>),
}

/// JMAP-side filter + sort, plus the residual client-side predicates.
struct Converted {
    filter: JmapFilter<JmapEmailFilter>,
    sort: Vec<JmapEmailComparator>,
    post_filters: Vec<PostFilter>,
}

/// Converts `query` into JMAP primitives, AND-scoped to `mailbox_id`.
fn build(query: Option<&SearchEmailsQuery>, mailbox_id: String) -> Converted {
    let mailbox_scope = JmapFilter::Condition(JmapEmailFilter {
        in_mailbox: Some(mailbox_id),
        ..Default::default()
    });

    let mut post_filters = Vec::new();
    let user_filter = query
        .and_then(|q| q.filter.as_ref())
        .map(|filter| convert_filter(filter, Some(&mut post_filters)));

    let filter = match user_filter {
        Some(user_filter) => JmapFilter::and(vec![mailbox_scope, user_filter]),
        None => mailbox_scope,
    };

    let sort = query
        .and_then(|q| q.sort.as_deref())
        .filter(|chain| !chain.is_empty())
        .map(|chain| chain.iter().map(convert_sorter).collect())
        .unwrap_or_else(|| vec![sent_at_desc()]);

    Converted {
        filter,
        sort,
        post_filters,
    }
}

/// Recursively translates `node` into a JMAP filter tree.
///
/// JMAP dates read the received-at, unified clauses the sent-at: on the root
/// `and` chain a date leaf widens to its day's earliest instant in any
/// offset and pushes a [`PostFilter`]; under `or`/`not` it reads received-at.
fn convert_filter(
    node: &SearchEmailsFilterQuery,
    mut post_filters: Option<&mut Vec<PostFilter>>,
) -> JmapFilter<JmapEmailFilter> {
    use SearchEmailsFilterQuery as Q;

    match node {
        Q::And(left, right) => JmapFilter::and(vec![
            convert_filter(left, post_filters.as_deref_mut()),
            convert_filter(right, post_filters),
        ]),
        Q::Or(left, right) => JmapFilter::or(vec![
            convert_filter(left, None),
            convert_filter(right, None),
        ]),
        Q::Not(inner) => JmapFilter::not(vec![convert_filter(inner, None)]),

        Q::Text(text) => condition(JmapEmailFilter {
            text: Some(text.text.clone()),
            ..Default::default()
        }),
        Q::From(pattern) => condition(JmapEmailFilter {
            from: Some(pattern.text.clone()),
            ..Default::default()
        }),
        Q::To(pattern) => condition(JmapEmailFilter {
            to: Some(pattern.text.clone()),
            ..Default::default()
        }),
        Q::Cc(pattern) => condition(JmapEmailFilter {
            cc: Some(pattern.text.clone()),
            ..Default::default()
        }),
        Q::Bcc(pattern) => condition(JmapEmailFilter {
            bcc: Some(pattern.text.clone()),
            ..Default::default()
        }),
        Q::Address(pattern) => JmapFilter::or(vec![
            condition(JmapEmailFilter {
                from: Some(pattern.text.clone()),
                ..Default::default()
            }),
            condition(JmapEmailFilter {
                to: Some(pattern.text.clone()),
                ..Default::default()
            }),
            condition(JmapEmailFilter {
                cc: Some(pattern.text.clone()),
                ..Default::default()
            }),
            condition(JmapEmailFilter {
                bcc: Some(pattern.text.clone()),
                ..Default::default()
            }),
        ]),
        Q::Subject(pattern) => condition(JmapEmailFilter {
            subject: Some(pattern.text.clone()),
            ..Default::default()
        }),
        Q::Body(pattern) => condition(JmapEmailFilter {
            body: Some(pattern.text.clone()),
            ..Default::default()
        }),
        Q::Flag(flag) => condition(JmapEmailFilter {
            has_keyword: Some(keyword_from(flag)),
            ..Default::default()
        }),
        Q::Attachment => condition(JmapEmailFilter {
            has_attachment: Some(true),
            ..Default::default()
        }),
        Q::MessageId(_) => JmapFilter::not(vec![condition(JmapEmailFilter::default())]),

        Q::Date(target) => match post_filters {
            Some(post_filters) => {
                post_filters.push(PostFilter::Date(*target));
                condition(JmapEmailFilter {
                    after: Some(earliest_start(*target)),
                    ..Default::default()
                })
            }
            None => condition(JmapEmailFilter {
                after: Some(utc_midnight(*target)),
                before: Some(utc_midnight(next_day(*target))),
                ..Default::default()
            }),
        },
        Q::AfterDate(target) => match post_filters {
            Some(post_filters) => {
                post_filters.push(PostFilter::AfterDate(*target));
                condition(JmapEmailFilter {
                    after: Some(earliest_start(next_day(*target))),
                    ..Default::default()
                })
            }
            None => condition(JmapEmailFilter {
                after: Some(utc_midnight(next_day(*target))),
                ..Default::default()
            }),
        },
        Q::BeforeDate(target) => match post_filters {
            Some(post_filters) => {
                post_filters.push(PostFilter::BeforeDate(*target));
                condition(JmapEmailFilter::default())
            }
            None => condition(JmapEmailFilter {
                before: Some(utc_midnight(*target)),
                ..Default::default()
            }),
        },
        Q::AfterInstant(target) => {
            if let Some(post_filters) = post_filters {
                post_filters.push(PostFilter::AfterInstant(*target));
            }
            condition(JmapEmailFilter {
                after: Some(utc_instant(target)),
                ..Default::default()
            })
        }
        Q::BeforeInstant(target) => match post_filters {
            Some(post_filters) => {
                post_filters.push(PostFilter::BeforeInstant(*target));
                condition(JmapEmailFilter::default())
            }
            None => condition(JmapEmailFilter {
                before: Some(utc_instant(target)),
                ..Default::default()
            }),
        },
    }
}

/// Wraps one filter condition.
fn condition(filter: JmapEmailFilter) -> JmapFilter<JmapEmailFilter> {
    JmapFilter::Condition(filter)
}

/// The day after `date`, `date` itself at the end of the calendar.
fn next_day(date: NaiveDate) -> NaiveDate {
    date.succ_opt().unwrap_or(date)
}

/// True when `envelope` matches every residual predicate.
fn post_match(envelope: &Envelope, post_filters: &[PostFilter]) -> bool {
    post_filters.iter().all(|post_filter| {
        let Some(sent_at) = envelope.date else {
            return false;
        };
        let sent = sent_at.date_naive();

        match post_filter {
            PostFilter::Date(target) => sent == *target,
            PostFilter::AfterDate(target) => sent > *target,
            PostFilter::BeforeDate(target) => sent < *target,
            PostFilter::AfterInstant(target) => sent_at > *target,
            PostFilter::BeforeInstant(target) => sent_at < *target,
        }
    })
}

fn sent_at_desc() -> JmapEmailComparator {
    JmapEmailComparator {
        property: JmapEmailSortProperty::SentAt,
        is_ascending: Some(false),
        collation: None,
        keyword: None,
    }
}

fn convert_sorter(sorter: &SearchEmailsSorter) -> JmapEmailComparator {
    let SearchEmailsSorter(kind, order) = sorter;

    let property = match kind {
        SearchEmailsSorterKind::Date => JmapEmailSortProperty::SentAt,
        SearchEmailsSorterKind::From => JmapEmailSortProperty::From,
        SearchEmailsSorterKind::To => JmapEmailSortProperty::To,
        SearchEmailsSorterKind::Subject => JmapEmailSortProperty::Subject,
    };

    JmapEmailComparator {
        property,
        is_ascending: Some(!matches!(order, SearchEmailsSorterOrder::Descending)),
        collation: None,
        keyword: None,
    }
}

fn paginate(envelopes: Vec<Envelope>, page: Option<u32>, page_size: Option<u32>) -> Vec<Envelope> {
    let total = envelopes.len();
    let size = page_size.map(|n| n as usize);
    let start = ((page.unwrap_or(1).max(1) - 1) as usize).saturating_mul(size.unwrap_or(0));

    if start >= total {
        return Vec::new();
    }

    let end = match size {
        Some(n) => start.saturating_add(n).min(total),
        None => total,
    };

    envelopes[start..end].to_vec()
}

fn utc_midnight(date: NaiveDate) -> String {
    format!(
        "{:04}-{:02}-{:02}T00:00:00Z",
        date.year(),
        date.month(),
        date.day()
    )
}

/// `instant` as a JMAP UTCDate.
fn utc_instant(instant: &DateTime<FixedOffset>) -> String {
    instant.naive_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// The first instant of `date` in any offset, UTC+14:00 being the
/// easternmost: 10:00 UTC the day before.
fn earliest_start(date: NaiveDate) -> String {
    let start = date.and_time(NaiveTime::MIN) - TimeDelta::hours(14);
    start.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::DateTime;
    use clap::ValueEnum;
    use io_jmap::rfc8620::filter::JmapFilterOperatorKind;
    use io_pimdir::search::query::PimdirQuery;
    use jiff::tz::TimeZone;
    use serde_json::json;

    use crate::{
        error::ErrorCode,
        jmap::backend::*,
        unified::email::{
            envelope::Envelope,
            search::query::{SearchEmailsOrder, SearchEmailsQuery},
        },
    };

    fn sent_on(date: &str) -> Envelope {
        Envelope {
            id: String::from("1"),
            message_id: None,
            in_reply_to: Vec::new(),
            flags: Default::default(),
            subject: None,
            from: Vec::new(),
            to: Vec::new(),
            date: DateTime::parse_from_rfc3339(date).ok(),
            size: None,
            has_attachment: None,
        }
    }

    /// Reads a query: pimdir SEARCH section 8, then an optional
    /// ` sort:<order>`, at 2026-11-21T12:00:00Z in UTC.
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

    fn rechecked(query: &str, envelope: &Envelope) -> bool {
        let query = search_query(query);
        let converted = build(Some(&query), String::from("inbox"));
        post_match(envelope, &converted.post_filters)
    }

    /// JMAP matches text as the server defines it: a prefix is sent as its
    /// stem, a phrase as one string.
    #[test]
    fn a_prefix_is_its_stem_and_a_phrase_one_string() {
        let subject = |query: &str| {
            let query = search_query(query);
            match convert_filter(query.filter.as_ref().unwrap(), None) {
                JmapFilter::Condition(condition) => condition.subject,
                other => panic!("{other:?}"),
            }
        };

        assert_eq!(subject("subject:repo*").as_deref(), Some("repo"));
        assert_eq!(
            subject("subject:\"report weekly\"").as_deref(),
            Some("report weekly")
        );
    }

    #[test]
    fn a_negated_date_clause_is_not_rechecked_as_a_positive_one() {
        let december = sent_on("2025-12-01T10:00:00+00:00");

        assert!(rechecked("not date:2026-01-02..", &december));
        assert!(rechecked("date:2026-01-01 or subject:x", &december));
    }

    /// Whether a server holding `received` as the received-at answers
    /// `filter`, reading its `after` and `before` bounds alone.
    fn received_matches(filter: &JmapFilter<JmapEmailFilter>, received: &str) -> bool {
        let instant = |text: &str| DateTime::parse_from_rfc3339(text).unwrap();

        match filter {
            JmapFilter::Condition(condition) => {
                let received = instant(received);
                let after = condition.after.as_deref().map(instant);
                let before = condition.before.as_deref().map(instant);
                after.is_none_or(|after| received >= after)
                    && before.is_none_or(|before| received < before)
            }
            JmapFilter::Operator(op) => {
                let mut matched = op.conditions.iter().map(|c| received_matches(c, received));
                match op.operator {
                    JmapFilterOperatorKind::And => matched.all(|m| m),
                    JmapFilterOperatorKind::Or => matched.any(|m| m),
                    JmapFilterOperatorKind::Not => !matched.any(|m| m),
                }
            }
        }
    }

    /// On the `and` chain an instant bounds the received-at from below and
    /// is re-checked on the sent-at; under `or` it reads received-at alone.
    ///
    /// A message sent east of UTC is received the day before in UTC, so the
    /// wire keeps it for the residual to judge.
    #[test]
    fn an_instant_bounds_the_received_at_and_rechecks_the_sent_at() {
        let before = sent_on("2026-11-14T09:59:59+01:00");
        let after = sent_on("2026-11-14T10:00:01+01:00");

        assert!(!rechecked("date:2026-11-14T10:00:01+01:00..", &before));
        assert!(rechecked("date:2026-11-14T10:00:01+01:00..", &after));
        assert!(rechecked("date:..2026-11-14T09:59:59+01:00", &before));
        assert!(!rechecked("date:..2026-11-14T09:59:59+01:00", &after));

        let parsed = search_query("date:2026-11-14T10:00:01+01:00..");
        let converted = build(Some(&parsed), String::from("inbox"));
        assert!(received_matches(&converted.filter, "2026-11-14T09:00:01Z"));
        assert!(!received_matches(&converted.filter, "2026-11-14T08:59:59Z"));

        let parsed = search_query("date:..2026-11-14T09:59:59+01:00 or from:a");
        let converted = build(Some(&parsed), String::from("inbox"));
        assert!(converted.post_filters.is_empty());
        assert!(received_matches(&converted.filter, "2026-11-14T08:59:59Z"));
    }

    #[test]
    fn a_date_east_of_utc_is_found_on_its_own_day() {
        let tokyo = sent_on("2026-05-15T00:30:00+09:00");
        let received = "2026-05-14T15:31:00Z";

        for query in ["date:2026-05-15", "date:2026-05-15.."] {
            let parsed = search_query(query);
            let converted = build(Some(&parsed), String::from("inbox"));
            assert!(received_matches(&converted.filter, received), "{query}");
            assert!(post_match(&tokyo, &converted.post_filters), "{query}");
        }

        let kiritimati = sent_on("2026-05-15T00:00:00+14:00");
        let received = "2026-05-14T10:00:00Z";
        let parsed = search_query("date:2026-05-15");
        let converted = build(Some(&parsed), String::from("inbox"));
        assert!(received_matches(&converted.filter, received));
        assert!(post_match(&kiritimati, &converted.post_filters));
    }

    fn email(id: &str, mailboxes: &[&str]) -> JmapEmail {
        let mailbox_ids: BTreeMap<&str, bool> = mailboxes.iter().map(|m| (*m, true)).collect();
        serde_json::from_value(json!({ "id": id, "mailboxIds": mailbox_ids })).unwrap()
    }

    /// A page follows below the query's total, else after a full page.
    #[test]
    fn a_page_reaching_the_query_total_has_no_next() {
        let follows = |ids: &[&str], total, page, size| {
            let output = JmapEmailQueryOutput {
                emails: ids.iter().map(|id| email(id, &["inbox"])).collect(),
                unparsed: Vec::new(),
                not_found: Vec::new(),
                total,
                position: 0,
                query_state: String::new(),
            };
            query_follows(&output, page, size)
        };

        assert!(follows(&["1", "2"], Some(3), Some(1), Some(2)));
        assert!(!follows(&["1", "2"], Some(2), Some(1), Some(2)));
        assert!(!follows(&["3", "4"], Some(4), Some(2), Some(2)));
        assert!(follows(&["1", "2"], None, Some(1), Some(2)));
        assert!(!follows(&["1"], None, Some(1), Some(2)));
        assert!(!follows(&["1", "2"], None, None, None));
    }

    /// The `jmap` queries page the same way: below the query's total, else
    /// after a full page, never at a page size of 0.
    #[test]
    fn a_query_page_follows_below_its_total() {
        assert!(query_page_follows(Some(3), 2, 1, 2));
        assert!(!query_page_follows(Some(2), 2, 1, 2));
        assert!(!query_page_follows(Some(4), 2, 2, 2));
        assert!(query_page_follows(None, 2, 1, 2));
        assert!(!query_page_follows(None, 1, 1, 2));
        assert!(!query_page_follows(Some(5), 0, 1, 0));
    }

    /// A listing asks for the newest emails first rather than leave the
    /// order to the server, page 1 holding the most recent.
    #[test]
    fn a_listing_asks_for_the_newest_first() {
        let query = envelope_query("I", Some(1), Some(10));

        let sort = serde_json::to_value(query.sort).unwrap();
        assert_eq!(sort[0]["property"], "sentAt", "{sort}");
        assert_eq!(sort[0]["isAscending"], false, "{sort}");
        assert_eq!((query.position, query.limit), (Some(0), Some(10)));
    }

    /// Each `get` command reports an id the server did not find as an item
    /// error under its own code.
    #[test]
    fn a_get_reports_each_id_not_found_under_its_code() {
        let codes = [
            ErrorCode::MessageNotFound,
            ErrorCode::MailboxNotFound,
            ErrorCode::ThreadNotFound,
            ErrorCode::IdentityNotFound,
            ErrorCode::SubmissionNotFound,
        ];

        for code in codes {
            let errors = not_found_errors(vec![String::from("bogus")], code);
            let found: Vec<_> = errors.iter().map(|e| (e.id.as_deref(), e.code)).collect();
            assert_eq!(found, [(Some("bogus"), Some(code))]);
        }
    }
}
