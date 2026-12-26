//! # Search query
//!
//! Exposes [`SearchEmailsQuery`]: a pimdir SEARCH §8 query and its order,
//! the query lowered to io-pim's filter every backend reads (a server
//! translates it, a local store evaluates it), the order to io-pim's sort.

use anyhow::Result;
use ariadne::{Config, Label, Report, ReportKind, Source};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate};
use io_pim::{
    capability::PimSearchOption,
    mail::{
        flag::PimFlag,
        search::{PimSearchDay, PimSearchFilter, PimSearchSort, PimSearchSortKey, PimSearchText},
    },
};
use io_pimdir::search::query::{
    PimdirQuery, PimdirQueryDate, PimdirQueryDateRange, PimdirQueryError, PimdirQueryErrorCode,
    PimdirQueryPredicate, PimdirQueryText, PimdirQueryTextField,
};
use jiff::{Timestamp, tz::TimeZone};
use pimalaya_cli::error::CodedError;

use crate::{error::code::ErrorCode, unified::capability};

/// The orders an envelope search answers (pimdir SEARCH §8.2).
#[derive(Clone, Copy, Debug, Eq, PartialEq, clap::ValueEnum)]
pub enum SearchEmailsOrder {
    /// The `Date:` header, the newest first.
    NewestFirst,
    /// The `Date:` header, the oldest first.
    OldestFirst,
    /// The subject, A to Z.
    Title,
    /// The sender's address, A to Z.
    Sender,
    /// The best text match first, where the backend ranks.
    Relevance,
}

impl SearchEmailsOrder {
    /// The option of `envelope.search` asking the order.
    pub fn option(self) -> PimSearchOption {
        match self {
            Self::NewestFirst => PimSearchOption::SortNewestFirst,
            Self::OldestFirst => PimSearchOption::SortOldestFirst,
            Self::Title => PimSearchOption::SortTitle,
            Self::Sender => PimSearchOption::SortSender,
            Self::Relevance => PimSearchOption::SortRelevance,
        }
    }
}

/// A search query: which envelopes, and in which order.
pub struct SearchEmailsQuery {
    /// The query as parsed, `None` for every envelope.
    pub query: Option<PimdirQuery>,
    /// The filter every binding reads, lowered from `query`.
    pub filter: Option<PimSearchFilter>,
    /// The order asked, `None` for the backend's own.
    pub order: Option<SearchEmailsOrder>,
    /// The sort the bindings read, lowered from `order`.
    pub sort: Option<PimSearchSort>,
}

impl SearchEmailsQuery {
    /// Lowers a parsed query and an order, refusing a field no mail backend
    /// serves (`search-unsupported`).
    pub fn new(
        query: Option<PimdirQuery>,
        order: Option<SearchEmailsOrder>,
        now: i64,
        zone: TimeZone,
    ) -> Result<Self> {
        let filter = match &query {
            Some(query) => {
                for (term, _) in query.terms() {
                    if capability::search_option(&term.predicate).is_none() {
                        let name = term.predicate.name();
                        let message = format!("Cannot search `{name}` in mail");
                        return Err(CodedError::new(ErrorCode::SearchUnsupported, message).into());
                    }
                }
                Some(lower(query, now, &zone)?)
            }
            None => None,
        };
        let sort = order.and_then(|order| {
            let (key, descending) = match order {
                SearchEmailsOrder::NewestFirst => (PimSearchSortKey::Date, true),
                SearchEmailsOrder::OldestFirst => (PimSearchSortKey::Date, false),
                SearchEmailsOrder::Title => (PimSearchSortKey::Subject, false),
                SearchEmailsOrder::Sender => (PimSearchSortKey::From, false),
                SearchEmailsOrder::Relevance => return None,
            };
            Some(PimSearchSort { key, descending })
        });

        Ok(Self {
            query,
            filter,
            order,
            sort,
        })
    }

    /// The fields and the order the query uses, each once, as the options
    /// of `envelope.search` a backend declares.
    pub fn options(&self) -> Vec<PimSearchOption> {
        let mut options = Vec::new();
        for (term, _) in self.query.iter().flat_map(PimdirQuery::terms) {
            if let Some(option) = capability::search_option(&term.predicate)
                && !options.contains(&option)
            {
                options.push(option);
            }
        }
        if let Some(order) = self.order {
            options.push(order.option());
        }
        options
    }
}

/// Parses the words of a query, joined by spaces, as the pimdir SEARCH
/// query language (§8.3).
///
/// A refused query (§8.4) fails with `code`, drawn over the query in plain
/// output; in JSON its message names the §8.4 code, the span in Unicode
/// scalar values and what was expected there.
pub fn parse(words: &[String], json: bool, code: ErrorCode) -> Result<PimdirQuery> {
    let query = words.join(" ");
    PimdirQuery::parse(&query).map_err(|err| {
        let message = match json {
            true => refusal_line(&err),
            false => refusal_report(&query, &err),
        };
        CodedError::new(code, message).into()
    })
}

/// A refusal as one line: its code, span and message, then what was
/// expected.
fn refusal_line(err: &PimdirQueryError) -> String {
    let mut line = format!(
        "Query refused, {} at {}..{}: {}",
        err.code.as_str(),
        err.start,
        err.end,
        err.message
    );
    if !err.expected.is_empty() {
        line.push_str(&format!("; expected {}", err.expected.join(", ")));
    }
    line
}

/// A refusal drawn over the query with ariadne, without colour, the string
/// landing in a JSON error as often as on a terminal.
fn refusal_report(query: &str, err: &PimdirQueryError) -> String {
    let name = "query";
    let config = Config::default().with_color(false);
    let end = err.end.max(err.start + 1);
    let mut report = Report::build(ReportKind::Error, (name, err.start..end))
        .with_config(config)
        .with_code(err.code.as_str())
        .with_message("Query refused")
        .with_label(Label::new((name, err.start..end)).with_message(&err.message));
    if !err.expected.is_empty() {
        report = report.with_note(format!("expected {}", err.expected.join(", ")));
    }
    if err.code == PimdirQueryErrorCode::UnknownField {
        report = report.with_help(format!("fields: {}", err.fields.join(", ")));
    }

    let mut buf = Vec::new();
    let _ = report.finish().write((name, Source::from(query)), &mut buf);

    String::from_utf8_lossy(&buf).replacen("Error: ", "", 1)
}

/// The filter a query lowers to, its every field one [`PimSearchOption`]
/// names.
fn lower(query: &PimdirQuery, now: i64, zone: &TimeZone) -> Result<PimSearchFilter> {
    use PimSearchFilter as Q;

    let fold = |operands: &[PimdirQuery], join: fn(Box<Q>, Box<Q>) -> Q| -> Result<Q> {
        let mut lowered = operands.iter().map(|operand| lower(operand, now, zone));
        let first = lowered
            .next()
            .expect("an operator joins two operands or more")?;
        lowered.try_fold(first, |left, right| {
            Ok(join(Box::new(left), Box::new(right?)))
        })
    };

    let lowered = match query {
        PimdirQuery::And(operands) => fold(operands, Q::And)?,
        PimdirQuery::Or(operands) => fold(operands, Q::Or)?,
        PimdirQuery::Not(operand) => Q::Not(Box::new(lower(operand, now, zone)?)),
        PimdirQuery::Group(operand) => lower(operand, now, zone)?,
        PimdirQuery::Term(term) => match &term.predicate {
            PimdirQueryPredicate::Text { field, text } => match field {
                PimdirQueryTextField::Title => Q::Subject(leaf(text)),
                PimdirQueryTextField::Body => Q::Body(leaf(text)),
                _ => Q::Text(leaf(text)),
            },
            PimdirQueryPredicate::Address { role, text } => {
                let text = leaf(text);
                match role.map(|role| role.as_str()) {
                    Some("from") => Q::From(text),
                    Some("to") => Q::To(text),
                    Some("cc") => Q::Cc(text),
                    Some("bcc") => Q::Bcc(text),
                    _ => Q::Address(text),
                }
            }
            PimdirQueryPredicate::Flag(flag) => Q::Flag(PimFlag::from_raw(flag.as_str())),
            PimdirQueryPredicate::HasAttachment => Q::Attachment,
            PimdirQueryPredicate::Mid(id) => Q::MessageId(id.clone()),
            PimdirQueryPredicate::Date(range) => dates(range, now, zone)?,
            predicate => {
                let message = format!("Cannot search `{}` in mail", predicate.name());
                return Err(CodedError::new(ErrorCode::SearchUnsupported, message).into());
            }
        },
    };

    Ok(lowered)
}

/// The text of a leaf, its prefix and phrase marks kept.
fn leaf(text: &PimdirQueryText) -> PimSearchText {
    PimSearchText {
        text: text.text.clone(),
        phrase: text.phrase,
        prefix: text.prefix,
    }
}

/// Seconds in a day, the span of a day a zone cannot read.
const DAY: i64 = 86_400;

/// A date range as the clauses bounding it: a side a calendar point
/// names as a day, its span in `zone` the bound, the others as an instant.
fn dates(range: &PimdirQueryDateRange, now: i64, zone: &TimeZone) -> Result<PimSearchFilter> {
    use PimSearchFilter as Q;

    let (since, until) = range.bounds(now, zone);
    let calendar = |point: &Option<PimdirQueryDate>| {
        matches!(
            point,
            Some(
                PimdirQueryDate::Year(_)
                    | PimdirQueryDate::Month { .. }
                    | PimdirQueryDate::Day { .. }
                    | PimdirQueryDate::Today
                    | PimdirQueryDate::Yesterday
            )
        )
    };
    let day = |seconds: i64| -> Option<NaiveDate> {
        let Ok(instant) = Timestamp::from_second(seconds) else {
            return DateTime::from_timestamp(seconds, 0).map(|utc| utc.date_naive());
        };
        let date = instant.to_zoned_datetime(zone.clone()).date();
        NaiveDate::from_ymd_opt(
            i32::from(date.year()),
            date.month() as u32,
            date.day() as u32,
        )
    };
    let instant = |seconds: i64| -> Option<DateTime<FixedOffset>> {
        DateTime::from_timestamp(seconds, 0).map(|instant| instant.fixed_offset())
    };

    let span = |day: NaiveDate| -> Option<(i64, i64)> {
        let point = PimdirQueryDate::Day {
            year: u16::try_from(day.year()).ok()?,
            month: day.month() as u8,
            day: day.day() as u8,
        };
        let range = PimdirQueryDateRange {
            start: Some(point.clone()),
            end: Some(point),
            point: true,
        };
        match range.bounds(now, zone) {
            (Some(start), Some(end)) => Some((start, end)),
            _ => None,
        }
    };

    let first = since.filter(|_| calendar(&range.start)).and_then(day);
    let after = until.filter(|_| calendar(&range.end)).and_then(day);
    if let (Some(first), Some(after), Some(start), Some(end)) = (first, after, since, until)
        && first.succ_opt() == Some(after)
    {
        return Ok(Q::Date(PimSearchDay {
            day: first,
            start,
            end,
        }));
    }

    let since = since.and_then(|since| match calendar(&range.start) {
        true => day(since).and_then(|day| day.pred_opt()).map(|day| {
            let start = span(day).map_or(since - DAY, |(start, _)| start);
            let end = since;
            Q::AfterDate(PimSearchDay { day, start, end })
        }),
        false => instant(since - 1).map(Q::AfterInstant),
    });
    let until = until.and_then(|until| match calendar(&range.end) {
        true => day(until).map(|day| {
            let start = until;
            let end = span(day).map_or(until + DAY, |(_, end)| end);
            Q::BeforeDate(PimSearchDay { day, start, end })
        }),
        false => instant(until).map(Q::BeforeInstant),
    });

    match (since, until) {
        (Some(since), Some(until)) => Ok(Q::And(Box::new(since), Box::new(until))),
        (Some(since), None) => Ok(since),
        (None, Some(until)) => Ok(until),
        (None, None) => {
            let message = "A date range open on both sides bounds no message: drop the term";
            Err(CodedError::new(ErrorCode::SearchInvalid, message).into())
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::ValueEnum;
    use io_pimdir::search::query::PimdirQuery;
    use jiff::tz::TimeZone;

    use crate::unified::email::search::query::{SearchEmailsOrder, SearchEmailsQuery};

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

    /// The lowered filter keeps a prefix and a phrase, as the server
    /// translations and their refusals read them.
    #[test]
    fn a_prefix_and_a_phrase_survive_the_lowering() {
        for text in [
            "subject:repo*",
            "zebr*",
            "from:ali*",
            "subject:\"report weekly\"",
            "\"a b\"",
        ] {
            let query = search_query(text);
            assert_eq!(query.filter.unwrap().to_string(), text);
        }
    }

    /// A day carries its span in the user's zone, the bound a local store
    /// reads, and the calendar day a server reads.
    #[test]
    fn a_day_carries_its_span_in_the_users_zone() {
        use chrono::NaiveDate;
        use io_pim::mail::search::{PimSearchDay, PimSearchFilter as Q};
        use jiff::tz::Offset;

        let zone = TimeZone::fixed(Offset::from_seconds(19_800).unwrap());
        let lowered = |text: &str| {
            let query = Some(PimdirQuery::parse(text).unwrap());
            let query = SearchEmailsQuery::new(query, None, 1_795_262_400, zone.clone());
            query.unwrap().filter.unwrap()
        };
        let day = |day: u32, start: i64| PimSearchDay {
            day: NaiveDate::from_ymd_opt(2026, 11, day).unwrap(),
            start,
            end: start + 86_400,
        };
        let midnight = 1_795_478_400 - 19_800;

        let Q::Date(on) = lowered("date:2026-11-24") else {
            panic!("a day");
        };
        assert_eq!(day(24, midnight), on);
        let Q::AfterDate(after) = lowered("date:2026-11-24..") else {
            panic!("after a day");
        };
        assert_eq!(day(23, midnight - 86_400), after);
        let Q::BeforeDate(before) = lowered("date:..2026-11-24") else {
            panic!("before a day");
        };
        assert_eq!(day(25, midnight + 86_400), before);
    }
}
