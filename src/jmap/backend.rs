//! # JMAP backend
//!
//! The envelope of an email in the CLI's own [`crate::unified::email`]
//! types and the paging and not-found rules the raw `jmap` commands
//! print by.

use chrono::{DateTime, FixedOffset};
use io_jmap::rfc8621::email::{JmapEmail, JmapEmailAddress};

use crate::{
    error::{ErrorCode, ItemError},
    unified::email::{
        address::Address,
        envelope::{Envelope, normalize_message_id},
        flag::Flag,
    },
};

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

#[cfg(test)]
mod tests {
    use crate::{
        error::ErrorCode,
        jmap::backend::{not_found_errors, query_page_follows},
    };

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
