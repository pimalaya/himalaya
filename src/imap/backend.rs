//! # IMAP backend
//!
//! The envelope of a `FETCH` row in the CLI's own
//! [`crate::unified::email`] types, which the raw `imap` commands print.

use std::{collections::BTreeSet, str::from_utf8};

use chrono::{DateTime, FixedOffset};
use io_imap::types::{
    body::{BodyStructure, SpecificFields},
    fetch::MessageDataItem,
    flag::FlagFetch,
};

use crate::{
    imap::utils::to_addresses,
    unified::{
        email::{
            envelope::{Envelope, normalize_message_id, parse_message_ids, parse_rfc2822_date},
            flag::Flag,
        },
        message::{header, part},
    },
};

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

#[cfg(test)]
mod tests {
    use io_imap::{
        codec::{ResponseCodec, decode::Decoder},
        types::{
            fetch::MessageDataItem,
            response::{Data, Response},
        },
    };

    use crate::imap::backend::{body_structure_has_attachment, envelope_from};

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
}
