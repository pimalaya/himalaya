//! # Gmail backend
//!
//! The Gmail adapter of the unified client, glue over the
//! io-gmail client [`GmailClient`] wraps.
//!
//! Gmail is label-based, so a label is a mailbox, nested by its name, and
//! a handful of system labels back the unified flags.

use std::{collections::BTreeSet, thread, time::Duration};

use anyhow::{Result, anyhow};
use chrono::{DateTime, Utc};
use io_gmail::v1::{
    batch::{GmailBatchRequest, GmailBatchResponse, GmailBatchResponseError},
    client::GmailRun,
    rest::{
        labels::GmailLabel,
        messages::{GmailMessage, GmailMessageFormat, list::GmailMessageListParams},
    },
    send::GmailApiError,
};
use pimalaya_cli::sanitize;
use serde::de::DeserializeOwned;

use crate::{
    error::{ErrorCode, ItemError},
    gmail::{
        client::{GmailClient, refusal_of},
        search,
    },
    unified::email::{
        address::{self, Address},
        envelope::{
            Envelope, EnvelopePage, normalize_message_id, parse_message_ids, parse_rfc2822_date,
        },
        flag::{Flag, IanaFlag},
        mailbox::{Mailbox, MailboxRole},
        outcome::Outcome,
        search::{query::SearchEmailsQuery, sort::eval::sort_envelopes},
        vacation::{Vacation, VacationPatch, date_from_millis},
    },
};

/// Gmail system label marking an unread message; its absence means seen.
const UNREAD: &str = "UNREAD";
/// Gmail system label backing the unified `\Flagged` flag.
const STARRED: &str = "STARRED";
/// Gmail system label backing the unified `$Important` flag.
const IMPORTANT: &str = "IMPORTANT";
/// Gmail system label backing the unified `\Draft` flag.
const DRAFT: &str = "DRAFT";
/// Gmail system label backing the unified `$Junk` flag.
const SPAM: &str = "SPAM";
/// Gmail system label every sent message carries.
const SENT: &str = "SENT";

/// The calls one batch holds, as many as Google advises for Gmail.
const BATCH_SIZE: usize = 50;

/// How many times a throttled call is sent again.
const BATCH_RETRIES: usize = 3;

/// The wait before a retry when Gmail names none.
const BATCH_DEFAULT_WAIT: Duration = Duration::from_secs(1);

/// The longest `Retry-After` honoured between two tries.
const BATCH_MAX_WAIT: Duration = Duration::from_secs(10);

/// The largest page `messages.list` serves (`maxResults`).
const LIST_MAX_RESULTS: u32 = 500;

impl GmailClient {
    /// Lists every Gmail label as a mailbox, counted by one `labels.get`
    /// each; a label whose count Gmail refuses is listed without, beside.
    pub fn list_mailboxes(&mut self, with_counts: bool) -> Result<Outcome<Vec<Mailbox>>> {
        let labels = self.app.gmail_label_list(&mut self.session)?.labels;

        if !with_counts {
            let mailboxes: Vec<Mailbox> = labels.into_iter().map(mailbox_from).collect();
            return Ok(Outcome::from(mailboxes));
        }

        let mut mailboxes = Vec::with_capacity(labels.len());
        let mut errors = Vec::new();
        for label in labels {
            match self.app.gmail_label_get(&mut self.session, &label.id) {
                Ok(full) => mailboxes.push(mailbox_from(full)),
                Err(err) if err.api().is_some() => {
                    let err = anyhow!(err).context("Cannot count the messages of the label");
                    let mut error = ItemError::new(Some(&label.id), &err);
                    error.code = Some(ErrorCode::MailboxUnreadable);
                    errors.push(error);
                    mailboxes.push(mailbox_from(label));
                }
                Err(err) => return Err(err.into()),
            }
        }

        Ok(Outcome {
            value: mailboxes,
            errors,
        })
    }

    /// Searches the `mailbox` label: the filter becomes a `q` value, the
    /// sort orders the page client-side, Gmail having no server-side sort.
    pub fn search_envelopes(
        &mut self,
        mailbox: &str,
        query: Option<&SearchEmailsQuery>,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<Outcome<EnvelopePage>> {
        let q = match query.and_then(|query| query.filter.as_ref()) {
            Some(filter) => Some(search::filter_to_q(filter)?),
            None => None,
        };

        let (ids, more) = self.page_ids(mailbox, q.as_deref(), page, page_size)?;

        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let answers = self.messages_get_batch(&ids, GmailMessageFormat::Metadata)?;
        let mut outcome = listed(&ids, answers);

        if let Some(sort) = query.and_then(|query| query.sort.as_deref()) {
            sort_envelopes(&mut outcome.value, Some(sort));
        }

        Ok(outcome.map(|envelopes| EnvelopePage { envelopes, more }))
    }

    /// The ids of the 1-indexed page `page` of the `mailbox` label, those
    /// matching `q` when given, and whether a page follows.
    ///
    /// Gmail answers a next page token after an exactly full last page too,
    /// so one id past the page is read: a page follows when it exists.
    /// Without a page size, every page is read and none follows.
    fn page_ids(
        &mut self,
        mailbox: &str,
        q: Option<&str>,
        page: Option<u32>,
        page_size: Option<u32>,
    ) -> Result<(Vec<String>, bool)> {
        let label_ids = vec![mailbox.to_string()];
        let include_spam_trash = include_spam_trash(mailbox);

        let (start, end) = page_window(page, page_size);

        let ids = list_ids(end.saturating_add(1), |max_results, page_token| {
            let params = GmailMessageListParams {
                q,
                label_ids: &label_ids,
                max_results: Some(max_results),
                page_token,
                include_spam_trash,
            };
            let response = self.app.gmail_message_list(&mut self.session, &params)?;
            let ids = response.messages.into_iter().map(|m| m.id).collect();
            Ok((ids, response.next_page_token))
        })?;

        Ok(page_cut(ids, start, end))
    }

    /// Reads the messages of `ids` in `format` through batched
    /// `messages.get`, one answer per id in the order given.
    fn messages_get_batch(
        &mut self,
        ids: &[&str],
        format: GmailMessageFormat,
    ) -> Result<Vec<Result<GmailMessage, GmailBatchResponseError>>> {
        let requests = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                GmailBatchRequest::message_get(i, &self.session.user_id, id, format, &[])
            })
            .collect::<Result<Vec<_>, _>>()?;

        self.batch_each(&requests)
    }

    /// Sends `requests` through Gmail's batch endpoint, as [`batch_all`]
    /// splits and retries them.
    fn batch_each<T: DeserializeOwned>(
        &mut self,
        requests: &[GmailBatchRequest],
    ) -> Result<Vec<Result<T, GmailBatchResponseError>>> {
        batch_all(requests, |batch| Ok(self.batch(batch)?))
    }

    /// Reads the auto-reply (`settings.getVacation`), its window in UTC.
    pub fn get_vacation(&mut self) -> Result<Vacation> {
        let settings = self.app.gmail_vacation_get(&mut self.session)?;

        Ok(Vacation {
            enabled: settings.enable_auto_reply,
            start: settings.start_time.map(date_from_millis),
            end: settings.end_time.map(date_from_millis),
            subject: settings.response_subject,
            text: settings.response_body_plain_text,
            html: settings.response_body_html,
        })
    }

    /// Changes what `patch` names of the auto-reply and returns it; read
    /// first since `settings.updateVacation` replaces the whole settings.
    pub fn set_vacation(&mut self, patch: VacationPatch) -> Result<Vacation> {
        let mut settings = self.app.gmail_vacation_get(&mut self.session)?;

        if let Some(enabled) = patch.enabled {
            settings.enable_auto_reply = enabled;
        }
        let millis = |date: DateTime<Utc>| date.timestamp_millis().to_string();

        if let Some(from) = patch.from {
            settings.start_time = from.map(millis);
        }
        if let Some(to) = patch.to {
            settings.end_time = to.map(millis);
        }
        if let Some(subject) = patch.subject {
            settings.response_subject = subject;
        }
        if let Some(text) = patch.text {
            settings.response_body_plain_text = text;
        }
        if let Some(html) = patch.html {
            settings.response_body_html = html;
        }

        self.app
            .gmail_vacation_update(&mut self.session, settings)?;

        self.get_vacation()
    }
}

/// The first `wanted` ids of a listing, fewer when it ends first.
///
/// `list` answers one page of at most the ids it is asked for, after the
/// page token it is given, and the next page's token. A page bringing no
/// id ends the listing, whatever token it carries.
fn list_ids(
    wanted: usize,
    mut list: impl FnMut(u32, Option<&str>) -> Result<(Vec<String>, Option<String>)>,
) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    let mut token = None;

    while ids.len() < wanted {
        let left = u32::try_from(wanted - ids.len()).unwrap_or(LIST_MAX_RESULTS);
        let (mut page, next) = list(left.min(LIST_MAX_RESULTS), token.as_deref())?;

        if page.is_empty() {
            break;
        }
        ids.append(&mut page);

        let Some(next) = next else {
            break;
        };
        token = Some(next);
    }

    Ok(ids)
}

/// The window of the 1-indexed page `page` of `page_size` ids: its first
/// index and the index past it, every id without a page size.
fn page_window(page: Option<u32>, page_size: Option<u32>) -> (usize, usize) {
    match page_size {
        Some(size) => {
            let start = (page.unwrap_or(1).max(1) as usize - 1).saturating_mul(size as usize);
            (start, start.saturating_add(size as usize))
        }
        None => (0, usize::MAX),
    }
}

/// The ids of `ids` in the window `start..end`, and whether one past it
/// was listed, a page then following.
fn page_cut(mut ids: Vec<String>, start: usize, end: usize) -> (Vec<String>, bool) {
    let more = ids.len() > end;
    ids.truncate(end);
    (ids.split_off(start.min(ids.len())), more)
}

/// Whether listing `mailbox` requires `includeSpamTrash`: Gmail hides
/// SPAM and TRASH messages from `messages.list` unless asked.
fn include_spam_trash(mailbox: &str) -> bool {
    matches!(mailbox, SPAM | "TRASH")
}

/// Whether Gmail refused a message id as unknown: `404` for an id of the
/// right shape, `400 Invalid id value` for one it cannot parse.
fn is_unknown_id(err: &GmailApiError) -> bool {
    err.status == 404 || (err.status == 400 && err.message == "Invalid id value")
}

/// Sends `requests` at most [`BATCH_SIZE`] to a batch, retrying a part as
/// [`is_retryable`] says, after the round's longest `Retry-After`.
///
/// Up to [`BATCH_RETRIES`] times; one answer per request, in order, a part
/// still failing keeping its last error, an unanswered one missing.
fn batch_all<T>(
    requests: &[GmailBatchRequest],
    mut send: impl FnMut(&[GmailBatchRequest]) -> Result<Vec<GmailBatchResponse<T>>>,
) -> Result<Vec<Result<T, GmailBatchResponseError>>> {
    let mut answers: Vec<Option<Result<T, GmailBatchResponseError>>> =
        requests.iter().map(|_| None).collect();
    let mut pending: Vec<usize> = (0..requests.len()).collect();

    for attempt in 0..=BATCH_RETRIES {
        let mut retry = Vec::new();
        let mut wait = Duration::ZERO;

        for chunk in pending.chunks(BATCH_SIZE) {
            let batch: Vec<GmailBatchRequest> =
                chunk.iter().map(|i| requests[*i].clone()).collect();

            for response in send(&batch)? {
                let Some(index) = response.id.parse().ok().filter(|i| chunk.contains(i)) else {
                    continue;
                };

                match response.result {
                    Err(err)
                        if attempt < BATCH_RETRIES
                            && is_retryable(&requests[index].method, &err) =>
                    {
                        wait = wait.max(err.retry_after().unwrap_or(BATCH_DEFAULT_WAIT));
                        retry.push(index);
                    }
                    result => answers[index] = Some(result),
                }
            }
        }

        if retry.is_empty() {
            break;
        }

        thread::sleep(wait.min(BATCH_MAX_WAIT));
        pending = retry;
    }

    let mut done = Vec::with_capacity(answers.len());

    for answer in answers {
        done.push(answer.unwrap_or(Err(GmailBatchResponseError::Missing)));
    }

    Ok(done)
}

/// Whether a batched call sent with `method` is worth sending again.
///
/// A rate limit is, whatever the method; a transient server failure only
/// for a safe method, since a write answered 5xx may have landed. A part
/// left unanswered is not.
fn is_retryable(method: &str, err: &GmailBatchResponseError) -> bool {
    let safe = matches!(method, "GET" | "HEAD" | "OPTIONS" | "TRACE");
    let worth = |api: &GmailApiError| {
        api.is_rate_limited() || (safe && matches!(api.status, 500 | 502 | 503 | 504))
    };

    err.api().is_some_and(worth)
}

/// The envelopes of the `answers` to batched `messages.get` of `ids`,
/// beside the error of each one Gmail could not answer for.
///
/// A message answered 404 was deleted since the list was read, so it is
/// left out rather than reported.
fn listed(
    ids: &[&str],
    answers: Vec<Result<GmailMessage, GmailBatchResponseError>>,
) -> Outcome<Vec<Envelope>> {
    let mut outcome = Outcome::from(Vec::with_capacity(ids.len()));

    for (id, answer) in ids.iter().zip(answers) {
        match answer {
            Ok(message) => outcome.value.push(envelope_from(message)),
            Err(err) if err.is_not_found() => continue,
            Err(err) => outcome.errors.push(batch_item_error(id, &err)),
        }
    }

    outcome
}

/// The item error of the message `id` a batched call failed on: Gmail's
/// refusal, an answer that does not parse, or no answer at all.
fn batch_item_error(id: &str, err: &GmailBatchResponseError) -> ItemError {
    match err {
        GmailBatchResponseError::Api(err) => api_item_error(id, err),
        GmailBatchResponseError::ParseResponse(_) => ItemError {
            id: Some(id.to_owned()),
            code: Some(ErrorCode::MessageUnreadable),
            error: String::from("Cannot parse the Gmail message"),
            sources: vec![err.to_string()],
        },
        GmailBatchResponseError::Missing => ItemError {
            id: Some(id.to_owned()),
            code: None,
            error: err.to_string(),
            sources: Vec::new(),
        },
    }
}

/// The item error of the message `id` Gmail refused, coded by its status
/// and reasons, which `sources` keeps.
fn api_item_error(id: &str, err: &GmailApiError) -> ItemError {
    let code = refusal_of(err).or_else(|| is_unknown_id(err).then_some(ErrorCode::MessageNotFound));

    let mut sources = vec![format!("HTTP {}", err.status)];
    sources.extend(
        err.reasons
            .iter()
            .map(|reason| sanitize::text(reason).into_owned()),
    );

    ItemError {
        id: Some(id.to_owned()),
        code,
        error: format!(
            "Gmail refused the message: {}",
            sanitize::text(&err.message)
        ),
        sources,
    }
}

/// Converts one Gmail label into the unified [`Mailbox`] shape.
fn mailbox_from(label: GmailLabel) -> Mailbox {
    Mailbox {
        role: label_role(&label.id),
        id: label.id,
        name: label.name,
        total: label.messages_total,
        unread: label.messages_unread,
    }
}

/// The special-use role of a system label id. There is no archive label,
/// archiving being the loss of `INBOX`.
fn label_role(id: &str) -> Option<MailboxRole> {
    match id {
        "INBOX" => Some(MailboxRole::Inbox),
        SENT => Some(MailboxRole::Sent),
        DRAFT => Some(MailboxRole::Drafts),
        "TRASH" => Some(MailboxRole::Trash),
        SPAM => Some(MailboxRole::Junk),
        STARRED => Some(MailboxRole::Flagged),
        IMPORTANT => Some(MailboxRole::Important),
        _ => None,
    }
}

/// Folds a Gmail metadata message into an [`Envelope`], `has_attachment`
/// `None` since metadata does not expose the MIME structure.
fn envelope_from(message: GmailMessage) -> Envelope {
    let flags = flags_from_labels(&message.label_ids);
    let size = message.size_estimate;

    let mut subject = None;
    let mut from = Vec::new();
    let mut to = Vec::new();
    let mut date = None;
    let mut message_id = None;
    let mut in_reply_to = Vec::new();

    if let Some(payload) = &message.payload {
        subject = payload.header("Subject").map(String::from);
        from = parse_addresses(payload.header("From").unwrap_or_default());
        to = parse_addresses(payload.header("To").unwrap_or_default());
        date = payload.header("Date").and_then(parse_rfc2822_date);
        message_id = payload.header("Message-ID").and_then(normalize_message_id);
        in_reply_to = parse_message_ids(payload.header("In-Reply-To").unwrap_or_default());
    }

    Envelope {
        id: message.id,
        message_id,
        in_reply_to,
        flags,
        subject,
        from,
        to,
        date,
        size,
        has_attachment: None,
    }
}

/// Derives the unified flag set from a Gmail message's label ids. Only
/// the flag-like system labels are surfaced.
fn flags_from_labels(label_ids: &[String]) -> BTreeSet<Flag> {
    let has = |label: &str| label_ids.iter().any(|id| id == label);

    let mut flags = BTreeSet::new();
    if !has(UNREAD) {
        flags.insert(Flag::from_iana(IanaFlag::Seen));
    }
    if has(STARRED) {
        flags.insert(Flag::from_iana(IanaFlag::Flagged));
    }
    if has(IMPORTANT) {
        flags.insert(Flag::from_iana(IanaFlag::Important));
    }
    if has(DRAFT) {
        flags.insert(Flag::from_iana(IanaFlag::Draft));
    }
    if has(SPAM) {
        flags.insert(Flag::from_iana(IanaFlag::Junk));
    }
    flags
}

/// Parses an RFC 5322 address-list header value into unified addresses,
/// as every other backend reads one.
fn parse_addresses(raw: &str) -> Vec<Address> {
    address::parse(raw.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use io_gmail::v1::{
        batch::{GmailBatchRequest, GmailBatchResponse, GmailBatchResponseError},
        rest::messages::GmailMessage,
        send::GmailApiError,
    };

    use crate::{
        error::{ErrorCode, ItemError},
        gmail::backend::{batch_all, batch_item_error, is_unknown_id, listed, parse_addresses},
    };

    /// A quoted comma names one address, groups flatten and an empty one
    /// gives none, as the other backends read them.
    #[test]
    fn an_address_header_reads_as_the_other_backends_read_it() {
        let addresses = parse_addresses("\"Doe, John\" <john@x.org>, Team: a@x.org, b@x.org;");
        let emails: Vec<(Option<&str>, &str)> = addresses
            .iter()
            .map(|address| (address.name.as_deref(), address.email.as_str()))
            .collect();
        assert_eq!(
            emails,
            [
                (Some("Doe, John"), "john@x.org"),
                (None, "a@x.org"),
                (None, "b@x.org"),
            ]
        );
        assert!(parse_addresses("undisclosed-recipients:;").is_empty());
    }

    /// A batch of `count` `GET` calls, see [`batch_of`].
    fn batch(
        count: usize,
        answer: impl Fn(usize, usize) -> Result<u32, Box<GmailBatchResponseError>>,
    ) -> (Vec<Result<u32, GmailBatchResponseError>>, Vec<Vec<usize>>) {
        batch_of(&vec!["GET"; count], answer)
    }

    /// A batch of one call per method, answered as `answer` says for its
    /// index and round, beside the indexes each round sent.
    fn batch_of(
        methods: &[&str],
        answer: impl Fn(usize, usize) -> Result<u32, Box<GmailBatchResponseError>>,
    ) -> (Vec<Result<u32, GmailBatchResponseError>>, Vec<Vec<usize>>) {
        let requests: Vec<_> = methods
            .iter()
            .enumerate()
            .map(|(i, method)| GmailBatchRequest {
                id: i.to_string(),
                method: method.to_string(),
                ..Default::default()
            })
            .collect();
        let mut sent: Vec<Vec<usize>> = Vec::new();

        let answers = batch_all(&requests, |batch| {
            let round = sent.len();
            let indexes: Vec<usize> = batch.iter().map(|r| r.id.parse().unwrap()).collect();
            sent.push(indexes.clone());

            Ok(indexes
                .into_iter()
                .map(|i| GmailBatchResponse {
                    id: i.to_string(),
                    status: None,
                    result: answer(i, round).map_err(|err| *err),
                })
                .collect())
        })
        .unwrap();

        (answers, sent)
    }

    fn throttled() -> GmailBatchResponseError {
        let mut err = api_error(429, "Too many requests");
        err.retry_after = Some(Duration::ZERO);
        GmailBatchResponseError::Api(err)
    }

    /// A batch holds 50 calls at most; a throttled part is sent again
    /// alone, a refused or unanswered one is not.
    #[test]
    fn a_batch_retries_only_the_throttled_parts() {
        let (answers, sent) = batch(52, |i, round| match (i, round) {
            (1, 0) => Err(Box::new(throttled())),
            (2, _) => Err(Box::new(refused(403, "insufficientPermissions"))),
            (3, _) => Err(Box::new(GmailBatchResponseError::Missing)),
            (i, _) => Ok(i as u32),
        });

        let lens: Vec<usize> = sent.iter().map(Vec::len).collect();
        assert_eq!(lens, [50, 2, 1]);
        assert_eq!(sent[2], [1]);

        assert_eq!(answers.len(), 52);
        assert_eq!(*answers[1].as_ref().unwrap(), 1);
        assert_eq!(answers[2].as_ref().unwrap_err().status(), Some(403));
        assert!(matches!(answers[3], Err(GmailBatchResponseError::Missing)));
        assert_eq!(*answers[51].as_ref().unwrap(), 51);
    }

    /// A part answered 5xx is sent again only when its call is safe, since
    /// a write may have landed; a throttled part whatever its method.
    #[test]
    fn a_batch_resends_a_5xx_only_to_a_safe_method() {
        let unavailable = || {
            let mut err = api_error(503, "Unavailable");
            err.retry_after = Some(Duration::ZERO);
            GmailBatchResponseError::Api(err)
        };
        let methods = ["GET", "DELETE", "POST"];
        let (answers, sent) = batch_of(&methods, |i, round| match (i, round) {
            (0, 0) | (1, _) => Err(Box::new(unavailable())),
            (2, 0) => Err(Box::new(throttled())),
            (i, _) => Ok(i as u32),
        });

        assert_eq!(sent, [vec![0, 1, 2], vec![0, 2]]);
        assert_eq!(*answers[0].as_ref().unwrap(), 0);
        assert_eq!(answers[1].as_ref().unwrap_err().status(), Some(503));
        assert_eq!(*answers[2].as_ref().unwrap(), 2);
    }

    /// A part still throttled after the retries keeps its last error,
    /// reported `rate-limited`.
    #[test]
    fn a_part_throttled_after_the_retries_is_rate_limited() {
        let (answers, sent) = batch(1, |_, _| Err(Box::new(throttled())));

        assert_eq!(sent.len(), 4);
        let err = answers[0].as_ref().unwrap_err();
        let error = batch_item_error("a", err);
        assert_eq!(error.code, Some(ErrorCode::RateLimited));
    }

    /// A write Gmail answers 404 is not found.
    #[test]
    fn a_write_answered_404_is_not_found() {
        let error = batch_item_error("a", &refused(404, "notFound"));
        assert_eq!(error.code, Some(ErrorCode::MessageNotFound));
    }

    fn api_error(status: u16, message: &str) -> GmailApiError {
        GmailApiError {
            status,
            message: message.into(),
            ..Default::default()
        }
    }

    fn refused(status: u16, reason: &str) -> GmailBatchResponseError {
        let mut err = api_error(status, "Refused");
        err.reasons = vec![reason.into()];
        GmailBatchResponseError::Api(err)
    }

    fn message(id: &str, labels: &[&str]) -> GmailMessage {
        GmailMessage {
            id: id.into(),
            label_ids: labels.iter().map(|label| label.to_string()).collect(),
            ..Default::default()
        }
    }

    fn codes(errors: &[ItemError]) -> Vec<(Option<&str>, Option<ErrorCode>)> {
        errors
            .iter()
            .map(|error| (error.id.as_deref(), error.code))
            .collect()
    }

    /// A part answered 404 is left out of a listing, the others coded by
    /// what Gmail answered, an unanswered one coded `null`.
    #[test]
    fn a_listing_reports_the_parts_gmail_could_not_answer() {
        let ids = ["a", "gone", "slow", "denied", "lost"];
        let answers = vec![
            Ok(message("a", &["INBOX"])),
            Err(refused(404, "notFound")),
            Err(refused(429, "rateLimitExceeded")),
            Err(refused(403, "insufficientPermissions")),
            Err(GmailBatchResponseError::Missing),
        ];

        let outcome = listed(&ids, answers);

        let listed: Vec<&str> = outcome.value.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(listed, ["a"]);
        assert_eq!(
            codes(&outcome.errors),
            [
                (Some("slow"), Some(ErrorCode::RateLimited)),
                (Some("denied"), Some(ErrorCode::PermissionDenied)),
                (Some("lost"), None),
            ]
        );
    }

    #[test]
    fn unknown_ids_are_told_from_other_failures() {
        assert!(is_unknown_id(&api_error(
            404,
            "Requested entity was not found."
        )));
        assert!(is_unknown_id(&api_error(400, "Invalid id value")));
        assert!(!is_unknown_id(&api_error(400, "Invalid label: DRAFT")));
        assert!(!is_unknown_id(&api_error(403, "Forbidden")));
    }
}

#[cfg(test)]
mod script_tests {
    use crate::gmail::backend::{list_ids, page_cut, page_window};

    /// The ids of a listing as a closure answers them: each call's
    /// arguments recorded, `pages` served in order, `[]` past them.
    fn listing(
        pages: &[(&[&str], Option<&str>)],
        wanted: usize,
    ) -> (Vec<String>, Vec<(u32, Option<String>)>) {
        let mut asked = Vec::new();
        let mut pages = pages.iter();

        let ids = list_ids(wanted, |max, token| {
            asked.push((max, token.map(str::to_string)));
            Ok(match pages.next() {
                Some((ids, next)) => (
                    ids.iter().map(|id| id.to_string()).collect(),
                    next.map(str::to_string),
                ),
                None => (Vec::new(), None),
            })
        })
        .unwrap();

        (ids, asked)
    }

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    /// Two messages two a page: Gmail answers a next token after that full
    /// last page, yet no page follows, the extra id asked telling so.
    #[test]
    fn an_exactly_full_last_page_has_no_next() {
        let (start, end) = page_window(Some(1), Some(2));
        assert_eq!((start, end), (0, 2));

        let (listed, asked) = listing(&[(&["a", "b"], Some("T")), (&[], None)], end + 1);
        assert_eq!(asked, [(3, None), (1, Some("T".into()))]);
        assert_eq!(page_cut(listed, start, end), (ids(&["a", "b"]), false));

        let (listed, asked) = listing(&[(&["a", "b", "c"], Some("T"))], end + 1);
        assert_eq!(asked.len(), 1);
        assert_eq!(page_cut(listed, start, end), (ids(&["a", "b"]), true));
    }

    /// A later page is read in one call holding the pages before it and
    /// one id past it, where each page took a call of its own.
    #[test]
    fn a_later_page_is_read_in_one_call() {
        let (start, end) = page_window(Some(2), Some(2));
        assert_eq!((start, end), (2, 4));

        let (listed, asked) = listing(&[(&["a", "b", "c"], None)], end + 1);
        assert_eq!(asked, [(5, None)]);
        assert_eq!(page_cut(listed, start, end), (ids(&["c"]), false));
    }

    /// Without a page size the listing follows every token at the largest
    /// page, saying none follows once Gmail served the last.
    #[test]
    fn a_listing_without_page_size_reads_every_page() {
        let (start, end) = page_window(None, None);
        assert_eq!((start, end), (0, usize::MAX));

        let pages: &[(&[&str], Option<&str>)] = &[(&["a", "b"], Some("T")), (&["c"], None)];
        let (listed, asked) = listing(pages, end.saturating_add(1));
        assert_eq!(asked, [(500, None), (500, Some("T".into()))]);
        assert_eq!(page_cut(listed, start, end), (ids(&["a", "b", "c"]), false));
    }

    /// Past the largest page Gmail serves, the listing goes on by token,
    /// asking only what is left.
    #[test]
    fn a_listing_past_the_largest_page_goes_on_by_token() {
        let first: Vec<String> = (0..500).map(|id| id.to_string()).collect();
        let mut asked = Vec::new();

        let ids = list_ids(501, |max, token| {
            asked.push((max, token.map(str::to_string)));
            match token {
                None => Ok((first.clone(), Some("T".into()))),
                Some(_) => Ok((vec!["500".into()], Some("U".into()))),
            }
        })
        .unwrap();

        assert_eq!(ids.len(), 501);
        assert_eq!(asked, [(500, None), (1, Some("T".into()))]);
    }
}
