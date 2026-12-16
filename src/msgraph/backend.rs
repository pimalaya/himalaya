//! # Microsoft Graph backend
//!
//! The envelope of a Graph message in the CLI's own
//! [`crate::unified::email`] types, which the raw `msgraph` commands print.
//!
//! A unified flag reads from a scalar field of the message, `isRead` or
//! the follow-up flag, or from its categories.

use std::collections::BTreeSet;

use chrono::{DateTime, FixedOffset};
use io_msgraph::v1::rest::users::messages::{
    MsgraphFlagStatus, MsgraphImportance, MsgraphMessage, MsgraphRecipient,
};

use crate::unified::email::{
    address::Address,
    envelope::{Envelope, normalize_message_id},
    flag::{Flag, IanaFlag},
};

/// Folds a Graph message into the unified [`Envelope`] shape. `size` is
/// `None`, Graph's message resource carrying no raw size.
///
/// `in_reply_to` stays empty: Graph keeps In-Reply-To in
/// `internetMessageHeaders` alone, which a listing does not select.
pub(crate) fn envelope_from(message: MsgraphMessage) -> Envelope {
    let flags = flags_from_message(&message);
    let message_id = message
        .internet_message_id
        .as_deref()
        .and_then(normalize_message_id);
    let date = message
        .sent_date_time
        .as_deref()
        .and_then(parse_rfc3339)
        .or_else(|| {
            message
                .received_date_time
                .as_deref()
                .and_then(parse_rfc3339)
        });
    let from = message.from.map(address_from).into_iter().collect();
    let to = message
        .to_recipients
        .into_option()
        .into_iter()
        .flatten()
        .map(address_from)
        .collect();

    Envelope {
        id: message.id,
        message_id,
        in_reply_to: Vec::new(),
        flags,
        subject: message.subject,
        from,
        to,
        date,
        size: None,
        has_attachment: message.has_attachments,
    }
}

/// Derives the unified flag set from a Graph message's scalar fields and
/// categories.
fn flags_from_message(message: &MsgraphMessage) -> BTreeSet<Flag> {
    let mut flags = BTreeSet::new();

    if message.is_read == Some(true) {
        flags.insert(Flag::from_iana(IanaFlag::Seen));
    }
    if matches!(
        message.flag.as_ref().and_then(|flag| flag.flag_status),
        Some(MsgraphFlagStatus::Flagged)
    ) {
        flags.insert(Flag::from_iana(IanaFlag::Flagged));
    }
    if message.importance == Some(MsgraphImportance::High) {
        flags.insert(Flag::from_iana(IanaFlag::Important));
    }
    if message.is_draft == Some(true) {
        flags.insert(Flag::from_iana(IanaFlag::Draft));
    }
    for category in message.categories.as_option().into_iter().flatten() {
        flags.insert(Flag::from_raw(category.clone()));
    }

    flags
}

/// Converts a Graph recipient into a unified [`Address`].
fn address_from(recipient: MsgraphRecipient) -> Address {
    Address {
        name: recipient.email_address.name,
        email: recipient.email_address.address.unwrap_or_default(),
    }
}

/// Parses the RFC 3339 timestamp Graph reports a date with.
fn parse_rfc3339(raw: &str) -> Option<DateTime<FixedOffset>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::msgraph::backend::envelope_from;

    /// Graph gives no size of the raw message, so an envelope prints it
    /// `null`, where it printed `0`, an empty message's size.
    #[test]
    fn an_envelope_size_graph_does_not_give_is_null() {
        let message = serde_json::from_value(json!({"id": "m1"})).unwrap();
        let envelope = serde_json::to_value(envelope_from(message)).unwrap();
        assert_eq!(envelope["size"], serde_json::Value::Null, "{envelope}");
    }
}
