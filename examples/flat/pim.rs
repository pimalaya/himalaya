//! The contract, as io-pim would hold it: the error, the mailbox, the
//! envelope with the header and part rules every binding reads it by, one
//! trait per capability, the send that files its copy, and the SASL
//! credentials with their secret, which every SASL binding (IMAP, SMTP)
//! shares.

use std::{
    collections::HashMap,
    fmt, iter, str,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, FixedOffset};
use io_free::{io::Io, vocab::Yields};
use io_process::{ProcessAsk, ProcessCommand, ProcessExec};
use io_sasl::{
    login::SaslLoginCreds, mechanism::Sasl, rfc4505::anonymous::SaslAnonymousCreds,
    rfc4616::plain::SaslPlainCreds, rfc5802::SaslScramCreds,
    rfc7628::oauthbearer::SaslOauthbearerCreds, xoauth2::SaslXoauth2Creds,
};
use mime::codec::{charset::transcode, rfc2047::decode_text};
use secrecy::SecretString;

/// What went wrong, as a stable number and a kebab-case name.
#[derive(Clone, Copy, Debug)]
#[repr(u16)]
pub enum PimErrorCode {
    Unsupported = 1,
    Secret = 3,
    Session = 4,
    Backend = 5,
    MailboxUnreadable = 6,
    MailboxNotFound = 7,
    MessageUnreadable = 8,
    MessageInvalid = 9,
    RecipientRefused = 10,
    PermissionDenied = 11,
    QuotaExceeded = 12,
    RateLimited = 13,
}

impl PimErrorCode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Secret => "secret",
            Self::Session => "session",
            Self::Backend => "backend",
            Self::MailboxUnreadable => "mailbox-unreadable",
            Self::MailboxNotFound => "mailbox-not-found",
            Self::MessageUnreadable => "message-unreadable",
            Self::MessageInvalid => "message-invalid",
            Self::RecipientRefused => "recipient-refused",
            Self::PermissionDenied => "permission-denied",
            Self::QuotaExceeded => "quota-exceeded",
            Self::RateLimited => "rate-limited",
        }
    }
}

/// The one error of the contract: a code, the text the user reads and the
/// causes printed below it, outermost first.
#[derive(Debug)]
pub struct PimError {
    pub code: PimErrorCode,
    pub text: String,
    pub sources: Vec<String>,
}

impl PimError {
    pub fn new(code: PimErrorCode, text: impl ToString) -> Self {
        let (text, sources) = (text.to_string(), Vec::new());
        Self {
            code,
            text,
            sources,
        }
    }

    /// The error worded as `err`, its causes as the sources.
    pub fn caused(code: PimErrorCode, err: &dyn std::error::Error) -> Self {
        let sources = iter::successors(err.source(), |err| err.source());
        let sources = sources.map(ToString::to_string).collect();
        let text = err.to_string();
        Self {
            code,
            text,
            sources,
        }
    }
}

impl fmt::Display for PimError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: {}", self.code.name(), self.text)
    }
}

impl std::error::Error for PimError {}

pub type Result<T> = std::result::Result<T, PimError>;

/// A mailbox, the same whatever the backend; counts are `None` when the
/// backend does not give them.
pub struct PimMailbox {
    pub id: String,
    pub name: String,
    pub role: Option<PimMailboxRole>,
    pub total: Option<u64>,
    pub unread: Option<u64>,
}

/// The special-use role of a mailbox (RFC 6154, RFC 8621).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PimMailboxRole {
    Inbox,
    All,
    Archive,
    Drafts,
    Flagged,
    Important,
    Junk,
    Sent,
    Subscribed,
    Trash,
}

/// Each role and its lowercase wire spelling, `spam` a second one of junk.
const ROLES: [(PimMailboxRole, &str); 11] = [
    (PimMailboxRole::Inbox, "inbox"),
    (PimMailboxRole::All, "all"),
    (PimMailboxRole::Archive, "archive"),
    (PimMailboxRole::Drafts, "drafts"),
    (PimMailboxRole::Flagged, "flagged"),
    (PimMailboxRole::Important, "important"),
    (PimMailboxRole::Junk, "junk"),
    (PimMailboxRole::Junk, "spam"),
    (PimMailboxRole::Sent, "sent"),
    (PimMailboxRole::Subscribed, "subscribed"),
    (PimMailboxRole::Trash, "trash"),
];

impl PimMailboxRole {
    /// Reads a role off its wire spelling, one leading `\` stripped and
    /// case insensitive, `None` for one no registry knows.
    pub fn known(raw: &str) -> Option<Self> {
        let raw = raw.trim_start_matches('\\').to_ascii_lowercase();
        ROLES
            .iter()
            .find(|(_, name)| *name == raw)
            .map(|(role, _)| *role)
    }

    /// The lowercase wire spelling.
    pub fn name(self) -> &'static str {
        ROLES
            .iter()
            .find(|(role, _)| *role == self)
            .map_or("", |r| r.1)
    }
}

/// A listing: the mailboxes, and the error of each one that could not be
/// read, by id (`None` when the backend could not name it).
pub struct PimMailboxes {
    pub mailboxes: Vec<PimMailbox>,
    pub errors: Vec<(Option<String>, PimError)>,
}

/// The contract: one trait per capability, unsupported by default,
/// generic over the vocabulary of the host that runs it. The counts are
/// asked with `counts`, a backend without them ignoring it.
#[allow(async_fn_in_trait)]
pub trait PimMailboxList<V> {
    async fn mailbox_list(&mut self, _io: Io<V>, _counts: bool) -> Result<PimMailboxes> {
        Err(PimError::new(PimErrorCode::Unsupported, "mailbox list"))
    }
}

/// A message summary, enough to list it without its body.
#[derive(Default)]
pub struct PimEnvelope {
    pub id: String,
    pub message_id: Option<String>,
    pub in_reply_to: Vec<String>,
    pub flags: Vec<PimFlag>,
    pub subject: Option<String>,
    pub from: Vec<PimAddress>,
    pub to: Vec<PimAddress>,
    pub date: Option<DateTime<FixedOffset>>,
    pub size: Option<u64>,
    pub has_attachment: Option<bool>,
}

/// An address and its display name.
pub struct PimAddress {
    pub name: Option<String>,
    pub email: String,
}

/// A flag as the backend spells it, and the IANA keyword it stands for.
pub struct PimFlag {
    pub raw: String,
    pub iana: Option<PimFlagIana>,
}

/// The IANA mail keywords, in the order flags sort in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PimFlagIana {
    Seen,
    Answered,
    Flagged,
    Draft,
    Deleted,
    Forwarded,
    Junk,
    NotJunk,
    Phishing,
    Important,
    MdnSent,
}

/// Each keyword in its order, its canonical spelling and its name.
const FLAGS: [(PimFlagIana, &str, &str); 11] = [
    (PimFlagIana::Seen, "\\Seen", "seen"),
    (PimFlagIana::Answered, "\\Answered", "answered"),
    (PimFlagIana::Flagged, "\\Flagged", "flagged"),
    (PimFlagIana::Draft, "\\Draft", "draft"),
    (PimFlagIana::Deleted, "\\Deleted", "deleted"),
    (PimFlagIana::Forwarded, "$Forwarded", "forwarded"),
    (PimFlagIana::Junk, "$Junk", "junk"),
    (PimFlagIana::NotJunk, "$NotJunk", "not-junk"),
    (PimFlagIana::Phishing, "$Phishing", "phishing"),
    (PimFlagIana::Important, "$Important", "important"),
    (PimFlagIana::MdnSent, "$MDNSent", "mdn-sent"),
];

impl PimFlag {
    /// A flag as spelled, its keyword read with one leading `\` or `$`
    /// stripped, case insensitive.
    pub fn from_raw(raw: impl Into<String>) -> Self {
        let raw = raw.into();
        let bare = raw.strip_prefix(['\\', '$']).unwrap_or(&raw);
        let known = FLAGS
            .iter()
            .find(|flag| flag.1[1..].eq_ignore_ascii_case(bare));
        let iana = known.map(|flag| flag.0);
        Self { raw, iana }
    }

    /// A keyword in its canonical spelling.
    pub fn from_iana(iana: PimFlagIana) -> Self {
        Self::from_raw(FLAGS[iana as usize].1)
    }
}

impl PimFlagIana {
    /// The kebab-case name.
    pub fn name(self) -> &'static str {
        FLAGS[self as usize].2
    }
}

/// Flags as the contract keeps them, each once: keywords first in their
/// order, the others by their lowercase spelling.
pub fn pim_flags(flags: impl IntoIterator<Item = PimFlag>) -> Vec<PimFlag> {
    let key = |flag: &PimFlag| match flag.iana {
        Some(iana) => (false, Some(iana), String::new()),
        None => (true, None, flag.raw.to_ascii_lowercase()),
    };
    let mut flags = Vec::from_iter(flags);
    flags.sort_by_key(key);
    flags.dedup_by_key(|flag| key(flag));
    flags
}

/// Header bytes as text, UTF-8 when they are, else Windows-1252, line
/// breaks dropped, encoded words decoded, ends trimmed.
pub fn pim_header_decode(bytes: &[u8]) -> String {
    let text = match str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => transcode("windows-1252", bytes).map_or_else(String::new, |t| t.text.into()),
    };
    decode_text(text.replace(['\r', '\n'], "").as_bytes()).into_owned()
}

/// A `Message-ID:` without its blanks and its one pair of angle
/// brackets, `None` when empty.
pub fn pim_message_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('<')
        .and_then(|id| id.strip_suffix('>'));
    let inner = inner.unwrap_or(trimmed).trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

/// A media type read off the wire, lowercased, `text/plain` when either
/// half is no RFC 2045 token.
pub fn pim_media_type(kind: &[u8], subtype: &[u8]) -> String {
    let token = |value: &[u8]| {
        let special = |byte: &u8| b"()<>@,;:\\\"/[]?=".contains(byte);
        !value.is_empty() && value.iter().all(|b| b.is_ascii_graphic() && !special(b))
    };
    if !token(kind) || !token(subtype) {
        return String::from("text/plain");
    }
    let (kind, subtype) = (str::from_utf8(kind), str::from_utf8(subtype));
    format!(
        "{}/{}",
        kind.unwrap_or_default(),
        subtype.unwrap_or_default()
    )
    .to_ascii_lowercase()
}

/// Whether a leaf part marks its message as holding an attachment: a
/// disposition other than `inline`; without one, a type neither text nor
/// multipart and no `Content-ID`; never a protocol part (RFC 1847).
pub fn pim_part_marks_attachment(
    mime: &str,
    disposition: Option<&[u8]>,
    content_id: bool,
    protocol: bool,
) -> bool {
    match disposition {
        _ if protocol => false,
        Some(kind) if !kind.is_empty() => !kind.eq_ignore_ascii_case(b"inline"),
        _ => !mime.starts_with("text/") && !mime.starts_with("multipart/") && !content_id,
    }
}

/// Whether child `position`, from 1, of a `subtype` multipart is a
/// protocol part: a signature, or any part of an encrypted message.
pub fn pim_part_is_protocol(subtype: &[u8], position: usize) -> bool {
    subtype.eq_ignore_ascii_case(b"encrypted")
        || (subtype.eq_ignore_ascii_case(b"signed") && position > 1)
}

/// A page of envelopes, whether a page follows, how many messages the
/// mailbox holds when the backend counts them, and the error of each
/// message that could not be read, by id when known.
pub struct PimEnvelopes {
    pub envelopes: Vec<PimEnvelope>,
    pub more: bool,
    pub total: Option<u64>,
    pub errors: Vec<(Option<String>, PimError)>,
}

/// The envelopes of a mailbox, most recent first: page `page`, from 1, of
/// `size` envelopes, every one without a size. The mailbox is a name, an
/// id or a role, as the backend reads it. With `attachment`, each tells
/// whether its message holds an attachment; a backend telling it anyway
/// ignores it.
#[allow(async_fn_in_trait)]
pub trait PimEnvelopeList<V> {
    async fn envelope_list(
        &mut self,
        _io: Io<V>,
        _mailbox: &str,
        _page: u32,
        _size: Option<u32>,
        _attachment: bool,
    ) -> Result<PimEnvelopes> {
        Err(PimError::new(PimErrorCode::Unsupported, "envelope list"))
    }
}

/// The submission of a message for delivery, its envelope read off its
/// header as the protocol needs it, its `Bcc:` field kept from the
/// recipients.
#[allow(async_fn_in_trait)]
pub trait PimSubmit<V> {
    async fn submit(&mut self, _io: Io<V>, _message: &[u8]) -> Result<()> {
        Err(PimError::new(PimErrorCode::Unsupported, "submit"))
    }
}

/// The addition of a message to a mailbox (a name, an id or a role, as
/// the backend reads it) with `flags`: the id it got, when the backend
/// names it.
#[allow(async_fn_in_trait)]
pub trait PimMessageAdd<V> {
    async fn message_add(
        &mut self,
        _io: Io<V>,
        _mailbox: &str,
        _message: &[u8],
        _flags: &[PimFlag],
    ) -> Result<Option<String>> {
        Err(PimError::new(PimErrorCode::Unsupported, "message add"))
    }
}

/// What became of a message sent and the copy asked of it.
pub enum PimSent {
    /// Sent, no copy asked.
    Sent,
    /// Sent, its copy filed under the id the backend named, if any.
    Filed(Option<String>),
    /// Sent, but filing its copy failed: never to be sent again.
    Unfiled(PimError),
}

/// Adds the copy of a message once submitted, with `flags`, to the
/// mailbox of `copy`; a failure never fails the send. Apart from the
/// submission, so that one backend may both submit and file.
pub async fn pim_file<V, S: PimMessageAdd<V>>(
    io: Io<V>,
    copy: Option<(&mut S, &str)>,
    message: &[u8],
    flags: &[PimFlag],
) -> PimSent {
    let Some((storage, mailbox)) = copy else {
        return PimSent::Sent;
    };

    match storage.message_add(io, mailbox, message, flags).await {
        Ok(id) => PimSent::Filed(id),
        Err(err) => PimSent::Unfiled(err),
    }
}

/// A SASL mechanism and its credentials, the secret unresolved.
pub enum PimSasl {
    Anonymous(Option<String>),
    Login(PimSaslUser),
    Plain {
        authzid: Option<String>,
        user: PimSaslUser,
    },
    Oauthbearer(PimSaslUser),
    Xoauth2(PimSaslUser),
    ScramSha256(PimSaslUser),
}

/// Who authenticates, and the password or token proving it.
pub struct PimSaslUser {
    pub username: String,
    pub secret: PimSecret,
}

impl PimSasl {
    /// Who authenticates, none for ANONYMOUS.
    pub fn user(&self) -> Option<&PimSaslUser> {
        match self {
            Self::Anonymous(_) => None,
            Self::Login(user)
            | Self::Plain { user, .. }
            | Self::Oauthbearer(user)
            | Self::Xoauth2(user)
            | Self::ScramSha256(user) => Some(user),
        }
    }

    /// The credentials, the secret resolved, `host` and `port` named in
    /// the OAUTHBEARER header; the SCRAM nonce is left for the session to
    /// draw.
    pub async fn creds<V: Yields<ProcessExec>>(
        &self,
        io: Io<V>,
        host: &str,
        port: u16,
    ) -> Result<Sasl> {
        let (username, secret) = match self.user() {
            Some(user) => (user.username.clone(), user.secret.get(io).await?),
            None => (String::new(), SecretString::from("")),
        };

        Ok(match self {
            Self::Anonymous(message) => Sasl::Anonymous(SaslAnonymousCreds {
                message: message.clone(),
            }),
            Self::Login(_) => Sasl::Login(SaslLoginCreds {
                username,
                password: secret,
            }),
            Self::Plain { authzid, .. } => Sasl::Plain(SaslPlainCreds {
                authzid: authzid.clone(),
                authcid: username,
                passwd: secret,
            }),
            Self::Oauthbearer(_) => Sasl::Oauthbearer(SaslOauthbearerCreds {
                username,
                host: host.to_string(),
                port,
                token: secret,
            }),
            Self::Xoauth2(_) => Sasl::Xoauth2(SaslXoauth2Creds {
                username,
                token: secret,
            }),
            Self::ScramSha256(_) => Sasl::ScramSha256(SaslScramCreds {
                username,
                password: secret,
                nonce: Vec::new(),
                channel_binding: Default::default(),
            }),
        })
    }
}

/// A secret: held as is, or the first line a command prints, its value
/// kept in the memo the backends of an account share so that it runs
/// once.
pub enum PimSecret {
    Raw(SecretString),
    Command {
        argv: Vec<String>,
        memo: Arc<PimSecretMemo>,
    },
}

/// The values of the secret commands of an account, by argv.
pub type PimSecretMemo = Mutex<HashMap<Vec<String>, SecretString>>;

impl PimSecret {
    /// The secret, a command's value taken from the memo, else run by the
    /// host and kept.
    pub async fn get<V: Yields<ProcessExec>>(&self, io: Io<V>) -> Result<SecretString> {
        let (argv, memo) = match self {
            Self::Raw(secret) => return Ok(secret.clone()),
            Self::Command { argv, memo } => (argv, memo),
        };

        if let Some(value) = memo.lock().unwrap().get(argv) {
            return Ok(value.clone());
        }

        let command = ProcessCommand {
            argv: argv.clone(),
            stdin: Vec::new(),
        };
        let output = io.exec(command).await;

        if output.status != Some(0) {
            let text = format!("command {argv:?} failed");
            return Err(PimError::new(PimErrorCode::Secret, text));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let value = SecretString::from(stdout.lines().next().unwrap_or_default());
        memo.lock().unwrap().insert(argv.clone(), value.clone());
        Ok(value)
    }

    /// Forgets the value of a command, once a server refused it.
    pub fn forget(&self) {
        if let Self::Command { argv, memo } = self {
            memo.lock().unwrap().remove(argv);
        }
    }
}
