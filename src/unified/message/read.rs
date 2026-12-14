//! # Message read
//!
//! The `message read` command, rendering a fetched message as a header
//! block and a walk of its MIME parts, or under `--json` as a designed
//! view of its headers, bodies and parts.

use std::fmt;

use anyhow::Result;
use clap::Parser;
use humansize::{BINARY, format_size};
use mime::{
    header::marker::{DATE, IN_REPLY_TO, MESSAGE_ID, REFERENCES},
    tree::{cst::MimeCst, entity::MimeEntity, field::address::parse_mailboxes},
    value::{content_type::MimeParam, datetime::MimeDateTime},
};
use pimalaya_cli::{fields::Fields, output::Bytes, printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    account::context::Account,
    unified::{
        client::EmailClient,
        email::{
            address::Address,
            envelope::{self, Envelope},
        },
        mailbox::arg::MailboxArg,
        message::{
            header,
            part::{self, PartRole},
        },
    },
};

/// Fetch a message from a mailbox and print its headers and parts.
///
/// The read leaves the flags of the message alone, unless `--seen` is
/// given.
///
/// A minimal header block comes first, then one summary line per MIME
/// part with its `Content-*` headers and, for a plain-text part, its
/// decoded contents. An HTML part stays a summary unless it is the sole
/// text part, where its markup is printed instead.
///
/// The `[ID]` prefixing a summary is the part's position in the message,
/// the same id `attachment list` reports and `attachment download` takes.
///
/// `--json` prints the row `envelope list` prints for the message and its
/// etag beside a view of it, the same whatever the backend: its headers
/// decoded, its text and HTML bodies decoded to UTF-8, and every leaf part
/// with its id, role (body, inline or attachment), type, file name and
/// size. `--raw` dumps the
/// original RFC 5322 bytes instead. Plain output replaces terminal
/// control and bidi characters, retaining body tabs and newlines. JSON
/// and raw output keep their contents.
///
/// A message nested deeper than 8 levels, or holding more than 200 parts
/// or 500 header lines, is refused whole with the `message-too-complex`
/// code rather than read in part.
#[derive(Debug, Parser)]
pub struct MessageReadCommand {
    /// Identifier of the message.
    #[arg(value_name = "MESSAGE-ID")]
    pub id: String,
    #[command(flatten)]
    pub mailbox: MailboxArg,
    /// Write the raw RFC 5322 bytes to stdout.
    ///
    /// With the global `--json` flag the bytes come out as a base64
    /// `data` field instead, so the output stays valid JSON.
    #[arg(long)]
    pub raw: bool,
    /// Mark the message as seen, the read leaving its flags alone
    /// otherwise.
    #[arg(long)]
    pub seen: bool,
}

impl MessageReadCommand {
    /// Fetches the message and prints it, raw or rendered.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        client: &mut EmailClient,
    ) -> Result<()> {
        let mailbox = self.mailbox.resolve(account);
        let (raw, flags) = client.get_message(&mailbox, &self.id, self.seen)?;

        if self.raw {
            return printer.out_bytes(Bytes {
                data: raw,
                mime: "message/rfc822".into(),
            });
        }

        let view = MessageReadView::from_raw(&raw)?;
        let envelope = Envelope {
            id: self.id,
            flags,
            ..envelope::from_raw(&raw, true).unwrap_or_else(|| Envelope {
                size: Some(raw.len() as u64),
                ..Default::default()
            })
        };

        printer.out(MessageReadOutput {
            envelope,
            etag: None,
            view,
        })
    }
}

/// The `message read` output: under `--json` the `envelope list` row, the
/// etag and the view; as text the view alone.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageReadOutput {
    /// The message's row, its id as the command took it.
    #[serde(flatten)]
    pub envelope: Envelope,
    /// The version of the message, always `null`: a message's body never
    /// changes, and no write takes a version to match.
    pub etag: Option<String>,
    #[serde(flatten)]
    pub view: MessageReadView,
}

impl fmt::Display for MessageReadOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.view.fmt(f)
    }
}

/// The view `message read` and `message parse` print, built from the raw
/// bytes so it is the same on every backend.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageReadView {
    /// The headers a reader acts on, decoded.
    pub headers: MessageHeaders,
    /// Every `text/plain` body part decoded to UTF-8, in order, joined by
    /// a blank line; `null` when there is none.
    pub text: Option<String>,
    /// The first `text/html` body part decoded to UTF-8; `null` when
    /// there is none.
    pub html: Option<String>,
    /// Every leaf part, depth first.
    pub parts: Vec<MessagePartView>,
    #[serde(skip)]
    view: MessageView,
}

impl MessageReadView {
    /// Parses a raw message within the bounds of [`part::parse`] and
    /// builds its view: what `message read` and `message parse` print.
    pub fn from_raw(raw: &[u8]) -> Result<Self> {
        Ok(Self::new(part::parse(raw)?))
    }

    /// Builds the view of a parsed message.
    pub fn new(message: MimeCst<'_>) -> Self {
        let mut texts = Vec::new();
        let mut html = None;
        let mut parts = Vec::new();

        for leaf in part::leaves(&message) {
            let role = part::role(leaf.part);
            let mime = part::mime(leaf.part);

            if role == PartRole::Body {
                if mime == "text/plain" {
                    texts.push(part::text(leaf.part));
                } else if mime == "text/html" && html.is_none() {
                    html = Some(part::text(leaf.part));
                }
            }

            parts.push(MessagePartView {
                id: leaf.id,
                role,
                filename: part::filename(leaf.part),
                size: part::bytes(leaf.part).len() as u64,
                content_id: part::content_id(leaf.part),
                charset: part::charset(leaf.part),
                method: part::method(leaf.part),
                mime,
            });
        }

        Self {
            headers: MessageHeaders::new(&message),
            text: (!texts.is_empty()).then(|| texts.join("\n\n")),
            html,
            parts,
            view: MessageView(message.into_owned()),
        }
    }
}

impl fmt::Display for MessageReadView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.view.fmt(f)
    }
}

/// The headers of a read message.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageHeaders {
    /// The `From` mailboxes, groups flattened.
    pub from: Vec<Address>,
    /// The `To` mailboxes, groups flattened.
    pub to: Vec<Address>,
    /// The `Cc` mailboxes, groups flattened.
    pub cc: Vec<Address>,
    /// The `Bcc` mailboxes, groups flattened.
    pub bcc: Vec<Address>,
    /// The `Reply-To` mailboxes, groups flattened.
    pub reply_to: Vec<Address>,
    /// The `Sender` mailboxes.
    pub sender: Vec<Address>,
    /// The first `Disposition-Notification-To` mailboxes, groups flattened.
    pub disposition_notification_to: Vec<Address>,
    /// The subject, RFC 2047 decoded.
    pub subject: Option<String>,
    /// The date as RFC 3339, with the offset the header carries, `Z` for
    /// UTC; `null` when absent or unreadable.
    pub date: Option<String>,
    /// The `Message-ID`, without angle brackets.
    pub message_id: Option<String>,
    /// The ids of `In-Reply-To`, in order, without angle brackets, as
    /// envelopes print them.
    pub in_reply_to: Vec<String>,
    /// The ids of `References`, in order, without angle brackets.
    pub references: Vec<String>,
    /// The `Return-Path` bare address from its first field; `null` when
    /// absent, `<>`, malformed, or multi-valued.
    pub return_path: Option<String>,
    /// The `List-ID` header as found, decoded.
    pub list_id: Option<String>,
    /// The `List-Unsubscribe` header as found, decoded.
    pub list_unsubscribe: Option<String>,
    /// The `Precedence` header as found, decoded.
    pub precedence: Option<String>,
    /// The `Auto-Submitted` header as found, decoded.
    pub auto_submitted: Option<String>,
    /// The entries of each address header that are not readable as an
    /// address, dropped from the lists above.
    pub invalid: InvalidAddresses,
}

/// The address header entries unreadable as an address, as decoded text in
/// header order; group names and empty groups are no entries.
#[derive(Debug, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct InvalidAddresses {
    /// The unreadable entries of `To`.
    pub to: Vec<String>,
    /// The unreadable entries of `Cc`.
    pub cc: Vec<String>,
    /// The unreadable entries of `Bcc`.
    pub bcc: Vec<String>,
    /// The unreadable entries of `Reply-To`.
    pub reply_to: Vec<String>,
    /// The unreadable entries of `From`.
    pub from: Vec<String>,
    /// The unreadable entries of `Sender`.
    pub sender: Vec<String>,
    /// Unreadable entries of the first `Disposition-Notification-To`.
    pub disposition_notification_to: Vec<String>,
}

impl MessageHeaders {
    fn new(message: &MimeCst) -> Self {
        let root = &message.root;
        let text = |name| header::unstructured(root, name);

        let mut invalid = InvalidAddresses::default();
        let (from, from_invalid) = addresses(root, "From");
        let (to, to_invalid) = addresses(root, "To");
        let (cc, cc_invalid) = addresses(root, "Cc");
        let (bcc, bcc_invalid) = addresses(root, "Bcc");
        let (reply_to, reply_to_invalid) = addresses(root, "Reply-To");
        let (sender, sender_invalid) = addresses(root, "Sender");
        let (disposition_notification_to, disposition_notification_to_invalid) =
            addresses(root, "Disposition-Notification-To");
        invalid.from = from_invalid;
        invalid.to = to_invalid;
        invalid.cc = cc_invalid;
        invalid.bcc = bcc_invalid;
        invalid.reply_to = reply_to_invalid;
        invalid.sender = sender_invalid;
        invalid.disposition_notification_to = disposition_notification_to_invalid;

        Self {
            from,
            to,
            cc,
            bcc,
            reply_to,
            sender,
            disposition_notification_to,
            invalid,
            subject: text("Subject"),
            date: root
                .header::<DATE>()
                .filter(MimeDateTime::is_valid)
                .map(rfc3339),
            message_id: ids(root.header::<MESSAGE_ID>()).into_iter().next(),
            in_reply_to: ids(root.header::<IN_REPLY_TO>()),
            references: ids(root.header::<REFERENCES>()),
            return_path: return_path(root),
            list_id: text("List-ID"),
            list_unsubscribe: text("List-Unsubscribe"),
            precedence: text("Precedence"),
            auto_submitted: text("Auto-Submitted"),
        }
    }
}

/// A header date as RFC 3339, its offset kept, UTC spelled `Z` as every
/// instant Himalaya prints is.
fn rfc3339(date: MimeDateTime) -> String {
    let text = date.to_rfc3339();

    match date.offset {
        0 => format!("{}Z", &text[..text.len() - "+00:00".len()]),
        _ => text,
    }
}

/// One leaf part of a read message.
#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessagePartView {
    /// The id `attachment list` reports and `attachment download` takes.
    pub id: String,
    /// What the part is to the message.
    pub role: PartRole,
    /// The MIME type, lowercased.
    pub mime: String,
    /// The file name, RFC 2231 and RFC 2047 decoded; `null` when the part
    /// names none.
    pub filename: Option<String>,
    /// The size of the part once its transfer encoding is undone, in
    /// bytes.
    pub size: u64,
    /// The `Content-ID`, without angle brackets.
    pub content_id: Option<String>,
    /// The `charset` parameter, as found.
    pub charset: Option<String>,
    /// The `method` parameter of a `text/calendar` part, uppercased.
    pub method: Option<String>,
}

/// The first `Return-Path` path without angle brackets; `None` when absent,
/// `<>`, malformed, or non-single-path.
fn return_path(entity: &MimeEntity) -> Option<String> {
    let raw = header::raw_text(entity, "Return-Path")?;
    if !has_balanced_comments(&raw) {
        return None;
    }
    let stripped = strip_comments(&raw);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return None;
    }

    let addr = if let Some(inner) = trimmed.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
        // A comment inside the path leaves a space, so it is refused too.
        if inner.is_empty() || inner.contains(['<', '>']) || inner.contains(char::is_whitespace) {
            return None;
        }
        if inner.starts_with('@') {
            let (route, addr) = inner.rsplit_once(':')?;
            if !is_obs_route(route) {
                return None;
            }
            addr
        } else {
            inner
        }
    } else {
        trimmed
    };

    is_email(addr).then(|| addr.to_owned())
}

/// Whether `route` is an RFC 5322 §4.4 obsolete route domain list (`@d1,@d2`).
fn is_obs_route(route: &str) -> bool {
    !route.is_empty()
        && route
            .split(',')
            .all(|hop| hop.strip_prefix('@').is_some_and(is_domain))
}

/// Whether every comment of `value` is closed and every `)` opened, as
/// [`strip_comments`] reads them.
fn has_balanced_comments(value: &str) -> bool {
    let (mut quoted, mut escaped, mut comment) = (false, false, 0usize);

    for c in value.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted || comment > 0 {
            match c {
                '\\' => escaped = true,
                '"' if quoted => quoted = false,
                '(' if comment > 0 => comment += 1,
                ')' if comment > 0 => comment -= 1,
                _ => (),
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '(' => comment = 1,
            ')' => return false,
            _ => (),
        }
    }

    comment == 0 && !quoted
}

/// An address header's raw list: groups flattened, names RFC 2047 decoded,
/// entries without a valid email returned beside it as decoded text.
fn addresses(entity: &MimeEntity, name: &str) -> (Vec<Address>, Vec<String>) {
    let mut valid = Vec::new();
    let mut invalid = Vec::new();

    let Some(value) = header::raw_text(entity, name) else {
        return (valid, invalid);
    };

    for item in split_addresses(&value) {
        if strip_comments(&item).trim().is_empty() {
            continue;
        }

        match mailbox(&item) {
            Some(address) => valid.push(address),
            None => invalid.push(header::decode_words(item.trim()).trim().to_owned()),
        }
    }

    (valid, invalid)
}

/// Splits an address list on the commas and semicolons outside quotes,
/// comments and angle brackets, dropping group names.
fn split_addresses(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let (mut quoted, mut escaped, mut comment, mut angle) = (false, false, 0usize, false);

    for c in value.chars() {
        if escaped {
            current.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && (quoted || comment > 0) {
            current.push(c);
            escaped = true;
            continue;
        }
        if quoted {
            quoted = c != '"';
            current.push(c);
            continue;
        }
        if comment > 0 {
            match c {
                '(' => comment += 1,
                ')' => comment -= 1,
                _ => (),
            }
            current.push(c);
            continue;
        }
        match c {
            '"' => quoted = true,
            '(' => comment = 1,
            '<' => angle = true,
            '>' => angle = false,
            ',' | ';' if !angle => {
                items.push(std::mem::take(&mut current));
                continue;
            }
            ':' if !angle => {
                current.clear();
                continue;
            }
            _ => (),
        }
        current.push(c);
    }

    items.push(current);
    items
}

/// One `email`, `<email>` or `name <email>` read by mime-rs as every
/// listing reads it, comments dropped, its address valid.
fn mailbox(item: &str) -> Option<Address> {
    let item = strip_comments(item);
    let list = parse_mailboxes(item.as_bytes());
    let mut mailboxes = list.mailboxes();
    let mailbox = mailboxes.next()?;

    if mailboxes.next().is_some() {
        return None;
    }

    let email = mailbox.address.as_deref()?.trim();
    if !is_email(email) {
        return None;
    }

    let name = mailbox.name.as_deref().unwrap_or_default();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");

    Some(Address {
        name: (!name.is_empty()).then_some(name),
        email: email.to_owned(),
    })
}

/// A value without its comments, quoted strings left alone.
fn strip_comments(value: &str) -> String {
    let mut out = String::new();
    let (mut quoted, mut escaped, mut comment) = (false, false, 0usize);

    for c in value.chars() {
        if comment > 0 {
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '(') => comment += 1,
                (false, ')') => {
                    comment -= 1;
                    if comment == 0 {
                        out.push(' ');
                    }
                }
                _ => (),
            }
            continue;
        }
        if quoted {
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => quoted = false,
                _ => (),
            }
            out.push(c);
            continue;
        }
        match c {
            '"' => quoted = true,
            '(' => {
                comment = 1;
                continue;
            }
            _ => (),
        }
        out.push(c);
    }

    out
}

/// Whether an address is a dot-atom `local@domain` (RFC 5322 §3.4.1,
/// UTF-8 allowed as RFC 6532 does) with a domain of two labels or more.
///
/// NOTE: a quoted local part and a domain literal are refused, as no
/// reader relies on them and they hide what an address says.
fn is_email(email: &str) -> bool {
    let Some((local, domain)) = email.rsplit_once('@') else {
        return false;
    };

    let atext =
        |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+/=?^_`{|}~-".contains(c) || is_utf8_text(c);
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && local
            .split('.')
            .all(|atom| !atom.is_empty() && atom.chars().all(atext));

    local_ok && is_domain(domain)
}

/// Whether `domain` is two or more valid dot-separated DNS/UTF-8 labels.
fn is_domain(domain: &str) -> bool {
    let label_ok = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || is_utf8_text(c))
    };

    domain.len() <= 255 && domain.split('.').count() >= 2 && domain.split('.').all(label_ok)
}

/// A non-ASCII character that is neither a control nor a space.
fn is_utf8_text(c: char) -> bool {
    !c.is_ascii() && !c.is_control() && !c.is_whitespace()
}

/// The ids a `Message-ID`, `In-Reply-To` or `References` header holds,
/// mime-rs having dropped their angle brackets, the empty ones left out.
fn ids(value: Option<Vec<String>>) -> Vec<String> {
    value
        .unwrap_or_default()
        .into_iter()
        .map(|id| part::bare_id(&id).to_owned())
        .filter(|id| !id.is_empty())
        .collect()
}

/// The text rendering of a read message.
struct MessageView(MimeCst<'static>);

impl fmt::Display for MessageView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = &self.0;
        let root = &message.root;
        let mut headers = Fields::default();

        if let Some(date) = root.header::<DATE>() {
            headers.push("Date", date);
        }
        for name in ["From", "To", "Cc"] {
            if let Some(line) = address_line(root, name) {
                headers.push(name, sanitize::text(&line));
            }
        }
        if let Some(subject) = header::unstructured(root, "Subject") {
            headers.push("Subject", sanitize::text(&subject));
        }

        write!(f, "{headers}")?;

        let html_only = is_html_only(message);

        for part::Leaf { id, part, .. } in part::leaves(message) {
            let mime = part::mime(part);
            let size = format_size(part::bytes(part).len() as u64, BINARY);
            writeln!(f)?;
            match part::filename(part) {
                Some(name) => writeln!(
                    f,
                    "[{id}] {}, {} ({size})",
                    sanitize::text(&mime),
                    sanitize::text(&name)
                )?,
                None => writeln!(f, "[{id}] {} ({size})", sanitize::text(&mime))?,
            }
            render_part_headers(f, part)?;

            let render_body = match mime.as_str() {
                "text/html" => html_only,
                mime => mime.starts_with("text/"),
            };
            if render_body {
                let text = part::text(part);
                let text = text.trim();
                if !text.is_empty() {
                    writeln!(f)?;
                    writeln!(f, "{}", sanitize_body(text))?;
                }
            }
        }

        Ok(())
    }
}

/// Replaces unsafe body characters while retaining its text layout.
pub fn sanitize_body(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| {
            if (c.is_control() && !matches!(c, '\t' | '\n'))
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                char::REPLACEMENT_CHARACTER
            } else {
                c
            }
        })
        .collect()
}

/// Whether the sole text part of the message is a single HTML one, which
/// is what makes printing its markup worth it.
fn is_html_only(message: &MimeCst) -> bool {
    let mut html = 0;
    let mut plain = 0;
    for leaf in part::leaves(message) {
        match part::mime(leaf.part).as_str() {
            "text/html" => html += 1,
            mime if mime.starts_with("text/") => plain += 1,
            _ => (),
        }
    }
    html == 1 && plain == 0
}

/// Renders a part's own `Content-*` headers, indented under its summary
/// line, each shown only when it is present.
fn render_part_headers(f: &mut fmt::Formatter<'_>, part: &MimeEntity) -> fmt::Result {
    if part.header.get("Content-Type").is_some() {
        let ctype = part.content_type().to_content_type();
        let media = format!("{}/{}", ctype.top, ctype.sub).to_ascii_lowercase();
        let rendered = format_params(&media, &ctype.params);
        writeln!(f, "    Content-Type: {}", sanitize::text(&rendered))?;
    }
    if let Some(encoding) = header::raw_text(part, "Content-Transfer-Encoding")
        .map(|encoding| encoding.trim().to_ascii_lowercase())
        .filter(|encoding| !encoding.is_empty())
    {
        writeln!(
            f,
            "    Content-Transfer-Encoding: {}",
            sanitize::text(&encoding)
        )?;
    }
    if let Some(disposition) = part.disposition() {
        let rendered = format_params(&disposition.kind.to_ascii_lowercase(), &disposition.params);
        writeln!(f, "    Content-Disposition: {}", sanitize::text(&rendered))?;
    }
    if let Some(id) = part::content_id(part) {
        writeln!(f, "    Content-ID: {}", sanitize::text(&id))?;
    }
    if let Some(description) = header::unstructured(part, "Content-Description") {
        writeln!(
            f,
            "    Content-Description: {}",
            sanitize::text(&description)
        )?;
    }
    Ok(())
}

/// A parameter value as RFC 2045 writes it: a token as it is, anything
/// else quoted, so a `;` or `=` it holds reads as part of it.
fn param_value(value: &str) -> String {
    let tspecial = |c: char| "()<>@,;:\\\"/[]?= ".contains(c);

    if !value.is_empty() && value.chars().all(|c| c.is_ascii_graphic() && !tspecial(c)) {
        return value.to_owned();
    }

    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Formats a `Content-Type` or `Content-Disposition` value, parameters
/// included.
fn format_params(value: &str, params: &[MimeParam]) -> String {
    let mut rendered = value.to_owned();

    for param in params {
        rendered.push_str(&format!("; {}={}", param.name, param_value(&param.value)));
    }

    rendered
}

/// An address header as the JSON view reads it, `Name <email>` then the
/// unreadable entries; `None` when it holds neither.
fn address_line(entity: &MimeEntity, name: &str) -> Option<String> {
    let (valid, invalid) = addresses(entity, name);
    let valid = valid.into_iter().map(|address| match address.name {
        Some(name) => format!("{name} <{}>", address.email),
        None => address.email,
    });
    let invalid = invalid
        .into_iter()
        .map(|entry| format!("(unreadable: {entry})"));
    let entries: Vec<String> = valid.chain(invalid).collect();

    (!entries.is_empty()).then(|| entries.join(", "))
}

#[cfg(test)]
mod tests {
    use crate::base64;

    use super::*;

    fn render(raw: &[u8]) -> String {
        MessageReadView::new(part::parse(raw).expect("parse")).to_string()
    }

    /// A parameter value holding a blank, `;` or `=` prints quoted, so it
    /// cannot read as further parameters.
    #[test]
    fn a_parameter_value_that_is_no_token_is_quoted() {
        assert_eq!(param_value("report.pdf"), "report.pdf");
        assert_eq!(param_value("résumé été.pdf"), "\"résumé été.pdf\"");
        assert_eq!(param_value("a;b=\"c\""), "\"a;b=\\\"c\\\"\"");
        assert_eq!(param_value(""), "\"\"");
    }

    #[test]
    fn bodies_do_not_emit_terminal_commands_or_bidi_controls() {
        let text =
            "first\tline\r\n日本語\n\x1b[2J\x1b]52;c;YXVkaXQ=\x07\u{9b}\x7f\u{202e}end\rtail";
        let raw = format!(
            "Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
            base64::encode(text.as_bytes())
        );
        let view = MessageReadView::from_raw(raw.as_bytes()).unwrap();
        let rendered = view.to_string();
        assert!(
            !rendered
                .chars()
                .any(|c| (c.is_control() && !matches!(c, '\t' | '\n'))
                    || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        );
        assert!(rendered.contains("first\tline\n日本語\n"));
        assert!(rendered.contains("�[2J�]52;c;YXVkaXQ=�"));
        assert_eq!(view.text.as_deref(), Some(text));
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["text"], text);
    }

    #[test]
    fn message_headers_and_part_metadata_are_sanitized() {
        let encoded = format!(
            "=?utf-8?B?{}?=",
            base64::encode("audit\x1b]52;c;YQ==\x07\u{202e}".as_bytes())
        );
        let raw = format!(
            "From: {encoded} <audit@example.test>\r\nTo: {encoded} <to@example.test>\r\nCc: {encoded} <cc@example.test>\r\nSubject: {encoded}\r\nContent-Type: text/plain; name=\"{encoded}\"\r\nContent-Disposition: attachment; filename=\"{encoded}\"\r\nContent-Description: {encoded}\r\nContent-ID: <audit\x1b[2J@example.test>\r\n\r\nbody"
        );
        let rendered = render(raw.as_bytes());
        assert!(!rendered.contains('\x1b'));
        assert!(!rendered.contains('\x07'));
        assert!(!rendered.contains('\u{202e}'));
        assert!(rendered.contains("Subject:  audit�]52;c;YQ==��"));
    }

    #[test]
    fn html_only_body_is_sanitized_too() {
        let raw = b"Content-Type: text/html\r\n\r\n<p>hello\x1b[2J</p>";
        let rendered = render(raw);
        assert!(rendered.contains("<p>hello�[2J</p>"));
    }

    #[test]
    fn plain_single_part_shows_minimal_headers_and_body() {
        let raw = b"Date: Thu, 24 Jul 2025 10:00:00 +0000\r\n\
            From: Alice <alice@example.com>\r\n\
            To: Bob <bob@example.com>\r\n\
            Message-ID: <1@example.com>\r\n\
            X-Mailer: something-verbose\r\n\
            Subject: Hello\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            Hi Bob,\r\nhow are you?\r\n";

        let out = render(raw);

        assert!(out.starts_with("Date:     "), "{out}");
        assert!(
            out.contains("\nFrom:     Alice <alice@example.com>\n"),
            "{out}"
        );
        assert!(out.contains("\nTo:       Bob <bob@example.com>\n"), "{out}");
        assert!(out.contains("\nSubject:  Hello\n"), "{out}");
        assert!(!out.contains("Message-ID"));
        assert!(!out.contains("X-Mailer"));

        assert!(out.contains("[1] text/plain"));
        assert!(out.contains("Hi Bob,"));
        assert!(out.contains("how are you?"));
    }

    #[test]
    fn multipart_walks_parts_and_bodies_html_and_attachment() {
        let raw = b"From: Alice <alice@example.com>\r\n\
            Subject: Mixed\r\n\
            Content-Type: multipart/mixed; boundary=\"b\"\r\n\
            \r\n\
            --b\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            plain body\r\n\
            --b\r\n\
            Content-Type: text/html\r\n\
            \r\n\
            <p>html body</p>\r\n\
            --b\r\n\
            Content-Type: application/pdf; name=\"doc.pdf\"\r\n\
            Content-Disposition: attachment; filename=\"doc.pdf\"\r\n\
            Content-Transfer-Encoding: base64\r\n\
            \r\n\
            JVBERi0=\r\n\
            --b--\r\n";

        let out = render(raw);

        assert!(out.contains("[2] text/plain"));
        assert!(out.contains("[3] text/html"));
        assert!(out.contains("[4] application/pdf, doc.pdf"));

        assert!(out.contains("    Content-Type: application/pdf; name=doc.pdf"));
        assert!(out.contains("    Content-Transfer-Encoding: base64"));
        assert!(out.contains("    Content-Disposition: attachment; filename=doc.pdf"));

        assert!(out.contains("plain body"));
        assert!(!out.contains("<p>html body</p>"));
        assert!(!out.contains("JVBERi0"));
    }

    #[test]
    fn html_only_message_shows_its_markup() {
        let raw = b"From: Alice <alice@example.com>\r\n\
            Subject: Newsletter\r\n\
            Content-Type: text/html\r\n\
            \r\n\
            <p>hello there</p>\r\n";

        let out = render(raw);

        assert!(out.contains("[1] text/html"));
        assert!(out.contains("<p>hello there</p>"));
    }

    #[test]
    fn html_is_summarized_when_a_plain_alternative_exists() {
        let raw = b"From: Alice <alice@example.com>\r\n\
            Subject: Alt\r\n\
            Content-Type: multipart/alternative; boundary=\"b\"\r\n\
            \r\n\
            --b\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            plain body\r\n\
            --b\r\n\
            Content-Type: text/html\r\n\
            \r\n\
            <p>html body</p>\r\n\
            --b--\r\n";

        let out = render(raw);

        assert!(out.contains("plain body"));
        assert!(!out.contains("<p>html body</p>"));
    }

    fn view(raw: &[u8]) -> serde_json::Value {
        serde_json::to_value(MessageReadView::new(part::parse(raw).expect("parse"))).unwrap()
    }

    #[test]
    fn json_view_has_the_designed_shape() {
        let raw = b"Date: Thu, 24 Jul 2025 10:00:00 +0000\r\n\
            From: Alice <alice@example.com>\r\n\
            Subject: Hello\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            Hi Bob\r\n";

        let json = view(raw);

        let keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["headers", "html", "parts", "text"]);
        let headers: Vec<&str> = json["headers"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            headers,
            [
                "autoSubmitted",
                "bcc",
                "cc",
                "date",
                "dispositionNotificationTo",
                "from",
                "inReplyTo",
                "invalid",
                "listId",
                "listUnsubscribe",
                "messageId",
                "precedence",
                "references",
                "replyTo",
                "returnPath",
                "sender",
                "subject",
                "to",
            ]
        );
        assert_eq!(json["headers"]["to"], serde_json::json!([]));
        assert_eq!(
            json["headers"].get("dispositionNotificationTo"),
            Some(&serde_json::json!([]))
        );
        assert_eq!(
            json["headers"].get("returnPath"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(json["text"], "Hi Bob\r\n");
        assert_eq!(json["html"], serde_json::Value::Null);
        assert_eq!(
            json["parts"],
            serde_json::json!([{
                "id": "1",
                "role": "body",
                "mime": "text/plain",
                "filename": null,
                "size": 8,
                "contentId": null,
                "charset": null,
                "method": null,
            }])
        );
    }

    #[test]
    fn encoded_words_are_decoded_adjacent_ones_joined() {
        let raw = b"From: =?ISO-8859-1?Q?Andr=E9?= Dupont <andre@example.com>\r\n\
            To: =?UTF-8?B?w4lsb2RpZQ==?= <elodie@example.com>\r\n\
            Subject: =?UTF-8?B?w4l0w6k=?= =?UTF-8?Q?_=C3=A0_Paris?=\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            body\r\n";

        let json = view(raw);

        assert_eq!(json["headers"]["subject"], "\u{c9}t\u{e9} \u{e0} Paris");
        assert_eq!(
            json["headers"]["from"],
            serde_json::json!([{ "name": "Andr\u{e9} Dupont", "email": "andre@example.com" }])
        );
        assert_eq!(
            json["headers"]["to"],
            serde_json::json!([{ "name": "\u{c9}lodie", "email": "elodie@example.com" }])
        );
    }

    #[test]
    fn text_view_shows_unreadable_address_entries_as_the_json_view_lists_them() {
        let raw = b"From: not an address\r\nTo: ,,, <>\r\nCc: Bob <bob@example.com>, nobody\r\n\r\nbody\r\n";
        let out = render(raw);
        let line = |name: &str| {
            out.lines()
                .find(|line| line.starts_with(name))
                .map(|line| line[name.len()..].trim().to_owned())
        };

        assert_eq!(
            line("From:").as_deref(),
            Some("(unreadable: not an address)")
        );
        assert_eq!(line("To:").as_deref(), Some("(unreadable: <>)"));
        assert_eq!(
            line("Cc:").as_deref(),
            Some("Bob <bob@example.com>, (unreadable: nobody)")
        );
    }

    /// A display name quoting angle brackets and a comma is a name, as
    /// `envelope list` reads it, not an unreadable entry.
    #[test]
    fn a_quoted_name_holding_an_address_is_a_name() {
        let raw = b"From: \"Doe, John <john@x.org>\" <john@x.org>\r\n\
            To: \"Doe, John\" <john@x.org>\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            body\r\n";

        let json = view(raw);

        assert_eq!(
            json["headers"]["from"],
            serde_json::json!([{ "name": "Doe, John <john@x.org>", "email": "john@x.org" }])
        );
        assert_eq!(
            json["headers"]["to"],
            serde_json::json!([{ "name": "Doe, John", "email": "john@x.org" }])
        );
        assert_eq!(json["headers"]["invalid"]["from"], serde_json::json!([]));
    }

    #[test]
    fn address_groups_are_flattened_and_invalid_entries_dropped() {
        let raw = b"From: alice@example.com\r\n\
            To: Friends: Bob <bob@example.com>, carol@example.com;, dave@example.org\r\n\
            Cc: Undisclosed recipients:;\r\n\
            Bcc: nobody, Eve <eve@>, \"x\" <@example.com>, Frank <frank@localhost>, <grace@example.net>\r\n\
            Reply-To: \"Support, Team\" <support@example.com>\r\n\
            Sender: Mallory <mallory@example.com>\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            body\r\n";

        let json = view(raw);

        assert_eq!(
            json["headers"]["from"],
            serde_json::json!([{ "name": null, "email": "alice@example.com" }])
        );
        assert_eq!(
            json["headers"]["to"],
            serde_json::json!([
                { "name": "Bob", "email": "bob@example.com" },
                { "name": null, "email": "carol@example.com" },
                { "name": null, "email": "dave@example.org" },
            ])
        );
        assert_eq!(json["headers"]["cc"], serde_json::json!([]));
        assert_eq!(
            json["headers"]["bcc"],
            serde_json::json!([{ "name": null, "email": "grace@example.net" }])
        );
        assert_eq!(
            json["headers"]["replyTo"],
            serde_json::json!([{ "name": "Support, Team", "email": "support@example.com" }])
        );
        assert_eq!(
            json["headers"]["sender"],
            serde_json::json!([{ "name": "Mallory", "email": "mallory@example.com" }])
        );
    }

    #[test]
    fn date_keeps_its_offset_utc_as_z_and_an_unreadable_one_is_null() {
        let at = |date: &str| {
            let raw = format!("Date: {date}\r\nContent-Type: text/plain\r\n\r\nbody\r\n");
            view(raw.as_bytes())["headers"]["date"].clone()
        };

        assert_eq!(
            at("Thu, 24 Jul 2025 10:00:00 -0500"),
            "2025-07-24T10:00:00-05:00"
        );
        assert_eq!(
            at("Thu, 24 Jul 2025 10:00:00 +0530"),
            "2025-07-24T10:00:00+05:30"
        );
        assert_eq!(
            at("Thu, 24 Jul 2025 10:00:00 +0000"),
            "2025-07-24T10:00:00Z"
        );
        assert_eq!(at("Thu, 24 Jul 2025 10:00:00 GMT"), "2025-07-24T10:00:00Z");
        assert_eq!(at("not a date"), serde_json::Value::Null);
        assert_eq!(
            at("Mon, 31 Feb 2025 10:00:00 +0000"),
            serde_json::Value::Null
        );
    }

    #[test]
    fn ids_lose_their_angle_brackets() {
        let raw = b"Message-ID: <3@example.com>\r\n\
            In-Reply-To: <2@example.com> <1@example.com>\r\n\
            References: <1@example.com>\r\n <2@example.com>\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            body\r\n";

        let json = view(raw);

        assert_eq!(json["headers"]["messageId"], "3@example.com");
        assert_eq!(
            json["headers"]["inReplyTo"],
            serde_json::json!(["2@example.com", "1@example.com"])
        );
        assert_eq!(
            json["headers"]["references"],
            serde_json::json!(["1@example.com", "2@example.com"])
        );
    }

    #[test]
    fn list_headers_are_kept_as_found() {
        let raw = b"List-ID: =?UTF-8?Q?Caf=C3=A9?= news <news.example.com>\r\n\
            List-Unsubscribe: <mailto:leave@example.com>,\r\n <https://example.com/leave>\r\n\
            Precedence: bulk\r\n\
            Auto-Submitted: auto-generated\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            body\r\n";

        let json = view(raw);

        assert_eq!(
            json["headers"]["listId"],
            "Caf\u{e9} news <news.example.com>"
        );
        assert_eq!(
            json["headers"]["listUnsubscribe"],
            "<mailto:leave@example.com>, <https://example.com/leave>"
        );
        assert_eq!(json["headers"]["precedence"], "bulk");
        assert_eq!(json["headers"]["autoSubmitted"], "auto-generated");
        assert_eq!(json["headers"]["subject"], serde_json::Value::Null);
    }

    #[test]
    fn bodies_are_decoded_by_their_charset_and_transfer_encoding() {
        let cp1252 = base64::encode(b"5 \x80 l\x92heure");
        let raw = format!(
            "Content-Type: multipart/mixed; boundary=\"b\"\r\n\
            \r\n\
            --b\r\n\
            Content-Type: text/plain; charset=ISO-8859-1\r\n\
            Content-Transfer-Encoding: quoted-printable\r\n\
            \r\n\
            caf=E9 cr=E8me=\r\n br=FBl=E9e\r\n\
            --b\r\n\
            Content-Type: text/plain; charset=windows-1252\r\n\
            Content-Transfer-Encoding: base64\r\n\
            \r\n\
            {cp1252}\r\n\
            --b--\r\n"
        );

        let json = view(raw.as_bytes());

        assert_eq!(
            json["text"],
            "caf\u{e9} cr\u{e8}me br\u{fb}l\u{e9}e\n\n5 \u{20ac} l\u{2019}heure"
        );
        assert_eq!(json["parts"][0]["charset"], "ISO-8859-1");
        assert_eq!(json["parts"][1]["charset"], "windows-1252");
        assert_eq!(json["parts"][0]["size"], 17);
        assert_eq!(json["parts"][1]["size"], 11);
    }

    #[test]
    fn an_unknown_charset_reads_lossily() {
        let raw = b"Content-Type: text/plain; charset=x-unknown\r\n\
            \r\n\
            ok \xff\r\n";

        let json = view(raw);

        assert_eq!(json["text"], "ok \u{fffd}\r\n");
    }

    #[test]
    fn nested_alternative_in_mixed_gives_bodies_and_an_attachment() {
        let raw = b"Content-Type: multipart/mixed; boundary=\"outer\"\r\n\
            \r\n\
            --outer\r\n\
            Content-Type: multipart/alternative; boundary=\"inner\"\r\n\
            \r\n\
            --inner\r\n\
            Content-Type: text/plain; charset=utf-8\r\n\
            \r\n\
            plain body\r\n\
            --inner\r\n\
            Content-Type: text/html; charset=utf-8\r\n\
            \r\n\
            <p>html body</p>\r\n\
            --inner--\r\n\
            \r\n\
            --outer\r\n\
            Content-Type: application/pdf; name=\"doc.pdf\"\r\n\
            Content-Disposition: attachment; filename=\"doc.pdf\"\r\n\
            Content-Transfer-Encoding: base64\r\n\
            \r\n\
            JVBERi0=\r\n\
            --outer--\r\n";

        let json = view(raw);

        assert_eq!(json["text"], "plain body");
        assert_eq!(json["html"], "<p>html body</p>");
        let parts: Vec<(&str, &str, &str)> = json["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| {
                (
                    part["id"].as_str().unwrap(),
                    part["role"].as_str().unwrap(),
                    part["mime"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            parts,
            [
                ("3", "body", "text/plain"),
                ("4", "body", "text/html"),
                ("5", "attachment", "application/pdf"),
            ]
        );
        assert_eq!(json["parts"][2]["filename"], "doc.pdf");
        assert_eq!(json["parts"][2]["size"], 5);
    }

    #[test]
    fn an_attached_message_is_one_attachment_part() {
        let raw = b"Subject: Outer\r\n\
            Content-Type: multipart/mixed; boundary=\"b\"\r\n\
            \r\n\
            --b\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            see attached\r\n\
            --b\r\n\
            Content-Type: message/rfc822\r\n\
            \r\n\
            Subject: Inner\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            inner body\r\n\
            --b--\r\n";

        let json = view(raw);

        assert_eq!(json["headers"]["subject"], "Outer");
        assert_eq!(json["text"], "see attached");
        let parts = json["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[1]["id"], "3");
        assert_eq!(parts[1]["role"], "attachment");
        assert_eq!(parts[1]["mime"], "message/rfc822");
        assert_eq!(parts[1]["filename"], serde_json::Value::Null);
        let inner = b"Subject: Inner\r\nContent-Type: text/plain\r\n\r\ninner body";
        assert_eq!(parts[1]["size"], inner.len());
    }

    #[test]
    fn rfc2231_filenames_are_decoded() {
        let raw = b"Content-Type: multipart/mixed; boundary=\"b\"\r\n\
            \r\n\
            --b\r\n\
            Content-Type: application/pdf\r\n\
            Content-Disposition: attachment;\r\n filename*0*=utf-8''r%C3%A9sum;\r\n filename*1*=%C3%A9.pdf\r\n\
            \r\n\
            x\r\n\
            --b\r\n\
            Content-Type: text/plain\r\n\
            Content-Disposition: attachment; filename*=iso-8859-1'fr'caf%E9.txt\r\n\
            \r\n\
            y\r\n\
            --b\r\n\
            Content-Type: application/octet-stream; name=\"=?UTF-8?B?w6l0w6kucG5n?=\"\r\n\
            \r\n\
            z\r\n\
            --b--\r\n";

        let json = view(raw);

        assert_eq!(json["parts"][0]["filename"], "r\u{e9}sum\u{e9}.pdf");
        assert_eq!(json["parts"][1]["filename"], "caf\u{e9}.txt");
        assert_eq!(json["parts"][1]["role"], "attachment");
        assert_eq!(json["parts"][2]["filename"], "\u{e9}t\u{e9}.png");
        assert_eq!(json["text"], serde_json::Value::Null);
    }

    #[test]
    fn roles_follow_the_rule() {
        let raw = b"Content-Type: multipart/related; boundary=\"b\"\r\n\
            \r\n\
            --b\r\n\
            Content-Type: text/html\r\n\
            \r\n\
            <img src=\"cid:logo@example.com\">\r\n\
            --b\r\n\
            Content-Type: image/png\r\n\
            Content-ID: <logo@example.com>\r\n\
            Content-Transfer-Encoding: base64\r\n\
            \r\n\
            iVBORw==\r\n\
            --b\r\n\
            Content-Type: image/gif\r\n\
            Content-Disposition: inline\r\n\
            \r\n\
            GIF\r\n\
            --b\r\n\
            Content-Type: image/jpeg\r\n\
            \r\n\
            JPG\r\n\
            --b\r\n\
            Content-Type: text/plain; name=\"notes.txt\"\r\n\
            \r\n\
            notes\r\n\
            --b\r\n\
            Content-Type: text/calendar; charset=UTF-8; method=request\r\n\
            \r\n\
            BEGIN:VCALENDAR\r\n\
            END:VCALENDAR\r\n\
            --b\r\n\
            Content-Type: image/png\r\n\
            Content-ID: <photo@example.com>\r\n\
            Content-Disposition: attachment; filename=\"photo.png\"\r\n\
            \r\n\
            PNG\r\n\
            --b--\r\n";

        let json = view(raw);

        let roles: Vec<&str> = json["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| part["role"].as_str().unwrap())
            .collect();
        assert_eq!(
            roles,
            [
                "body",
                "inline",
                "inline",
                "attachment",
                "attachment",
                "attachment",
                "attachment"
            ]
        );
        assert_eq!(json["parts"][1]["contentId"], "logo@example.com");
        assert_eq!(json["parts"][1]["size"], 4);
        assert_eq!(json["parts"][5]["mime"], "text/calendar");
        assert_eq!(json["parts"][5]["method"], "REQUEST");
        assert_eq!(json["parts"][5]["charset"], "UTF-8");
        assert_eq!(json["parts"][0]["method"], serde_json::Value::Null);
        assert_eq!(json["html"], "<img src=\"cid:logo@example.com\">");
        assert_eq!(json["text"], serde_json::Value::Null);
    }

    #[test]
    fn utf8_bytes_labelled_us_ascii_read_as_utf8() {
        let raw = b"From: a@exemple.test\r\nSubject: ASCII\r\nContent-Type: text/plain; charset=us-ascii\r\n\r\nD\xc3\xa9clar\xc3\xa9 ASCII mais en UTF-8";

        let json = view(raw);

        assert_eq!(json["text"], "D\u{e9}clar\u{e9} ASCII mais en UTF-8");
        assert_eq!(json["parts"][0]["charset"], "us-ascii");
    }

    #[test]
    fn non_utf8_bytes_labelled_us_ascii_keep_their_decoding() {
        let raw = b"Content-Type: text/html; charset=us-ascii\r\n\r\n<p>caf\xe9</p>";

        let json = view(raw);

        assert_eq!(json["html"], "<p>caf\u{e9}</p>");
    }

    #[test]
    fn a_raw_8bit_subject_reads_as_windows_1252_or_utf8() {
        let raw = b"From: a@exemple.test\r\nSubject: Caf\xe9 \x80\r\nContent-Type: text/plain; charset=windows-1252\r\n\r\nPrix : 12 \x80 \x96 \x9c fin";

        let json = view(raw);

        assert_eq!(json["headers"]["subject"], "Caf\u{e9} \u{20ac}");
        assert_eq!(json["text"], "Prix : 12 \u{20ac} \u{2013} \u{153} fin");

        let raw = "Subject: Caf\u{e9} \u{20ac}\r\n\r\nx".as_bytes();
        assert_eq!(view(raw)["headers"]["subject"], "Caf\u{e9} \u{20ac}");
    }

    #[test]
    fn raw_8bit_names_and_filenames_read_as_windows_1252() {
        let raw = b"From: Andr\xe9 <andre@example.com>\r\n\
            To: \"Z\xc3\xa9lie\" <zelie@example.com>\r\n\
            Content-Type: multipart/mixed; boundary=\"b\"\r\n\
            \r\n\
            --b\r\n\
            Content-Type: application/pdf\r\n\
            Content-Disposition: attachment; filename=\"r\xe9sum\xe9.pdf\"\r\n\
            \r\n\
            x\r\n\
            --b--\r\n";

        let json = view(raw);

        assert_eq!(json["headers"]["from"][0]["name"], "Andr\u{e9}");
        assert_eq!(json["headers"]["to"][0]["name"], "Z\u{e9}lie");
        assert_eq!(json["parts"][0]["filename"], "r\u{e9}sum\u{e9}.pdf");
    }

    #[test]
    fn a_character_split_across_encoded_words_is_rebuilt() {
        let raw = b"From: a@exemple.test\r\nSubject: =?utf-8?B?Q2Fmw6kg?= =?utf-8?B?ww==?= =?utf-8?B?qXTDqQ==?= fin =?iso-8859-1?Q?=E9t=E9?=\r\n\r\nx";

        let json = view(raw);

        assert_eq!(
            json["headers"]["subject"],
            "Caf\u{e9} \u{e9}t\u{e9} fin \u{e9}t\u{e9}"
        );
    }

    #[test]
    fn split_encoded_words_rebuild_names_and_filenames() {
        let raw =
            b"From: =?utf-8?B?w4lsb2Rp?= =?utf-8?B?ZSBD?= =?utf-8?B?w6k=?= <e@example.com>\r\n\
            Content-Type: multipart/mixed; boundary=\"b\"\r\n\
            \r\n\
            --b\r\n\
            Content-Type: application/pdf; name=\"=?utf-8?B?w6k=?= =?utf-8?B?dMOp?=.pdf\"\r\n\
            \r\n\
            x\r\n\
            --b--\r\n";

        let json = view(raw);

        assert_eq!(json["headers"]["from"][0]["name"], "\u{c9}lodie C\u{e9}");
        assert_eq!(json["parts"][0]["filename"], "\u{e9}t\u{e9}.pdf");
    }

    #[test]
    fn an_invalid_content_type_is_plain_us_ascii_text() {
        let raw = b"From: a@exemple.test\nSubject: LF seulement\nContent-Type: text/\nDate: pas une date\n\nCorps en LF";

        let json = view(raw);

        assert_eq!(json["text"], "Corps en LF");
        assert_eq!(json["headers"]["subject"], "LF seulement");
        assert_eq!(json["headers"]["date"], serde_json::Value::Null);
        assert_eq!(json["parts"][0]["role"], "body");
        assert_eq!(json["parts"][0]["mime"], "text/plain");
        assert_eq!(json["parts"][0]["charset"], "us-ascii");

        for ctype in ["textplain", "/plain", "text/pl ain", "text/plain/x"] {
            let raw = format!("Content-Type: {ctype}\r\n\r\nD\u{e9}j\u{e0}");
            let json = view(raw.as_bytes());
            assert_eq!(json["parts"][0]["mime"], "text/plain", "{ctype}");
            assert_eq!(json["text"], "D\u{e9}j\u{e0}", "{ctype}");
        }
    }

    #[test]
    fn unreadable_entries_are_listed_apart() {
        let raw = b"From: alice@example.com\r\n\
            To: Team: Bob <bob@example.com>, carol@example.com;, nobody\r\n\
            Cc: a@localhost, \"john doe\"@example.com, =?UTF-8?Q?Caf=C3=A9?=\r\n\
            Bcc: Undisclosed-recipients:;\r\n\
            Reply-To: Empty:;, (a comment), dave@example.org,\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            body\r\n";

        let json = view(raw);

        assert_eq!(
            json["headers"]["to"],
            serde_json::json!([
                { "name": "Bob", "email": "bob@example.com" },
                { "name": null, "email": "carol@example.com" },
            ])
        );
        assert_eq!(
            json["headers"]["invalid"],
            serde_json::json!({
                "to": ["nobody"],
                "cc": ["a@localhost", "\"john doe\"@example.com", "Caf\u{e9}"],
                "bcc": [],
                "replyTo": [],
                "from": [],
                "sender": [],
                "dispositionNotificationTo": [],
            })
        );
        assert_eq!(json["headers"]["cc"], serde_json::json!([]));
        assert_eq!(json["headers"]["bcc"], serde_json::json!([]));
        assert_eq!(
            json["headers"]["replyTo"],
            serde_json::json!([{ "name": null, "email": "dave@example.org" }])
        );
    }

    #[test]
    fn valid_headers_list_no_invalid_entry() {
        let raw = b"From: Alice <alice@example.com>\r\n\
            To: bob@example.com, \"Dupont, Anne\" <anne@example.com>\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            body\r\n";

        let json = view(raw);

        for field in [
            "to",
            "cc",
            "bcc",
            "replyTo",
            "from",
            "sender",
            "dispositionNotificationTo",
        ] {
            assert_eq!(
                json["headers"]["invalid"][field],
                serde_json::json!([]),
                "{field}"
            );
        }
    }

    #[test]
    fn invalid_entries_are_in_header_order() {
        let raw = b"To: x, alice@example.com, y <y@nowhere>, Zed\r\n\r\nbody\r\n";

        let json = view(raw);

        assert_eq!(
            json["headers"]["invalid"]["to"],
            serde_json::json!(["x", "y <y@nowhere>", "Zed"])
        );
    }

    #[test]
    fn disposition_notification_to_reads_single_named_and_multiple_addresses() {
        let single = view(b"Disposition-Notification-To: mdn@example.com\r\n\r\nbody\r\n");
        assert_eq!(
            single["headers"]["dispositionNotificationTo"],
            serde_json::json!([{ "name": null, "email": "mdn@example.com" }])
        );
        assert_eq!(
            single["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!([])
        );

        let angled = view(b"Disposition-Notification-To: <mdn@example.com>\r\n\r\nbody\r\n");
        assert_eq!(
            angled["headers"]["dispositionNotificationTo"],
            serde_json::json!([{ "name": null, "email": "mdn@example.com" }])
        );

        let named = view(
            b"Disposition-Notification-To: =?UTF-8?Q?Ren=C3=A9?= Dupont <rene@example.com>\r\n\r\nbody\r\n",
        );
        assert_eq!(
            named["headers"]["dispositionNotificationTo"],
            serde_json::json!([{ "name": "Ren\u{e9} Dupont", "email": "rene@example.com" }])
        );

        let multiple = view(
            b"Disposition-Notification-To: Alice <alice@example.com>, bob@example.com\r\n\r\nbody\r\n",
        );
        assert_eq!(
            multiple["headers"]["dispositionNotificationTo"],
            serde_json::json!([
                { "name": "Alice", "email": "alice@example.com" },
                { "name": null, "email": "bob@example.com" },
            ])
        );

        let grouped = view(
            b"disposition-notification-to: Receipts: Alice <alice@example.com>, bob@example.com;\r\n\r\nbody\r\n",
        );
        assert_eq!(
            grouped["headers"]["dispositionNotificationTo"],
            serde_json::json!([
                { "name": "Alice", "email": "alice@example.com" },
                { "name": null, "email": "bob@example.com" },
            ])
        );
    }

    #[test]
    fn disposition_notification_to_handles_malformed_empty_and_absent() {
        let malformed = view(b"Disposition-Notification-To: not-an-address\r\n\r\nbody\r\n");
        assert_eq!(
            malformed["headers"]["dispositionNotificationTo"],
            serde_json::json!([])
        );
        assert_eq!(
            malformed["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!(["not-an-address"])
        );

        let mixed = view(
            b"Disposition-Notification-To: Alice <alice@example.com>, nobody, a@localhost\r\n\r\nbody\r\n",
        );
        assert_eq!(
            mixed["headers"]["dispositionNotificationTo"],
            serde_json::json!([{ "name": "Alice", "email": "alice@example.com" }])
        );
        assert_eq!(
            mixed["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!(["nobody", "a@localhost"])
        );

        let empty = view(b"Disposition-Notification-To:   \r\n\r\nbody\r\n");
        assert_eq!(
            empty["headers"]["dispositionNotificationTo"],
            serde_json::json!([])
        );
        assert_eq!(
            empty["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!([])
        );

        let absent = view(b"From: alice@example.com\r\n\r\nbody\r\n");
        assert_eq!(
            absent["headers"].get("dispositionNotificationTo"),
            Some(&serde_json::json!([]))
        );
        assert_eq!(
            absent["headers"]["invalid"].get("dispositionNotificationTo"),
            Some(&serde_json::json!([]))
        );
    }

    #[test]
    fn disposition_notification_to_repeated_headers_use_first_field() {
        let valid_valid = view(
            b"Disposition-Notification-To: Alice <alice@example.com>\r\n\
              Disposition-Notification-To: Bob <bob@example.com>\r\n\
              \r\nbody\r\n",
        );
        assert_eq!(
            valid_valid["headers"]["dispositionNotificationTo"],
            serde_json::json!([{ "name": "Alice", "email": "alice@example.com" }])
        );
        assert_eq!(
            valid_valid["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!([])
        );

        let malformed_valid = view(
            b"Disposition-Notification-To: not-an-address\r\n\
              Disposition-Notification-To: Bob <bob@example.com>\r\n\
              \r\nbody\r\n",
        );
        assert_eq!(
            malformed_valid["headers"]["dispositionNotificationTo"],
            serde_json::json!([])
        );
        assert_eq!(
            malformed_valid["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!(["not-an-address"])
        );

        let empty_valid = view(
            b"Disposition-Notification-To:   \r\n\
              Disposition-Notification-To: Bob <bob@example.com>\r\n\
              \r\nbody\r\n",
        );
        assert_eq!(
            empty_valid["headers"]["dispositionNotificationTo"],
            serde_json::json!([])
        );
        assert_eq!(
            empty_valid["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!([])
        );

        let valid_malformed = view(
            b"Disposition-Notification-To: Alice <alice@example.com>\r\n\
              Disposition-Notification-To: not-an-address\r\n\
              \r\nbody\r\n",
        );
        assert_eq!(
            valid_malformed["headers"]["dispositionNotificationTo"],
            serde_json::json!([{ "name": "Alice", "email": "alice@example.com" }])
        );
        assert_eq!(
            valid_malformed["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!([])
        );

        let mixed_case_first = view(
            b"dIsPoSiTiOn-nOtIfIcAtIoN-tO: Alice <alice@example.com>\r\n\
              Disposition-Notification-To: Bob <bob@example.com>\r\n\
              \r\nbody\r\n",
        );
        assert_eq!(
            mixed_case_first["headers"]["dispositionNotificationTo"],
            serde_json::json!([{ "name": "Alice", "email": "alice@example.com" }])
        );
        assert_eq!(
            mixed_case_first["headers"]["invalid"]["dispositionNotificationTo"],
            serde_json::json!([])
        );
    }

    #[test]
    fn return_path_reads_address_null_path_and_absent() {
        let addr = view(b"Return-Path: <bounce@example.com>\r\n\r\nbody\r\n");
        assert_eq!(addr["headers"]["returnPath"], "bounce@example.com");

        let bare = view(b"return-path: bounce@example.com\r\n\r\nbody\r\n");
        assert_eq!(bare["headers"]["returnPath"], "bounce@example.com");

        let commented = view(b"Return-Path: <bounce@example.com> (bounces)\r\n\r\nbody\r\n");
        assert_eq!(commented["headers"]["returnPath"], "bounce@example.com");

        let leading_comment = view(b"Return-Path: (bounces) <bounce@example.com>\r\n\r\nbody\r\n");
        assert_eq!(
            leading_comment["headers"]["returnPath"],
            "bounce@example.com"
        );

        let nested_comment =
            view(b"Return-Path: <bounce@example.com> (outer (inner))\r\n\r\nbody\r\n");
        assert_eq!(
            nested_comment["headers"]["returnPath"],
            "bounce@example.com"
        );

        let routed = view(b"Return-Path: <@relay.example:bounce@example.com>\r\n\r\nbody\r\n");
        assert_eq!(routed["headers"]["returnPath"], "bounce@example.com");

        let multi_routed =
            view(b"Return-Path: <@r1.example,@r2.example:bounce@example.com>\r\n\r\nbody\r\n");
        assert_eq!(multi_routed["headers"]["returnPath"], "bounce@example.com");

        let folded = view(b"Return-Path:\r\n <bounce@example.com>\r\n\r\nbody\r\n");
        assert_eq!(folded["headers"]["returnPath"], "bounce@example.com");

        let duplicate = view(
            b"Return-Path: <first@example.com>\r\nReturn-Path: <second@example.com>\r\n\r\nbody\r\n",
        );
        assert_eq!(duplicate["headers"]["returnPath"], "first@example.com");

        for case in [
            "Return-Path: <>\r\n\r\nbody\r\n",
            "Return-Path: <   >\r\n\r\nbody\r\n",
            "Return-Path: <>\r\nReturn-Path: <second@example.com>\r\n\r\nbody\r\n",
            "Return-Path: malformed\r\nReturn-Path: <second@example.com>\r\n\r\nbody\r\n",
            "Return-Path: Alice <bounce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: Group: bounce@example.com;\r\n\r\nbody\r\n",
            "Return-Path: <bounce@example.com>,\r\n\r\nbody\r\n",
            "Return-Path: , <bounce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: garbage:bounce@example.com\r\n\r\nbody\r\n",
            "Return-Path: <garbage:bounce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <<bounce@example.com>>\r\n\r\nbody\r\n",
            "Return-Path: <a@example.com>, <b@example.com>\r\n\r\nbody\r\n",
            "Return-Path: < bounce@example.com >\r\n\r\nbody\r\n",
            "Return-Path: <bounce @example.com>\r\n\r\nbody\r\n",
            "Return-Path: <bounce@exam ple.com>\r\n\r\nbody\r\n",
            "Return-Path: <@relay.example :bounce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <@r1.example, @r2.example:bounce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <@r1.example ,@r2.example:bounce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <@relay.example:\tbounce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <bounce@\r\n example.com>\r\n\r\nbody\r\n",
            "Return-Path: <bou\r\n nce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <bounce@example.com>\r\n , <other@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <bounce@example.com> (unterminated\r\n\r\nbody\r\n",
            "Return-Path: <bounce@example.com> (outer (inner)\r\n\r\nbody\r\n",
            "Return-Path: <bounce@example.com> )\r\n\r\nbody\r\n",
            "Return-Path: <bounce@example.com> (unterminated, <other@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <bo(comment)unce@example.com>\r\n\r\nbody\r\n",
            "Return-Path: <bounce@exam(comment)ple.com>\r\n\r\nbody\r\n",
            "Return-Path: bo(comment)unce@example.com\r\n\r\nbody\r\n",
            "Return-Path: not-an-address\r\n\r\nbody\r\n",
            "Return-Path:   \r\n\r\nbody\r\n",
            "From: alice@example.com\r\n\r\nbody\r\n",
        ] {
            let parsed = view(case.as_bytes());
            assert_eq!(
                parsed["headers"].get("returnPath"),
                Some(&serde_json::Value::Null),
                "{case}"
            );
        }
    }

    #[test]
    fn plain_text_output_ignores_disposition_notification_to_and_return_path() {
        let base = b"Date: Thu, 24 Jul 2025 10:00:00 +0000\r\n\
            From: Alice <alice@example.com>\r\n\
            To: Bob <bob@example.com>\r\n\
            Subject: Hello\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            Hi Bob\r\n";
        let with_mdn = b"Date: Thu, 24 Jul 2025 10:00:00 +0000\r\n\
            From: Alice <alice@example.com>\r\n\
            To: Bob <bob@example.com>\r\n\
            Return-Path: <bounce@example.com>\r\n\
            Disposition-Notification-To: Alice <alice@example.com>\r\n\
            Subject: Hello\r\n\
            Content-Type: text/plain\r\n\
            \r\n\
            Hi Bob\r\n";

        let out = render(with_mdn);

        assert_eq!(out, render(base));
        assert!(!out.contains("Return-Path"));
        assert!(!out.contains("Disposition-Notification-To"));
    }
}
