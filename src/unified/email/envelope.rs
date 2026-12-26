//! # Envelope
//!
//! An envelope shared across all protocols, the one each backend's io-pim
//! envelope converts into, plus the normalisation that makes a
//! `Message-ID:` comparable whichever backend surfaced it.

use std::collections::BTreeSet;

use chrono::{DateTime, FixedOffset};
use io_pim::mail::envelope::{PimAddress, PimEnvelope};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::unified::email::{address::Address, flag::Flag};

/// A message summary, enough to list without fetching a body.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    /// The identifier the backend knows the message by: an IMAP UID, a
    /// JMAP email id, a Maildir filename id.
    pub id: String,
    /// The RFC 5322 section 3.6.4 `Message-ID:`, normalised so it is
    /// stable across every backend storing the message.
    #[serde(default)]
    pub message_id: Option<String>,
    /// The messages this one replies to, from its `In-Reply-To:` header.
    ///
    /// A list, the grammar being `1*msg-id`. Each id is normalised like
    /// `messageId`, so a client pairs a reply with its parent
    /// from a listing alone.
    #[serde(default)]
    pub in_reply_to: Vec<String>,
    /// The flags set on the message, a sorted set since wire order means
    /// nothing and a duplicate is nonsense.
    #[serde(default)]
    pub flags: BTreeSet<Flag>,
    /// The `Subject:` header, decoded; `null` when the message has none.
    #[serde(default)]
    pub subject: Option<String>,
    /// The senders.
    #[serde(default)]
    pub from: Vec<Address>,
    /// The primary recipients.
    #[serde(default)]
    pub to: Vec<Address>,
    /// The author-claimed send time, from the `Date:` header, `null` when
    /// it is missing or unparseable.
    #[serde(default)]
    pub date: Option<DateTime<FixedOffset>>,
    /// The size of the raw RFC 5322 message, in bytes, `null` when the
    /// backend gives none.
    #[serde(default)]
    pub size: Option<u64>,
    /// Whether the message carries an attachment, `null` when the caller
    /// did not ask or the backend cannot tell.
    #[serde(default)]
    pub has_attachment: Option<bool>,
}

impl From<PimEnvelope> for Envelope {
    /// The envelope a backend's io-pim envelope prints as, the unified
    /// listings and the raw commands alike.
    fn from(envelope: PimEnvelope) -> Self {
        let address = |address: PimAddress| Address {
            name: address.name,
            email: address.email,
        };
        let flags = envelope.flags.into_iter();

        Self {
            id: envelope.id,
            message_id: envelope.message_id,
            in_reply_to: envelope.in_reply_to,
            flags: BTreeSet::from_iter(flags.map(|flag| Flag::from_raw(flag.raw))),
            subject: envelope.subject,
            from: envelope.from.into_iter().map(address).collect(),
            to: envelope.to.into_iter().map(address).collect(),
            date: envelope.date,
            size: envelope.size,
            has_attachment: envelope.has_attachment,
        }
    }
}

/// Strips the whitespace and the one pair of angle brackets wrapping a
/// raw `Message-ID:`, an empty result becoming `None`.
///
/// This is what makes [`Envelope::message_id`] comparable byte for byte
/// whichever backend surfaced it.
pub fn normalize_message_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed)
        .trim();

    if inner.is_empty() {
        None
    } else {
        Some(inner.to_string())
    }
}

/// The envelope of a raw message's header block, id and flags left for the
/// backend; `None` when no RFC 5322 header field is found.
///
/// Refs: <https://datatracker.ietf.org/doc/html/rfc5322#section-2.2>
///
/// `with_attachment` also splits the body (`part::has_attachment`). The
/// subject is read as the read view reads it, raw 8-bit bytes included.
pub fn from_raw(raw: &[u8], with_attachment: bool) -> Option<Envelope> {
    use chrono::TimeZone;
    use mime::{
        header::marker::{DATE, FROM, IN_REPLY_TO, MESSAGE_ID, TO},
        tree::cst::MimeCst,
    };

    use crate::unified::{
        email::address,
        message::{header, part},
    };

    let message = match with_attachment {
        true => MimeCst::parse(raw),
        false => header::parse_headers(raw),
    };
    let root = &message.root;

    let ftext = |name: &[u8]| {
        let printable = |byte: &u8| matches!(byte, 33..=57 | 59..=126);
        !name.is_empty() && name.iter().all(printable)
    };

    if !root.header.fields().any(|field| ftext(field.name())) {
        return None;
    }

    let addresses = |list: Option<mime::value::address::MimeAddressList>| {
        list.map(|list| address::from_mime(&list))
            .unwrap_or_default()
    };

    let date = root
        .header::<DATE>()
        .filter(|date| date.is_valid())
        .and_then(|date| {
            let offset = FixedOffset::east_opt(i32::from(date.offset) * 60)?;
            offset.timestamp_opt(date.to_unix_seconds(), 0).single()
        });

    let ids = |ids: Option<Vec<String>>| -> Vec<String> {
        ids.unwrap_or_default()
            .iter()
            .filter_map(|id| normalize_message_id(id))
            .collect()
    };

    Some(Envelope {
        id: String::new(),
        message_id: ids(root.header::<MESSAGE_ID>()).into_iter().next(),
        in_reply_to: ids(root.header::<IN_REPLY_TO>()),
        flags: Default::default(),
        subject: header::unstructured(root, "Subject"),
        from: addresses(root.header::<FROM>()),
        to: addresses(root.header::<TO>()),
        date,
        size: Some(raw.len() as u64),
        has_attachment: with_attachment.then(|| part::has_attachment(&message)),
    })
}

#[cfg(test)]
mod subject_tests {
    use super::from_raw;

    /// A message without a `Subject:` prints `subject` as `null`, not as
    /// an empty string.
    #[test]
    fn a_missing_subject_prints_null() {
        let envelope = from_raw(b"From: a@example.org\r\n\r\nhi\r\n", false).unwrap();
        let json = serde_json::to_value(&envelope).unwrap();
        assert_eq!(json["subject"], serde_json::Value::Null);

        let envelope = from_raw(b"Subject: Hi\r\n\r\nhi\r\n", false).unwrap();
        assert_eq!(envelope.subject.as_deref(), Some("Hi"));
    }
}
