//! # Message handler
//!
//! What became of the MIME bytes a composer produced or `message send` and
//! `message add` took (stdout, a mailbox, the send path, or a mailbox then
//! the send path), which [`crate::unified::run`] routes, and the receipt it
//! prints.
//!
//! Under `--json`, a message neither saved nor sent comes out as a
//! [`MessageTemplateOutput`] rather than raw bytes, so an editor can lay it
//! out.

use std::fmt;

use anyhow::{Error, Result};
use chrono::{DateTime, FixedOffset};
use mime::{
    header::marker::{BCC, CC, FROM, SUBJECT, TO},
    tree::cst::MimeCst,
    value::address::{MimeAddressList, MimeMailbox},
};
use pimalaya_cli::{output::Bytes, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    error::{
        item::{ItemError, partial_when, write_item_errors},
        report,
    },
    unified::{
        attachment::list::attachments,
        email::{address::Address, envelope},
        message::part,
    },
};

/// What became of the bytes.
pub enum Outcome {
    /// Neither saved nor sent, so written to stdout.
    Stdout,
    /// Saved to a mailbox, and sent too when asked.
    Saved {
        /// The id the backend assigned the new message, absent when it
        /// did not report one.
        id: Option<String>,
        /// Whether it was sent as well as saved.
        sent: bool,
    },
    /// Sent without being saved, the send path returning no id.
    Sent,
    /// Sent, but the copy asked for could not be saved: the message went
    /// out, so the failure is no reason to send it again.
    Unsaved(Error),
}

/// Prints a message neither saved nor sent: its decoded fields under
/// `--json`, its bytes otherwise.
pub fn print(printer: &mut impl Printer, raw: Vec<u8>) -> Result<()> {
    if printer.is_json() {
        return printer.out(MessageTemplateOutput::parse(&raw)?);
    }

    printer.out_bytes(Bytes {
        data: raw,
        mime: "message/rfc822".into(),
    })
}

/// The receipt of a saved or sent message.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageRouteOutput {
    /// The id of the saved copy, `null` when not saved, queued, or not
    /// returned by the backend.
    pub id: Option<String>,
    /// Whether a copy was saved to a mailbox.
    pub saved: bool,
    /// Whether the message was sent, `false` while a sync engine has its
    /// send queued.
    pub sent: bool,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// What failed after the message went out (its copy, a reply's flag):
    /// the command then exits 3, and sending again would send twice.
    pub errors: Vec<ItemError>,
    /// Whether a send was asked, done or queued, which the text form
    /// names.
    #[serde(skip)]
    pub sending: bool,
}

impl MessageRouteOutput {
    /// The receipt of `outcome`, its writes `queued` for a sync engine;
    /// none for a message written to stdout.
    pub fn new(outcome: Outcome, queued: bool) -> Option<Self> {
        let (id, saved, sending, errors) = match outcome {
            Outcome::Stdout => return None,
            Outcome::Saved { id, sent } => (id, true, sent, Vec::new()),
            Outcome::Sent => (None, false, true, Vec::new()),
            Outcome::Unsaved(err) => {
                let errors = vec![ItemError::new(None, &report::coded(err))];
                (None, false, true, errors)
            }
        };

        Some(Self {
            id,
            saved,
            sent: sending && !queued,
            queued,
            errors,
            sending,
        })
    }

    /// Prints the receipt, then ends the command with the partial-outcome
    /// status when something failed after the send.
    pub fn print(self, printer: &mut impl Printer) -> Result<()> {
        let partial = partial_when(&self.errors);
        printer.out(self)?;
        partial
    }
}

impl fmt::Display for MessageRouteOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match (self.saved, self.sending) {
            (true, true) => "saving and sending",
            (true, false) => "saving",
            _ => "sending",
        };

        if self.queued {
            writeln!(f, "Message queued for {what}")?;
            return write_item_errors(f, &self.errors);
        }

        let done = match (self.saved, self.sent) {
            (true, true) => "saved and sent",
            (true, false) => "saved",
            _ => "sent",
        };

        match &self.id {
            Some(id) => writeln!(f, "Message {} successfully {done}", sanitize::text(id))?,
            None => writeln!(f, "Message successfully {done}")?,
        }

        write_item_errors(f, &self.errors)
    }
}

/// The decoded fields of a composed message, which an editor lays out
/// and hands back through the composer flags.
///
/// The body carries no signature: sending or saving appends the one the
/// account configures.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageTemplateOutput {
    /// The first `From:` mailbox, `null` without one.
    pub from: Option<Address>,
    /// The `To:` mailboxes, groups flattened.
    pub to: Vec<Address>,
    /// The `Cc:` mailboxes.
    pub cc: Vec<Address>,
    /// The `Bcc:` mailboxes.
    pub bcc: Vec<Address>,
    /// The decoded `Subject:`, `null` without one.
    pub subject: Option<String>,
    /// The `Date:` the message carries, with its offset, `null` without
    /// one.
    pub date: Option<DateTime<FixedOffset>>,
    /// The `Message-ID:` the message carries, bare, `null` without one.
    pub message_id: Option<String>,
    /// The text body, its line breaks LF, as an editor shows them.
    pub body: String,
    /// The attached files: the template carries their names, not bytes, so
    /// handing it back means passing them again through `--attach`.
    pub attachments: Vec<TemplateAttachment>,
}

/// A file attached to a composed message.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemplateAttachment {
    /// The file name it is attached under, `null` when it has none.
    pub filename: Option<String>,
    /// The MIME type, `null` when the part carries no `Content-Type`.
    pub mime: Option<String>,
    /// The size of its content, in bytes.
    pub size: u64,
}

impl MessageTemplateOutput {
    /// Decodes the headers and the text body of raw RFC 5322 bytes.
    fn parse(raw: &[u8]) -> Result<Self> {
        let message = MimeCst::parse(raw);
        let root = &message.root;
        let headers = envelope::from_raw(raw, false).unwrap_or_default();

        let mailboxes = |address: Option<MimeAddressList>| -> Vec<Address> {
            address
                .map(|address| address.mailboxes().map(mailbox).collect())
                .unwrap_or_default()
        };

        let body = part::body_text(&message).replace("\r\n", "\n");
        let attachments = attachments(&message)
            .map(|attachment| TemplateAttachment {
                filename: attachment.filename,
                mime: attachment.mime,
                size: attachment.size,
            })
            .collect();

        Ok(Self {
            from: root
                .header::<FROM>()
                .as_ref()
                .and_then(MimeAddressList::first)
                .map(mailbox),
            to: mailboxes(root.header::<TO>()),
            cc: mailboxes(root.header::<CC>()),
            bcc: mailboxes(root.header::<BCC>()),
            subject: root.header::<SUBJECT>(),
            date: headers.date,
            message_id: headers.message_id,
            body,
            attachments,
        })
    }
}

/// One mailbox of a decoded address list, its display name `None` when
/// empty.
fn mailbox(addr: &MimeMailbox) -> Address {
    Address {
        name: addr.name.clone().filter(|name| !name.is_empty()),
        email: addr.address.clone().unwrap_or_default(),
    }
}

/// Formats one mailbox as the composer flags parse it back, quoting a
/// display name that holds an RFC 5322 special such as a comma.
fn template_mailbox(addr: &Address) -> String {
    let email = addr.email.as_str();
    let Some(name) = addr.name.as_deref() else {
        return email.to_owned();
    };

    if name.contains(|c| "()<>[]:;@\\,.\"".contains(c)) {
        let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\" <{email}>")
    } else {
        format!("{name} <{email}>")
    }
}

impl fmt::Display for MessageTemplateOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(from) = &self.from {
            writeln!(f, "From: {}", template_mailbox(from))?;
        }
        for (name, list) in [("To", &self.to), ("Cc", &self.cc), ("Bcc", &self.bcc)] {
            if !list.is_empty() {
                let list: Vec<_> = list.iter().map(template_mailbox).collect();
                writeln!(f, "{name}: {}", list.join(", "))?;
            }
        }
        if let Some(subject) = &self.subject {
            writeln!(f, "Subject: {subject}")?;
        }
        writeln!(f)?;
        write!(f, "{}", self.body)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{MessageRouteOutput, MessageTemplateOutput};

    /// An id is the server's: it cannot drive the terminal.
    #[test]
    fn a_saved_id_prints_defused() {
        let output = MessageRouteOutput {
            id: Some("a\u{1b}[2J".into()),
            saved: true,
            sent: false,
            queued: false,
            errors: Vec::new(),
            sending: false,
        };

        let text = "Message a\u{fffd}[2J successfully saved\n";
        assert_eq!(output.to_string(), text);
    }

    #[test]
    fn template_decodes_headers_and_body_and_quotes_names() {
        let raw = concat!(
            "From: =?utf-8?q?Cl=C3=A9ment?= <c@example.org>\r\n",
            "To: a@example.org, Bob <b@example.org>, \"Doe, J.\" <j@example.org>\r\n",
            "Subject: =?utf-8?q?R=C3=A9union?=\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "=C3=A0 demain\r\n",
        );

        let template = MessageTemplateOutput::parse(raw.as_bytes()).unwrap();

        let json = serde_json::to_value(&template).unwrap();
        assert_eq!(
            json["from"],
            json!({"name": "Clément", "email": "c@example.org"})
        );
        assert_eq!(
            json["to"],
            json!([
                {"name": null, "email": "a@example.org"},
                {"name": "Bob", "email": "b@example.org"},
                {"name": "Doe, J.", "email": "j@example.org"},
            ])
        );
        assert_eq!(json["cc"], json!([]));
        assert_eq!(json["subject"], "Réunion");
        assert_eq!(template.body, "à demain\n");
        assert!(template.attachments.is_empty());

        let text = template.to_string();
        assert!(
            text.starts_with("From: Clément <c@example.org>\n"),
            "{text}"
        );
        let to = "To: a@example.org, Bob <b@example.org>, \"Doe, J.\" <j@example.org>\n";
        assert!(text.contains(to), "{text}");
    }

    /// A template without a sender prints `from` as `null`, and its date
    /// and Message-ID as `null` without the headers.
    #[test]
    fn a_template_without_a_sender_prints_null() {
        let raw = "To: a@example.org\r\n\r\nhi\r\n";
        let template = MessageTemplateOutput::parse(raw.as_bytes()).unwrap();

        let json = serde_json::to_value(&template).unwrap();
        assert_eq!(json["from"], serde_json::Value::Null);
        assert_eq!(json["subject"], serde_json::Value::Null);
        assert_eq!(json["date"], serde_json::Value::Null);
        assert_eq!(json["messageId"], serde_json::Value::Null);
    }

    /// The JSON template carries the date and the Message-ID the text form
    /// prints in the composed message's headers.
    #[test]
    fn a_template_carries_the_date_and_message_id_of_the_message() {
        let raw = "Date: Mon, 01 Jan 2024 10:00:00 +0100\r\n\
                   Message-ID: <c1@example.org>\r\nTo: a@example.org\r\n\r\nhi\r\n";
        let template = MessageTemplateOutput::parse(raw.as_bytes()).unwrap();

        let json = serde_json::to_value(&template).unwrap();
        assert_eq!(json["date"], "2024-01-01T10:00:00+01:00");
        assert_eq!(json["messageId"], "c1@example.org");
    }

    #[test]
    fn template_lists_the_attachments_and_writes_lf() {
        let raw = concat!(
            "To: a@example.org\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=b\r\n",
            "\r\n",
            "--b\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "\r\n",
            "> quoted\r\n",
            ">\r\n",
            "mine\r\n",
            "--b\r\n",
            "Content-Type: message/rfc822\r\n",
            "Content-Disposition: attachment; filename=inner.eml\r\n",
            "\r\n",
            "Subject: inner\r\n",
            "\r\n",
            "body\r\n",
            "--b--\r\n",
        );

        let template = MessageTemplateOutput::parse(raw.as_bytes()).unwrap();

        assert_eq!(template.body, "> quoted\n>\nmine");
        assert_eq!(template.attachments.len(), 1);
        let attachment = &template.attachments[0];
        assert_eq!(attachment.filename.as_deref(), Some("inner.eml"));
        assert_eq!(attachment.mime.as_deref(), Some("message/rfc822"));
        assert!(attachment.size > 0);
    }
}
