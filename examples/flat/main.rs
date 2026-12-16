//! Himalaya's architecture flat, for three commands: listing the
//! mailboxes and the envelopes of an IMAP, a JMAP or a Maildir account,
//! and sending a message over JMAP or SMTP, its copy filed in the storage.
//! The modules simulate the crates: pim is io-pim, imap is io-imap, jmap
//! is io-jmap, maildir is io-maildir, smtp is io-smtp; this file is the
//! app, printing what `himalaya mailbox list`, `envelope list` and
//! `message send` print on the same configuration.
//!
//! ```sh
//! cargo run --example flat -- -c config.toml -a work mailbox list --counts
//! cargo run --example flat -- -c config.toml envelope list -m Sent -s 10
//! cargo run --example flat -- -c config.toml message send message.eml
//! ```
//!
//! `app!` is the host: one std module per kind of I/O the coroutines ask.
//! It generates `App`, its vocabulary `AppVocab` and its `Run` impl.

mod imap;
mod jmap;
mod maildir;
mod pim;
mod smtp;

use std::{
    collections::HashMap,
    fmt, fs,
    io::{IsTerminal, Read, stdin},
    iter,
    net::Ipv4Addr,
    sync::Arc,
};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, FixedOffset, Local};
use clap::{Parser, Subcommand, value_parser};
use himalaya::{
    account::context::Account,
    config::{
        imap::ImapConfig as ImapToml,
        jmap::{JmapAuthConfig, JmapConfig as JmapToml},
        maildir::MaildirLayoutConfig,
        sasl::SaslConfig,
        smtp::SmtpConfig as SmtpToml,
    },
    crlf,
    error::{self, ErrorCode, ItemError, page_token_invalid, partial_when, write_item_errors},
    imap::{client::parse_imap_server, id::resolve_auto_id_params},
    jmap::client::parse_server_url,
    listing::counts,
    net::{self, NetBackend},
    secret,
    smtp::client::{parse_smtp_server, smtp_profile},
};
use io_free::{app, buffer::ReadBuffers, io::Io, run::Run};
use io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN;
use io_imap::{
    send::IMAP_MAX_MESSAGE_LEN,
    session::{ImapSessionOpenOptions, ImapSessionTransport},
};
use io_maildir::{maildir::resolve::maildir_resolve, options::MaildirOptions, store::MaildirStore};
use io_net::connect::NetProfile;
use io_net_std::view::{NetProfileView, NetView};
use io_smtp::{
    send::SMTP_MAX_REPLY_LEN,
    session::{SmtpSessionOpenOptions, transport::SmtpSessionTransport},
};
use pimalaya_cli::{
    clap::{
        args::{AccountFlag, ConfigFlags, JsonFlag, PageTokenArg},
        parse,
        parsers::path_parser,
    },
    error::{ErrorReport, with_code},
    listing::{Listing, ListingPage},
    printer::{Printer, StdoutPrinter},
    sanitize,
};
use pimalaya_config::{
    secret::{Secret, SecretResolver},
    toml::TomlConfig,
};
use serde::Serialize;

use crate::{
    imap::{ImapBackend, ImapConfig},
    jmap::{JmapAuth, JmapBackend, JmapConfig},
    maildir::MaildirBackend,
    pim::{
        PimAddress, PimEnvelope, PimEnvelopeList, PimEnvelopes, PimError, PimErrorCode, PimFlag,
        PimFlagIana, PimMailbox, PimMailboxList, PimMailboxRole, PimMailboxes, PimMessageAdd,
        PimSasl, PimSaslUser, PimSecret, PimSecretMemo, PimSent, PimSubmit, pim_file,
    },
    smtp::SmtpBackend,
};

app! {
    net: io_net_std;
    env: io_env_std;
    fs: io_fs_std;
    process: io_process_std;
    random: io_random_std;
}

/// What the net module is built from.
struct Host(Arc<NetView>);

impl AsRef<Arc<NetView>> for Host {
    fn as_ref(&self) -> &Arc<NetView> {
        &self.0
    }
}

/// The command line, Himalaya's flags it needs.
#[derive(Parser)]
struct Cli {
    #[command(flatten)]
    config: ConfigFlags,
    #[command(flatten)]
    account: AccountFlag,
    #[command(flatten)]
    json: JsonFlag,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(subcommand)]
    Mailbox(MailboxCommand),
    #[command(subcommand)]
    Envelope(EnvelopeCommand),
    #[command(subcommand)]
    Message(MessageCommand),
}

#[derive(Subcommand)]
enum MailboxCommand {
    List {
        #[arg(long)]
        counts: bool,
    },
}

#[derive(Subcommand)]
enum EnvelopeCommand {
    List(EnvelopeList),
}

/// The `envelope list` flags.
#[derive(Parser)]
struct EnvelopeList {
    #[arg(short = 'm', long = "mailbox", value_name = "NAME")]
    mailbox: Option<String>,
    #[arg(long, short = 'p')]
    #[arg(value_name = "N", default_value = "1", conflicts_with = "page_token")]
    #[arg(value_parser = value_parser!(u32).range(1..))]
    page: u32,
    #[arg(long = "page-size", short = 's', value_name = "N")]
    page_size: Option<u32>,
    #[command(flatten)]
    page_token: PageTokenArg,
    #[arg(long, short)]
    recipient: bool,
    #[arg(long = "has-attachment")]
    has_attachment: bool,
}

#[derive(Subcommand)]
enum MessageCommand {
    Send(MessageSend),
}

/// The `message send` flags.
#[derive(Parser)]
struct MessageSend {
    #[arg(long, value_name = "MAILBOX")]
    save: Option<String>,
    #[arg(long, conflicts_with = "save")]
    no_save: bool,
    #[arg(name = "message-raw", value_name = "MESSAGE")]
    raw: Vec<String>,
}

/// The storage of the account.
enum Storage {
    Imap(ImapBackend),
    Jmap(Box<JmapBackend>),
    Maildir(MaildirBackend),
}

impl Storage {
    /// Opens the IMAP session or reads the JMAP one before the command, as
    /// Himalaya does: an unreachable server fails it before anything else
    /// runs.
    async fn open(&mut self, io: Io<AppVocab>) -> pim::Result<()> {
        match self {
            Self::Imap(imap) => drop(imap.session(io).await?),
            Self::Jmap(jmap) => drop(jmap.session(io).await?),
            Self::Maildir(_) => {}
        }
        Ok(())
    }
}

/// The dispatch: each capability of the storage handed to its backend,
/// named by its trait, its method, its arguments past `io` and its
/// output.
macro_rules! dispatch {
    ($($trait:ident::$method:ident($($arg:ident: $ty:ty),*) -> $output:ty;)*) => {$(
        impl $trait<AppVocab> for Storage {
            async fn $method(&mut self, io: Io<AppVocab>, $($arg: $ty),*) -> pim::Result<$output> {
                match self {
                    Self::Imap(imap) => imap.$method(io, $($arg),*).await,
                    Self::Jmap(jmap) => jmap.$method(io, $($arg),*).await,
                    Self::Maildir(maildir) => maildir.$method(io, $($arg),*).await,
                }
            }
        }
    )*};
}

dispatch! {
    PimMailboxList::mailbox_list(counts: bool) -> PimMailboxes;
    PimEnvelopeList::envelope_list(
        mailbox: &str, page: u32, size: Option<u32>, attachment: bool
    ) -> PimEnvelopes;
    PimMessageAdd::message_add(mailbox: &str, message: &[u8], flags: &[PimFlag]) -> Option<String>;
}

/// The `mailbox list` output, as Himalaya prints it.
#[derive(Serialize)]
struct MailboxListOutput {
    #[serde(skip)]
    account: String,
    #[serde(skip)]
    backend: &'static str,
    #[serde(skip)]
    counts: bool,
    mailboxes: Vec<Mailbox>,
    errors: Vec<ItemError>,
}

/// A mailbox, as Himalaya prints it.
#[derive(Serialize)]
struct Mailbox {
    id: String,
    name: String,
    role: Option<&'static str>,
    total: Option<u64>,
    unread: Option<u64>,
}

impl MailboxListOutput {
    /// The output of `listing`, each item error under Himalaya's code.
    fn new(account: String, backend: &'static str, counts: bool, listing: PimMailboxes) -> Self {
        let mailboxes = listing.mailboxes.into_iter().map(|m| Mailbox {
            id: m.id,
            name: m.name,
            role: m.role.map(PimMailboxRole::name),
            total: m.total,
            unread: m.unread,
        });
        Self {
            account,
            backend,
            counts,
            mailboxes: mailboxes.collect(),
            errors: item_errors(listing.errors),
        }
    }
}

impl fmt::Display for MailboxListOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, Some(self.backend));

        for mailbox in &self.mailboxes {
            let id = sanitize::text(&mailbox.id).into_owned();
            let mut row = vec![id, mailbox.role.unwrap_or_default().to_string()];
            if self.counts {
                row.push(counts(mailbox.unread, mailbox.total));
            }
            row.push(sanitize::text(&mailbox.name).into_owned());
            listing.items.push(row);
        }

        for error in &self.errors {
            listing.errors.push(error);
        }

        write!(f, "{listing}")
    }
}

/// The `envelope list` output, as Himalaya prints it: the rows of the
/// plain listing computed up front.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EnvelopeListOutput {
    #[serde(skip)]
    account: String,
    #[serde(skip)]
    backend: &'static str,
    #[serde(skip)]
    mailbox: String,
    #[serde(skip)]
    page: ListingPage,
    #[serde(skip)]
    rows: Vec<[String; 5]>,
    envelopes: Vec<Envelope>,
    next_page: Option<String>,
    total: Option<u64>,
    errors: Vec<ItemError>,
}

/// An envelope, as Himalaya prints it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    id: String,
    message_id: Option<String>,
    in_reply_to: Vec<String>,
    flags: Vec<Flag>,
    subject: Option<String>,
    from: Vec<Address>,
    to: Vec<Address>,
    date: Option<DateTime<FixedOffset>>,
    size: Option<u64>,
    has_attachment: Option<bool>,
}

/// A flag, as Himalaya prints it.
#[derive(Serialize)]
struct Flag {
    raw: String,
    iana: Option<&'static str>,
}

/// An address, as Himalaya prints it.
#[derive(Serialize)]
struct Address {
    name: Option<String>,
    email: String,
}

/// How the plain listing prints an envelope: its date format, whether in
/// the local zone, and whether the recipients stand for the senders.
struct Rows<'a> {
    datetime_fmt: &'a str,
    local_tz: bool,
    recipient: bool,
}

impl Rows<'_> {
    /// The cells of an envelope, sanitized: its id, its flags (`*` unread,
    /// `R` answered, `!` flagged, `@` attachment), its date, its senders
    /// or `to` its recipients, its subject.
    fn row(&self, envelope: &PimEnvelope) -> [String; 5] {
        let has = |iana| envelope.flags.iter().any(|flag| flag.iana == Some(iana));
        let marks = [
            (!has(PimFlagIana::Seen), '*'),
            (has(PimFlagIana::Answered), 'R'),
            (has(PimFlagIana::Flagged), '!'),
            (envelope.has_attachment == Some(true), '@'),
        ];
        let flags = marks.map(|(on, mark)| if on { mark } else { ' ' });

        let date = match envelope.date {
            None => String::new(),
            Some(date) if self.local_tz => {
                let date = date.with_timezone(&Local);
                date.format(self.datetime_fmt).to_string()
            }
            Some(date) => date.format(self.datetime_fmt).to_string(),
        };

        let names = |addresses: &[PimAddress]| {
            let names = addresses.iter().map(|address| match &address.name {
                Some(name) if !name.is_empty() => name.as_str(),
                _ => address.email.as_str(),
            });
            names.collect::<Vec<_>>().join(", ")
        };
        let names = match (self.recipient, envelope.to.is_empty()) {
            (false, _) => names(&envelope.from),
            (true, true) => String::new(),
            (true, false) => format!("to {}", names(&envelope.to)),
        };

        let subject = envelope.subject.as_deref().unwrap_or_default();
        let cells = [&envelope.id, &names, subject].map(|text| sanitize::text(text).into_owned());
        let [id, names, subject] = cells;
        [id, String::from_iter(flags), date, names, subject]
    }
}

impl EnvelopeListOutput {
    /// The output of `listing`, page `page` of `size` of `mailbox`, each
    /// item error under Himalaya's code.
    fn new(
        account: String,
        backend: &'static str,
        mailbox: String,
        (page, size): (u32, Option<u32>),
        rows: Rows,
        listing: PimEnvelopes,
    ) -> Self {
        let rows = Vec::from_iter(listing.envelopes.iter().map(|envelope| rows.row(envelope)));
        let address = |a: PimAddress| Address {
            name: a.name,
            email: a.email,
        };
        let envelopes = listing.envelopes.into_iter().map(|e| Envelope {
            id: e.id,
            message_id: e.message_id,
            in_reply_to: e.in_reply_to,
            flags: Vec::from_iter(e.flags.into_iter().map(|flag| Flag {
                raw: flag.raw,
                iana: flag.iana.map(PimFlagIana::name),
            })),
            subject: e.subject,
            from: e.from.into_iter().map(address).collect(),
            to: e.to.into_iter().map(address).collect(),
            date: e.date,
            size: e.size,
            has_attachment: e.has_attachment,
        });

        let next_page = listing.more.then(|| (page + 1).to_string());
        let page = match size {
            Some(size) => ListingPage::Numbered {
                page: page.into(),
                size: size.into(),
            },
            None => ListingPage::All,
        };

        Self {
            account,
            backend,
            mailbox,
            page,
            rows,
            envelopes: envelopes.collect(),
            next_page,
            total: listing.total,
            errors: item_errors(listing.errors),
        }
    }
}

impl fmt::Display for EnvelopeListOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, Some(self.backend));
        listing.head("Mailbox", &self.mailbox);

        for row in &self.rows {
            listing.items.push(row);
        }

        let (count, next) = (self.rows.len(), self.next_page.as_deref());
        listing.page(self.page, count, ["envelope", "envelopes"], next);

        for error in &self.errors {
            listing.errors.push(error);
        }

        write!(f, "{listing}")
    }
}

/// The `message send` receipt, as Himalaya prints it: the copy's id and
/// whether one was saved, the message sent and never queued, and the
/// failure of a copy saved after the send.
#[derive(Serialize)]
struct SendOutput {
    id: Option<String>,
    saved: bool,
    sent: bool,
    queued: bool,
    errors: Vec<ItemError>,
}

impl SendOutput {
    /// The receipt of `sent`, its copy asked in `mailbox`.
    fn new(sent: PimSent, mailbox: Option<&str>) -> Self {
        let (id, saved, errors) = match sent {
            PimSent::Sent => (None, false, Vec::new()),
            PimSent::Filed(id) => (id, true, Vec::new()),
            PimSent::Unfiled(err) => {
                let mailbox = mailbox.unwrap_or_default();
                let error = ItemError {
                    id: None,
                    code: code(err.code),
                    error: format!("Message sent, but saving a copy to {mailbox} failed"),
                    sources: iter::once(err.text).chain(err.sources).collect(),
                };
                (None, false, vec![error])
            }
        };

        Self {
            id,
            saved,
            sent: true,
            queued: false,
            errors,
        }
    }
}

impl fmt::Display for SendOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let done = if self.saved { "saved and sent" } else { "sent" };
        match &self.id {
            Some(id) => writeln!(f, "Message {id} successfully {done}")?,
            None => writeln!(f, "Message successfully {done}")?,
        }
        write_item_errors(f, &self.errors)
    }
}

/// The message `raw` names: a file at its words joined, else the words
/// themselves opening on a header field (`\n` read as a line break), else
/// piped stdin; line endings made CRLF, an empty one refused.
fn message(raw: &[String]) -> Result<Vec<u8>> {
    let joined = raw.join(" ");
    let path = path_parser(&joined).ok().filter(|path| path.is_file());
    let mime = joined.replace("\\r", "").replace("\\n", "\r\n");

    let message = match path {
        _ if raw.is_empty() && stdin().is_terminal() => {
            bail!("No message provided: pass it as an argument, a file path, or via stdin")
        }
        _ if raw.is_empty() => {
            let mut contents = Vec::new();
            let read = stdin().read_to_end(&mut contents);
            read.context("Failed to read message from stdin")?;
            contents
        }
        Some(path) => fs::read(&path)
            .with_context(|| format!("Failed to read message file `{}`", path.display()))?,
        None if opens_on_a_field(&mime) => mime.into_bytes(),
        None => bail!("No file at `{joined}`, nor a header field opening a message"),
    };

    let message = crlf::normalize(&message);
    if message.trim_ascii().is_empty() {
        bail!("Message is empty");
    }
    Ok(message)
}

/// Whether an inline message opens on a header field (RFC 5322 section
/// 2.2): a name of letters, digits, `-`, `_` and `.` before a colon, not
/// a one-letter drive before a path separator.
fn opens_on_a_field(message: &str) -> bool {
    let Some((name, value)) = message.split_once(':') else {
        return false;
    };

    let named = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    let drive = name.len() == 1 && value.starts_with(['/', '\\']);
    !name.is_empty() && named && !drive
}

/// A refusal under `capability-missing`.
fn missing(text: String) -> anyhow::Error {
    with_code(anyhow!(text), |_| Some(ErrorCode::CapabilityMissing))
}

/// Himalaya's item errors of the contract's, under its codes.
fn item_errors(errors: Vec<(Option<String>, PimError)>) -> Vec<ItemError> {
    let errors = errors.into_iter().map(|(id, err)| ItemError {
        id,
        code: code(err.code),
        error: err.text,
        sources: err.sources,
    });
    errors.collect()
}

/// Himalaya's code of a contract code, `None` for those it prints as
/// `null`.
fn code(code: PimErrorCode) -> Option<ErrorCode> {
    match code {
        PimErrorCode::MailboxUnreadable => Some(ErrorCode::MailboxUnreadable),
        PimErrorCode::MailboxNotFound => Some(ErrorCode::MailboxNotFound),
        PimErrorCode::MessageUnreadable => Some(ErrorCode::MessageUnreadable),
        PimErrorCode::RecipientRefused => Some(ErrorCode::RecipientRefused),
        PimErrorCode::PermissionDenied => Some(ErrorCode::PermissionDenied),
        PimErrorCode::QuotaExceeded => Some(ErrorCode::QuotaExceeded),
        PimErrorCode::RateLimited => Some(ErrorCode::RateLimited),
        PimErrorCode::Unsupported => Some(ErrorCode::CapabilityMissing),
        PimErrorCode::Secret
        | PimErrorCode::Session
        | PimErrorCode::Backend
        | PimErrorCode::MessageInvalid => None,
    }
}

/// A failure as Himalaya reports it: the text, then each source, under
/// its code.
fn report(err: PimError) -> anyhow::Error {
    let code = code(err.code);
    let mut chain = iter::once(err.text).chain(err.sources).rev();
    let innermost = anyhow!(chain.next().unwrap_or_default());
    let err = chain.fold(innermost, |err, text| err.context(text));
    with_code(err, move |_| code)
}

/// The library configuration of an `imap` block, the SASL secret and the
/// proxy password resolved up front in the account's `resolver` as
/// Himalaya does, none over a unix socket; with the network settings and
/// the read buffer bound.
fn imap_backend(
    config: ImapToml,
    resolver: &mut SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<(ImapBackend, NetView, usize)> {
    let server = parse_imap_server(&config.server)?;
    let sasl = config.sasl.filter(|_| server.scheme() != "unix");
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    let secrets = sasl.as_ref().and_then(SaslConfig::secret);
    secret::resolve(resolver, secrets.into_iter().chain(password))?;

    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], resolver)?;

    let config = ImapConfig {
        transport: ImapSessionTransport::from_url(&server)?,
        session: ImapSessionOpenOptions {
            starttls: config.starttls,
            auto_id: resolve_auto_id_params(&config.id)?,
            sasl_ir: config.sasl_ir,
            alpn: config.alpn,
            ..Default::default()
        },
        sasl: sasl
            .map(|sasl| pim_sasl(sasl, resolver, memo))
            .transpose()?,
    };

    let backend = ImapBackend {
        config,
        session: None,
    };
    Ok((backend, view, 2 * IMAP_MAX_MESSAGE_LEN))
}

/// The library configuration of an `smtp` block, greeting as 127.0.0.1,
/// its secrets resolved in the account's `resolver`, a command the
/// storage ran not run again; with the settings of its network profile.
fn smtp_backend(
    config: SmtpToml,
    resolver: &mut SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<(SmtpBackend, NetProfileView)> {
    let profile = smtp_profile(&config, resolver)?;
    let server = parse_smtp_server(&config.server)?;
    let sasl = config.sasl.filter(|_| server.scheme() != "unix");
    let backend = SmtpBackend {
        transport: SmtpSessionTransport::from_url(&server)?,
        domain: Ipv4Addr::new(127, 0, 0, 1).into(),
        session: SmtpSessionOpenOptions {
            starttls: config.starttls,
            alpn: config.alpn,
            profile: net::SMTP,
            ..Default::default()
        },
        sasl: sasl
            .map(|sasl| pim_sasl(sasl, resolver, memo))
            .transpose()?,
    };
    Ok((backend, profile))
}

/// The library configuration of a `jmap` block, its secret and the proxy
/// password resolved up front in the account's `resolver` as Himalaya
/// does; with the network settings.
fn jmap_backend(
    config: JmapToml,
    resolver: &mut SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<(JmapBackend, NetView)> {
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    secret::resolve(resolver, config.auth.secrets().chain(password))?;

    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], resolver)?;

    let auth = match config.auth {
        JmapAuthConfig::Header(token) => JmapAuth::Header(pim_secret(token, resolver, memo)?),
        JmapAuthConfig::Bearer { token } => JmapAuth::Bearer(pim_secret(token, resolver, memo)?),
        JmapAuthConfig::Basic { username, password } => JmapAuth::Basic {
            username,
            password: pim_secret(password, resolver, memo)?,
        },
    };

    let config = JmapConfig {
        server: parse_server_url(&config.server)?,
        alpn: config.alpn,
        auth,
        identity_id: config.identity_id,
        drafts_mailbox_id: config.drafts_mailbox_id,
        sent_mailbox_id: config.sent_mailbox_id,
    };
    let session = None;
    Ok((JmapBackend { config, session }, view))
}

/// The contract's view of a secret, the value of a command, resolved,
/// kept in the account's memo.
fn pim_secret(
    secret: Secret,
    resolver: &SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<PimSecret> {
    Ok(match &secret {
        Secret::Raw(raw) => PimSecret::Raw(raw.clone()),
        Secret::Command(command) => {
            let value = secret::get(resolver, &secret)?;
            memo.lock().unwrap().insert(command.argv(), value);
            let (argv, memo) = (command.argv(), memo.clone());
            PimSecret::Command { argv, memo }
        }
    })
}

/// The contract's view of a `sasl` block, its secret as [`pim_secret`]
/// gives it.
fn pim_sasl(
    sasl: SaslConfig,
    resolver: &SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<PimSasl> {
    let user = |username, secret| -> Result<PimSaslUser> {
        let secret = pim_secret(secret, resolver, memo)?;
        Ok(PimSaslUser { username, secret })
    };

    Ok(match sasl {
        SaslConfig::Anonymous(c) => PimSasl::Anonymous(c.message),
        SaslConfig::Login(c) => PimSasl::Login(user(c.username, c.password)?),
        SaslConfig::Plain(c) => PimSasl::Plain {
            authzid: c.authzid,
            user: user(c.authcid, c.passwd)?,
        },
        SaslConfig::Oauthbearer(c) => PimSasl::Oauthbearer(user(c.username, c.token)?),
        SaslConfig::Xoauth2(c) => PimSasl::Xoauth2(user(c.username, c.token)?),
        SaslConfig::ScramSha256(c) => PimSasl::ScramSha256(user(c.username, c.password)?),
    })
}

/// Overlays the `mailbox.alias.<role>` entries onto the roles listed: the
/// aliased mailbox, by id, by the id `resolve` gives, else by a unique
/// name, takes the role from any other.
fn alias_roles(
    aliases: &HashMap<String, String>,
    mailboxes: &mut [PimMailbox],
    mut resolve: impl FnMut(&str) -> Option<String>,
) {
    for (key, alias) in aliases {
        let Some(role) = PimMailboxRole::known(key) else {
            continue;
        };

        let resolved = resolve(alias);
        let by_id = |m: &&PimMailbox| m.id == *alias || resolved.as_ref() == Some(&m.id);
        let id = match mailboxes.iter().find(by_id) {
            Some(mailbox) => mailbox.id.clone(),
            None => {
                let mut named = mailboxes.iter().filter(|m| m.name == *alias);
                match (named.next(), named.next()) {
                    (Some(mailbox), None) => mailbox.id.clone(),
                    _ => continue,
                }
            }
        };

        for mailbox in mailboxes.iter_mut() {
            if mailbox.id == id {
                mailbox.role = Some(role);
            } else if mailbox.role == Some(role) {
                mailbox.role = None;
            }
        }
    }
}

/// The storage of the account `name`, refusing `capability` without one.
fn stored<'a>(
    storage: &'a mut Option<Storage>,
    name: &str,
    capability: &str,
) -> Result<&'a mut Storage> {
    storage.as_mut().ok_or_else(|| {
        missing(format!(
            "Account `{name}` cannot `{capability}`: it configures no storage backend"
        ))
    })
}

/// Submits `message` through the storage when it submits (JMAP), else
/// through `smtp`, then files its copy in `mailbox` with `flags`.
async fn send_message(
    io: Io<AppVocab>,
    smtp: Option<&mut SmtpBackend>,
    mut storage: Option<&mut Storage>,
    mailbox: Option<&str>,
    message: &[u8],
    flags: &[PimFlag],
) -> pim::Result<PimSent> {
    match (smtp, &mut storage) {
        (Some(smtp), _) => smtp.submit(io, message).await?,
        (None, Some(Storage::Jmap(jmap))) => jmap.submit(io, message).await?,
        (None, _) => return Err(PimError::new(PimErrorCode::Unsupported, "submit")),
    }

    Ok(pim_file(io, storage.zip(mailbox), message, flags).await)
}

/// Runs the command on the account `-a` names, the storage its first
/// configured of Maildir, JMAP then IMAP, and prints its output.
fn run(cli: &Cli, printer: &mut impl Printer) -> Result<()> {
    let mut config = himalaya::config::Config::load(&cli.config.paths)?;
    let (name, mut account) = config.take_account(cli.account.name.as_deref())?;
    let (mut resolver, memo) = (SecretResolver::new(), Arc::default());
    let smtp = account.smtp.take();
    let blocks = (
        account.maildir.take(),
        account.jmap.take(),
        account.imap.take(),
    );

    let (mut storage, view, limit) = match blocks {
        (Some(config), _, _) => {
            let store = MaildirStore {
                root: config.root.as_path().into(),
                maildirpp: config.layout == MaildirLayoutConfig::MaildirPlusPlus,
                separator: ':',
            };
            let options = MaildirOptions {
                dovecot_keywords: config.keywords.dovecot,
                keywords_header: config.keywords.header.map(Into::into),
                ..Default::default()
            };
            let maildir = Storage::Maildir(MaildirBackend { store, options });
            (Some(maildir), NetView::default(), 16 * 1024)
        }
        (None, Some(config), _) => {
            let (jmap, view) = jmap_backend(config, &mut resolver, &memo)?;
            let limit = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;
            (Some(Storage::Jmap(Box::new(jmap))), view, limit)
        }
        (None, None, Some(config)) => {
            let (imap, view, limit) = imap_backend(config, &mut resolver, &memo)?;
            (Some(Storage::Imap(imap)), view, limit)
        }
        (None, None, None) if smtp.is_some() => (None, NetView::default(), 16 * 1024),
        (None, None, None) => {
            bail!("Account `{name}` configures no supported backend (`imap`, `maildir`)")
        }
    };

    let account = Account::from(config).merge(Account::from(account));
    let mut app = App::new(&Host(Arc::new(view)));
    app.buffers = ReadBuffers::new(16 * 1024, limit);
    let backend = match storage {
        Some(Storage::Imap(_)) => "imap",
        Some(Storage::Jmap(_)) => "jmap",
        _ => "maildir",
    };

    let errors = match &cli.command {
        Command::Mailbox(MailboxCommand::List { counts }) => {
            let storage = stored(&mut storage, &name, "mailbox.list")?;
            let listing = app.run(|io| storage.mailbox_list(io, *counts));
            let mut listing = listing.map_err(report)?;
            alias_roles(&account.mailbox_alias, &mut listing.mailboxes, |alias| {
                let Storage::Maildir(maildir) = &storage else {
                    return None;
                };
                let found = app.run(|io| maildir_resolve(io, &maildir.store, alias));
                found.ok().map(|maildir| maildir.path().to_string())
            });

            let output = MailboxListOutput::new(name, backend, *counts, listing);
            printer.out(&output)?;
            output.errors
        }
        Command::Envelope(EnvelopeCommand::List(args)) => {
            let storage = stored(&mut storage, &name, "envelope.list")?;
            app.run(|io| storage.open(io)).map_err(report)?;
            let page = match &args.page_token.token {
                None => args.page,
                Some(token) => {
                    let page = token.parse().ok().filter(|page: &u32| *page > 0);
                    page.ok_or_else(|| page_token_invalid(token))?
                }
            };
            let size = args.page_size.unwrap_or(account.envelopes_list_page_size());
            let size = Some(size).filter(|size| *size > 0);
            let mailbox = args.mailbox.as_deref().unwrap_or("inbox");
            let mailbox = account.resolve_mailbox(mailbox).to_string();
            let attachment = args.has_attachment;
            let listing = app.run(|io| storage.envelope_list(io, &mailbox, page, size, attachment));
            let listing = listing.map_err(report)?;
            let rows = Rows {
                datetime_fmt: account.datetime_fmt(),
                local_tz: account.datetime_local_tz(),
                recipient: args.recipient,
            };
            let page = (page, size);
            let output = EnvelopeListOutput::new(name, backend, mailbox, page, rows, listing);
            printer.out(&output)?;
            output.errors
        }
        Command::Message(MessageCommand::Send(args)) => {
            let jmap = matches!(storage, Some(Storage::Jmap(_)));
            let smtp = smtp.filter(|_| !jmap);
            if smtp.is_none() && !jmap {
                let kind = "sending backend (JMAP, Gmail, Graph, pimdir or SMTP)";
                let text = format!("Account `{name}` cannot `submit`: it configures no {kind}");
                return Err(missing(text));
            }
            if let Some(storage) = &mut storage {
                app.run(|io| storage.open(io)).map_err(report)?;
            }

            let message = message(&args.raw)?;
            let save = account.resolve_save(args.save.as_deref(), args.no_save, true);
            let mailbox = save.map(|mailbox| account.resolve_mailbox(mailbox).to_string());
            if mailbox.is_some() {
                stored(&mut storage, &name, "message.add")?;
            }

            let mut smtp = match smtp {
                Some(config) => {
                    let (smtp, profile) = smtp_backend(config, &mut resolver, &memo)?;
                    app.modules.net.profile_add(net::SMTP, profile)?;
                    app.buffers = ReadBuffers::new(16 * 1024, limit.max(2 * SMTP_MAX_REPLY_LEN));
                    Some(smtp)
                }
                None => None,
            };
            let flags = [PimFlag::from_iana(PimFlagIana::Seen)];
            let (smtp, storage) = (smtp.as_mut(), storage.as_mut());
            let mailbox = mailbox.as_deref();
            let sent = app.run(|io| send_message(io, smtp, storage, mailbox, &message, &flags));
            let output = SendOutput::new(sent.map_err(report)?, mailbox);
            printer.out(&output)?;
            output.errors
        }
    };

    partial_when(&errors)
}

fn main() {
    let cli = parse::<Cli>();
    let mut printer = StdoutPrinter::new(&cli.json);
    let result = run(&cli, &mut printer).map_err(error::coded);
    ErrorReport::<ErrorCode>::eval_coded(&mut printer, result);
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque, fmt, fs, net::Ipv4Addr, os::unix::fs::PermissionsExt, path::Path,
        pin::pin, sync::Arc,
    };

    use anyhow::Result;
    use clap::Parser;
    use himalaya::error::{self, ErrorCode, ItemError, partial_when};
    use io_free::{
        app::Serve,
        buffer::{Handle, ReadBuffer},
        io::Io,
        pump::{Pump, PumpState},
    };
    use io_fs_std::FsHostStd;
    use io_maildir::store::MaildirStore;
    use io_net::{NetAnswer, NetOutput, NetYield};
    use io_smtp::session::transport::SmtpSessionTransport;
    use pimalaya_cli::{
        error::{ErrorReport, failure_status, partial_outcome_of},
        output::Bytes,
        printer::Printer,
    };
    use pimalaya_config::{secret::SecretResolver, toml::TomlConfig};
    use secrecy::ExposeSecret;
    use serde::Serialize;

    use crate::{
        AppOutput, AppVocab, AppYield, Cli, MailboxListOutput, SendOutput, Storage, imap_backend,
        maildir::MaildirBackend,
        message,
        pim::{
            self, PimError, PimErrorCode, PimFlag, PimFlagIana, PimMailbox, PimMailboxRole,
            PimMailboxes, PimSasl, PimSent,
        },
        report, run, send_message,
        smtp::SmtpBackend,
        smtp_backend,
    };

    /// What `StdoutPrinter` writes to a pipe, kept.
    struct Kept {
        json: bool,
        out: String,
    }

    impl Printer for Kept {
        fn out<T: fmt::Display + Serialize>(&mut self, data: T) -> Result<()> {
            match self.json {
                true => self.out += &(serde_json::to_string(&data)? + "\n"),
                false => self.out += &data.to_string(),
            }
            Ok(())
        }

        fn event<T: fmt::Display + Serialize>(&mut self, _: T) -> Result<()> {
            unreachable!()
        }

        fn out_bytes(&mut self, _: Bytes) -> Result<()> {
            unreachable!()
        }
    }

    /// What the example prints for `args` on the configuration `toml`, and
    /// its exit status, as `main` gives them.
    fn flat(toml: &str, args: &[&str]) -> (String, i32) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, toml).unwrap();
        let config = ["flat", "-c", path.to_str().unwrap()];
        let cli = Cli::try_parse_from(config.iter().chain(args)).unwrap();
        let mut printer = Kept {
            json: cli.json.enabled,
            out: String::new(),
        };

        let status = match run(&cli, &mut printer).map_err(error::coded) {
            Ok(()) => 0,
            Err(err) => match partial_outcome_of(&err) {
                Some(partial) => partial.status(),
                None => {
                    let status = failure_status(&err);
                    printer.out(ErrorReport::<ErrorCode>::from(err)).unwrap();
                    status
                }
            },
        };

        (printer.out, status)
    }

    /// The Maildirs `names` under `root`, `""` for the root itself.
    fn maildirs(root: &Path, names: &[&str]) {
        for name in names {
            for dir in ["cur", "new", "tmp"] {
                fs::create_dir_all(root.join(name).join(dir)).unwrap();
            }
        }
    }

    /// The default account on the Maildir `root`, with `more` lines.
    fn account(root: &Path, more: &str) -> String {
        let root = root.display();
        format!("[accounts.work]\ndefault = true\nmaildir.root = \"{root}\"\n{more}")
    }

    /// A Maildir account prints Himalaya's listing: rows sorted by name,
    /// the counts a `-` cell, the role aliases overriding, a Maildir
    /// spelling of the alias included.
    #[test]
    fn a_maildir_account_prints_as_himalaya() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display();
        maildirs(dir.path(), &["", "Sent", "Sent Items", "Trash"]);
        let aliases = "mailbox.alias.sent = \"Sent Items\"\n\
            mailbox.alias.Trash = \"./Trash/\"\n";

        let toml = account(dir.path(), aliases);
        let printed = flat(&toml, &["mailbox", "list", "--counts"]);

        let expected = format!(
            "Account:  work (maildir)\n\
            \n\
            {root}             inbox  -  INBOX\n\
            {root}/Sent        -      -  Sent\n\
            {root}/Sent Items  sent   -  Sent Items\n\
            {root}/Trash       trash  -  Trash\n"
        );
        assert_eq!(printed, (expected, 0));
    }

    /// In JSON, the root lists as `.` beside an `inBox` folder and an
    /// unreadable folder is an item error under `mailbox-unreadable`, its
    /// source kept, the command ending with status 3.
    #[test]
    fn an_unreadable_folder_prints_as_an_item_error_in_json() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display();
        maildirs(dir.path(), &["", "inBox", "Locked"]);
        let locked = dir.path().join("Locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let toml = account(dir.path(), "");
        let printed = flat(&toml, &["mailbox", "list", "--json"]);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        let expected = format!(
            "{{\"mailboxes\":[\
            {{\"id\":\"{root}\",\"name\":\".\",\"role\":null,\
            \"total\":null,\"unread\":null}},\
            {{\"id\":\"{root}/inBox\",\"name\":\"inBox\",\"role\":\"inbox\",\
            \"total\":null,\"unread\":null}}],\
            \"errors\":[{{\"id\":\"{root}/Locked\",\
            \"code\":\"mailbox-unreadable\",\
            \"error\":\"Cannot read the Maildir folder\",\
            \"sources\":[\"Maildir filesystem request on {root}/Locked failed\"]}}]}}\n"
        );
        assert_eq!(printed, (expected, 3));
    }

    /// A missing root fails the command with no code.
    #[test]
    fn a_missing_root_fails_without_code() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let toml = account(&missing, "");
        let printed = flat(&toml, &["mailbox", "list", "--json"]);

        let missing = missing.display();
        let expected = format!(
            "{{\"code\":null,\"error\":\"Maildir root `{missing}` does not \
            exist or is not a directory\",\"sources\":[],\"backtrace\":null}}\n"
        );
        assert_eq!(printed, (expected, 1));
    }

    /// An IMAP session that cannot open fails the command with its causes
    /// below it, opened first: before a page token is read, before a
    /// message is sent. Over a unix socket, the secret command never runs.
    #[test]
    fn a_failed_imap_session_prints_its_causes() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("none.sock");
        let toml = format!(
            "[accounts.work]\ndefault = true\n\
            imap.server = \"unix://{0}\"\n\
            imap.sasl.plain.username = \"alice\"\n\
            imap.sasl.plain.password.command = [\"false\"]\n\
            smtp.server = \"unix://{0}\"\n",
            socket.display()
        );
        let message = "From: a@x.org\\nTo: b@x.org\\n\\nhi";
        let printed = [
            flat(&toml, &["mailbox", "list"]),
            flat(&toml, &["envelope", "list", "--page-token", "x"]),
            flat(&toml, &["message", "send", "--no-save", message]),
        ];

        let expected = "Error: IMAP session failed\n\
            \n\
            Caused by:\n \
            - Network request failed\n \
            - No such file or directory (os error 2)\n\
            \n\
            Suggestions:\n \
            - Run with --log-level to enable more verbose logs\n";
        for printed in printed {
            assert_eq!(printed, (String::from(expected), 1));
        }
    }

    /// A capability the account lacks is refused before the storage opens
    /// and before the command reads its arguments.
    #[test]
    fn a_missing_capability_is_refused_before_the_storage_opens() {
        let toml = "[accounts.work]\ndefault = true\nimap.server = \"unix:///none.sock\"\n";
        let message = "From: a@x.org\\nTo: b@x.org\\n\\nhi";
        let printed = flat(toml, &["message", "send", "--json", message]);
        let expected = "{\"code\":\"capability-missing\",\"error\":\"Account `work` cannot \
            `submit`: it configures no sending backend (JMAP, Gmail, Graph, pimdir or SMTP)\",\
            \"sources\":[],\"backtrace\":null}\n";
        assert_eq!(printed, (String::from(expected), 1));

        let toml = "[accounts.work]\ndefault = true\nsmtp.server = \"smtp://127.0.0.1:1\"\n";
        let printed = flat(toml, &["envelope", "list", "--page-token", "x", "--json"]);
        let expected = "{\"code\":\"capability-missing\",\"error\":\"Account `work` cannot \
            `envelope.list`: it configures no storage backend\",\"sources\":[],\
            \"backtrace\":null}\n";
        assert_eq!(printed, (String::from(expected), 1));
    }

    /// An IMAP listing prints its counts as `unread/total` and its item
    /// errors after the rows, under Himalaya's codes, `-` for no id.
    #[test]
    fn an_imap_listing_prints_as_himalaya() {
        let mailbox = |id: &str, role, counts: Option<(u64, u64)>| PimMailbox {
            id: id.into(),
            name: id.into(),
            role,
            unread: counts.map(|(unread, _)| unread),
            total: counts.map(|(_, total)| total),
        };
        let gone = PimError {
            code: PimErrorCode::MailboxNotFound,
            text: String::from("Cannot count the messages"),
            sources: vec![String::from("IMAP STATUS failed: NO gone")],
        };
        let line = "Cannot decode a line of the LIST response";
        let undecoded = PimError::new(PimErrorCode::MailboxUnreadable, line);
        let listing = || PimMailboxes {
            mailboxes: vec![
                mailbox("Inbox", Some(PimMailboxRole::Inbox), Some((1, 3))),
                mailbox("Sent Messages", Some(PimMailboxRole::Sent), Some((0, 7))),
                mailbox("Gone", None, None),
            ],
            errors: Vec::new(),
        };
        let mut errored = listing();
        errored.errors = vec![(Some(String::from("Gone")), gone), (None, undecoded)];

        let output = MailboxListOutput::new(String::from("work"), "imap", true, errored);
        let expected = "Account:  work (imap)\n\
            \n\
            Inbox          inbox  1/3  Inbox\n\
            Sent Messages  sent   0/7  Sent Messages\n\
            Gone           -      -    Gone\n\
            \n\
            Error:  Gone  mailbox-not-found   Cannot count the messages\n\
            Error:  -     mailbox-unreadable  Cannot decode a line of the LIST response\n";
        assert_eq!(output.to_string(), expected);

        let expected = "{\"mailboxes\":[\
            {\"id\":\"Inbox\",\"name\":\"Inbox\",\"role\":\"inbox\",\"total\":3,\"unread\":1},\
            {\"id\":\"Sent Messages\",\"name\":\"Sent Messages\",\"role\":\"sent\",\
            \"total\":7,\"unread\":0},\
            {\"id\":\"Gone\",\"name\":\"Gone\",\"role\":null,\"total\":null,\"unread\":null}],\
            \"errors\":[{\"id\":\"Gone\",\"code\":\"mailbox-not-found\",\
            \"error\":\"Cannot count the messages\",\
            \"sources\":[\"IMAP STATUS failed: NO gone\"]},\
            {\"id\":null,\"code\":\"mailbox-unreadable\",\
            \"error\":\"Cannot decode a line of the LIST response\",\"sources\":[]}]}";
        assert_eq!(serde_json::to_string(&output).unwrap(), expected);

        let output = MailboxListOutput::new(String::from("work"), "imap", false, listing());
        let expected = "Account:  work (imap)\n\
            \n\
            Inbox          inbox  Inbox\n\
            Sent Messages  sent   Sent Messages\n\
            Gone           -      Gone\n";
        assert_eq!(output.to_string(), expected);
    }

    /// The default account on a Maildir root holding a message from Alice
    /// (seen, keyword `Work`), one from Bob (answered, flagged, an
    /// attachment, unread), an undated one from Carol and a file with no
    /// header field; dates printed in their own zone, keywords read from
    /// the dovecot-keywords file.
    fn envelopes(root: &Path) -> String {
        maildirs(root, &[""]);
        fs::write(root.join("dovecot-keywords"), "0 Work\n").unwrap();
        let messages = [
            (
                "a:2,Sa",
                "From: Alice <alice@x.org>\r\nTo: Bob <bob@x.org>\r\nSubject: Hello\r\n\
                Date: Tue, 10 Nov 2026 09:00:00 +0100\r\nMessage-ID: <a@x.org>\r\n\r\nhi\r\n",
            ),
            (
                "b:2,RF",
                "From: bob@x.org\r\nSubject: Report\r\nDate: Wed, 11 Nov 2026 10:30:00 +0000\r\n\
                Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\
                Content-Type: application/pdf\r\n\r\nx\r\n--b--\r\n",
            ),
            (
                "c:2,",
                "From: Carol <carol@x.org>\r\nSubject: Undated\r\n\r\nhi\r\n",
            ),
            ("d:2,S", "no header\r\n"),
        ];
        for (name, raw) in messages {
            fs::write(root.join("cur").join(name), raw).unwrap();
        }
        let more = "envelope.list.datetime-local-tz = false\nmaildir.keywords.dovecot = true\n";
        account(root, more)
    }

    /// A page of envelopes prints the header, one aligned row per envelope
    /// (`*` unread, `R` answered, `!` flagged, `@` attachment), the next
    /// page, then the item errors, the command ending with status 3.
    #[test]
    fn a_page_of_envelopes_prints_as_himalaya() {
        let dir = tempfile::tempdir().unwrap();
        let printed = flat(&envelopes(dir.path()), &["envelope", "list", "-s", "2"]);

        let expected = "Account:  work (maildir)\n\
            Mailbox:  inbox\n\
            Page:     1, envelopes 1 to 2\n\
            \n\
            b  *R!@  2026-11-11 10:30  bob@x.org  Report\n\
            a        2026-11-10 09:00  Alice      Hello\n\
            \n\
            Next page: --page 2\n\
            \n\
            Error:  d  message-unreadable  Cannot parse the message: it holds no header field\n";
        assert_eq!(printed, (String::from(expected), 3));
    }

    /// With `--recipient`, the recipients print after `to`, none as `-`.
    #[test]
    fn recipients_print_after_to() {
        let dir = tempfile::tempdir().unwrap();
        let (printed, _) = flat(&envelopes(dir.path()), &["envelope", "list", "-r"]);

        let rows = "b  *R!@  2026-11-11 10:30  -       Report\n\
            a        2026-11-10 09:00  to Bob  Hello\n\
            c  *     -                 -       Undated\n";
        assert!(printed.contains(rows), "{printed}");
    }

    /// In JSON, an envelope prints every field, the flags as their raw
    /// spelling and IANA name (a keyword of the configured file
    /// included), beside the next page and the total; a later page holds
    /// no item error.
    #[test]
    fn a_page_of_envelopes_prints_in_json() {
        let dir = tempfile::tempdir().unwrap();
        let args = ["envelope", "list", "-s", "1", "-p", "2", "--json"];
        let printed = flat(&envelopes(dir.path()), &args);

        let expected = "{\"envelopes\":[{\"id\":\"a\",\"messageId\":\"a@x.org\",\
            \"inReplyTo\":[],\"flags\":[{\"raw\":\"\\\\Seen\",\"iana\":\"seen\"},\
            {\"raw\":\"Work\",\"iana\":null}],\
            \"subject\":\"Hello\",\"from\":[{\"name\":\"Alice\",\"email\":\"alice@x.org\"}],\
            \"to\":[{\"name\":\"Bob\",\"email\":\"bob@x.org\"}],\
            \"date\":\"2026-11-10T09:00:00+01:00\",\"size\":132,\"hasAttachment\":false}],\
            \"nextPage\":\"3\",\"total\":4,\"errors\":[]}\n";
        assert_eq!(printed, (String::from(expected), 0));
    }

    /// A refused page token and a mailbox no Maildir answers to fail the
    /// command under their codes.
    #[test]
    fn a_refused_listing_prints_its_code() {
        let dir = tempfile::tempdir().unwrap();
        let toml = envelopes(dir.path());

        let printed = flat(&toml, &["envelope", "list", "--page-token", "0", "--json"]);
        let expected = "{\"code\":\"page-token-invalid\",\"error\":\"Invalid page token `0`: \
            pass a `nextPage` value as printed\",\"sources\":[],\"backtrace\":null}\n";
        assert_eq!(printed, (String::from(expected), 1));

        let printed = flat(&toml, &["envelope", "list", "-m", "Nope", "--json"]);
        let expected = "{\"code\":\"mailbox-not-found\",\"error\":\"Maildir mailbox `Nope` not \
            found\",\"sources\":[],\"backtrace\":null}\n";
        assert_eq!(printed, (String::from(expected), 1));
    }

    const IO: Io<AppVocab> = Io::new();

    /// The replies of a session opening without SASL, then of a message to
    /// two recipients accepted, then of `QUIT`.
    const ACCEPTED: [&[u8]; 8] = [
        b"220 ready\r\n",
        b"250 localhost\r\n",
        b"250 ok\r\n",
        b"250 ok\r\n",
        b"250 ok\r\n",
        b"354 go\r\n",
        b"250 queued\r\n",
        b"221 bye\r\n",
    ];

    /// The host, by hand: each network read answered with the next of
    /// `reads`, the filesystem by the real one; it keeps what the client
    /// wrote and its asks, `fs` for each filesystem one.
    struct Hand<'a> {
        reads: VecDeque<&'a [u8]>,
        fs: FsHostStd,
        written: String,
        asked: Vec<String>,
    }

    impl<'a> Hand<'a> {
        fn new(reads: &[&'a [u8]]) -> Self {
            Self {
                reads: reads.iter().copied().collect(),
                fs: FsHostStd::new(),
                written: String::new(),
                asked: Vec::new(),
            }
        }

        fn pump<T>(&mut self, coroutine: impl Future<Output = T>) -> T {
            let coroutine = pin!(coroutine);
            let mut buffer = ReadBuffer::new(1024, 64 * 1024);
            let mut pump = Pump::<AppVocab, _, _>::new(coroutine, &mut buffer);

            loop {
                let (request, mut answer) = match pump.resume() {
                    PumpState::Yielded { request, answer } => (request, answer),
                    PumpState::Complete(output) => return output,
                };

                match request {
                    AppYield::fs(ask) => {
                        self.asked.push(String::from("fs"));
                        self.fs.serve(ask, answer);
                    }
                    AppYield::net(NetYield::Connect(to)) => {
                        self.asked.push(format!("connect {:?}", to.endpoint));
                        let output = NetOutput::Connect(Ok(Handle(0)));
                        answer.reply(AppOutput::net(output));
                    }
                    AppYield::net(NetYield::Close(handle)) => {
                        self.asked.push(format!("close {handle:?}"));
                        answer.reply(AppOutput::net(NetOutput::Close(Ok(()))));
                    }
                    AppYield::net(NetYield::Write(params)) => {
                        self.written += &String::from_utf8(params.bytes).unwrap();
                        answer.reply(AppOutput::net(NetOutput::Write(Ok(()))));
                    }
                    AppYield::net(NetYield::Read(params)) => {
                        let chunk = self.reads.pop_front().unwrap_or_default();
                        let spare = answer.spare(params.handle).unwrap();
                        spare[..chunk.len()].copy_from_slice(chunk);
                        answer.filled(params.handle, chunk.len());
                    }
                    _ => panic!("unexpected request"),
                }
            }
        }
    }

    /// Sends `message` over plain TCP to `smtp.example.org` without SASL,
    /// each read answered with the next of `reads`, its copy flagged seen
    /// asked of the Maildir store at `root` in `mailbox`; gives the outcome
    /// and the hand.
    fn send<'a>(
        root: &Path,
        mailbox: &str,
        message: &[u8],
        reads: &[&'a [u8]],
    ) -> (pim::Result<PimSent>, Hand<'a>) {
        let host = String::from("smtp.example.org");
        let mut smtp = SmtpBackend {
            transport: SmtpSessionTransport::Tcp { host, port: 25 },
            domain: Ipv4Addr::new(127, 0, 0, 1).into(),
            session: Default::default(),
            sasl: None,
        };
        let store = MaildirStore {
            root: root.to_str().unwrap().into(),
            maildirpp: false,
            separator: ':',
        };
        let options = Default::default();
        let mut storage = Storage::Maildir(MaildirBackend { store, options });
        let flags = [PimFlag::from_iana(PimFlagIana::Seen)];
        let (smtp, storage) = (Some(&mut smtp), Some(&mut storage));

        let mut hand = Hand::new(reads);
        let sent = hand.pump(send_message(
            IO,
            smtp,
            storage,
            Some(mailbox),
            message,
            &flags,
        ));
        (sent, hand)
    }

    /// What `StdoutPrinter` writes to a pipe for `data`.
    fn printed<T: fmt::Display + Serialize>(json: bool, data: T) -> String {
        let out = String::new();
        let mut printer = Kept { json, out };
        printer.out(data).unwrap();
        printer.out
    }

    /// The exit status of a command ending on the item errors `errors`, as
    /// `main` gives it.
    fn status(errors: &[ItemError]) -> i32 {
        match partial_when(errors).map_err(error::coded) {
            Ok(()) => 0,
            Err(err) => partial_outcome_of(&err).unwrap().status(),
        }
    }

    /// The names of the files in `dir`.
    fn names(dir: &Path) -> Vec<String> {
        let names = fs::read_dir(dir).unwrap();
        Vec::from_iter(names.map(|e| e.unwrap().file_name().into_string().unwrap()))
    }

    /// A message read from a file goes out with CRLF line endings and
    /// without its `Bcc:` field, every recipient in the envelope; only once
    /// the session closed is its copy, `Bcc:` kept and flagged seen, filed
    /// in the mailbox, whose id the receipt names, with status 0.
    #[test]
    fn a_sent_message_is_filed_and_its_id_printed() {
        let dir = tempfile::tempdir().unwrap();
        maildirs(dir.path(), &["", "Sent"]);
        let file = dir.path().join("message.eml");
        fs::write(&file, "From: a@x.org\nTo: b@x.org\nBcc: c@x.org\n\nhi\n").unwrap();
        let message = message(&[file.to_str().unwrap().into()]).unwrap();

        let (sent, hand) = send(dir.path(), "Sent", &message, &ACCEPTED);

        let Ok(PimSent::Filed(Some(id))) = sent else {
            panic!("a filed copy expected");
        };
        let name = format!("{id}:2,S");
        let cur = dir.path().join("Sent").join("cur");
        assert_eq!(names(&cur), [name.as_str()]);
        let copy = "From: a@x.org\r\nTo: b@x.org\r\nBcc: c@x.org\r\n\r\nhi\r\n";
        assert_eq!(fs::read_to_string(cur.join(name)).unwrap(), copy);
        let sent = "MAIL FROM:<a@x.org>\r\nRCPT TO:<b@x.org>\r\nRCPT TO:<c@x.org>\r\n\
            DATA\r\nFrom: a@x.org\r\nTo: b@x.org\r\n\r\nhi\r\n.\r\nQUIT\r\n";
        assert!(hand.written.ends_with(sent), "{}", hand.written);
        let connect = r#"connect Tcp { host: "smtp.example.org", port: 25 }"#;
        assert_eq!(hand.asked[..3], [connect, "close Handle(0)", "fs"]);
        assert!(hand.asked[3..].iter().all(|ask| ask == "fs"));

        let output = SendOutput::new(PimSent::Filed(Some(id.clone())), Some("Sent"));
        let expected = format!("Message {id} successfully saved and sent\n");
        let output = (printed(false, &output), status(&output.errors));
        assert_eq!(output, (expected, 0));
    }

    /// A copy that cannot be filed once the message went out fails no
    /// send: it is an item error after the receipt, under the code of its
    /// cause, with status 3.
    #[test]
    fn a_copy_not_filed_is_an_item_error_after_the_send() {
        let dir = tempfile::tempdir().unwrap();
        maildirs(dir.path(), &[""]);
        let message = b"From: a@x.org\r\nTo: b@x.org, c@x.org\r\n\r\nhi\r\n";

        let (sent, hand) = send(dir.path(), "sent", message, &ACCEPTED);

        let Ok(PimSent::Unfiled(err)) = sent else {
            panic!("an unfiled copy expected");
        };
        assert!(hand.written.ends_with(".\r\nQUIT\r\n"), "{}", hand.written);
        let output = SendOutput::new(PimSent::Unfiled(err), Some("sent"));
        let expected = "{\"id\":null,\"saved\":false,\"sent\":true,\"queued\":false,\
            \"errors\":[{\"id\":null,\"code\":\"mailbox-not-found\",\
            \"error\":\"Message sent, but saving a copy to sent failed\",\
            \"sources\":[\"Maildir mailbox `sent` not found\"]}]}\n";
        let output = (printed(true, &output), status(&output.errors));
        assert_eq!(output, (String::from(expected), 3));

        let text = "Maildir mailbox `Nope` not found";
        let err = PimError::new(PimErrorCode::MailboxNotFound, text);
        let output = SendOutput::new(PimSent::Unfiled(err), Some("Nope"));
        let expected = "Message successfully sent\n\
            \n\
            Error:  -  mailbox-not-found  Message sent, but saving a copy to Nope failed\n";
        let output = (printed(false, &output), status(&output.errors));
        assert_eq!(output, (String::from(expected), 3));
    }

    /// A recipient the server refuses fails the command under its code,
    /// no copy asked of the storage.
    #[test]
    fn a_refused_send_files_no_copy() {
        let dir = tempfile::tempdir().unwrap();
        maildirs(dir.path(), &["", "Sent"]);
        let message = b"From: a@x.org\r\nTo: refused@x.org\r\n\r\nhi\r\n";
        let refused: [&[u8]; 2] = [b"550 5.1.1 No such user\r\n", b"250 ok\r\n"];

        let (sent, hand) = send(
            dir.path(),
            "Sent",
            message,
            &[&ACCEPTED[..3], &refused].concat(),
        );

        let Err(err) = sent else {
            panic!("a refused send expected");
        };
        assert!(
            !hand.asked.iter().any(|ask| ask == "fs"),
            "{:?}",
            hand.asked
        );
        assert!(names(&dir.path().join("Sent").join("cur")).is_empty());
        let err = error::coded(report(err));
        let status = failure_status(&err);
        let expected = "{\"code\":\"recipient-refused\",\"error\":\"SMTP server refused \
            recipient <refused@x.org>: 550 5.1.1 No such user\",\"sources\":[],\
            \"backtrace\":null}\n";
        let output = (printed(true, ErrorReport::<ErrorCode>::from(err)), status);
        assert_eq!(output, (String::from(expected), 1));
    }

    /// A refusal the server named fails the command under Himalaya's code.
    #[test]
    fn a_named_refusal_prints_its_code() {
        let codes = [PimErrorCode::PermissionDenied, PimErrorCode::QuotaExceeded];
        let codes = codes.map(|code| error::code(&report(PimError::new(code, "refused"))));
        let expected = [ErrorCode::PermissionDenied, ErrorCode::QuotaExceeded];
        assert_eq!(codes, expected.map(Some));
    }

    /// Without an SMTP block the account cannot submit, without a storage
    /// it cannot file a copy, a word opening on no header field is no
    /// message, and `--save` with `--no-save` is no command: each refused
    /// before any connection.
    #[test]
    fn a_send_is_refused_before_any_connection() {
        let dir = tempfile::tempdir().unwrap();
        maildirs(dir.path(), &[""]);
        let message = "From: a@x.org\\nTo: b@x.org\\n\\nhi";

        let toml = account(dir.path(), "");
        let printed = flat(&toml, &["message", "send", "--json", message]);
        let expected = "{\"code\":\"capability-missing\",\"error\":\"Account `work` cannot \
            `submit`: it configures no sending backend (JMAP, Gmail, Graph, pimdir or SMTP)\",\
            \"sources\":[],\"backtrace\":null}\n";
        assert_eq!(printed, (String::from(expected), 1));

        let toml = "[accounts.work]\ndefault = true\nsmtp.server = \"smtp://127.0.0.1:1\"\n";
        let printed = flat(
            toml,
            &["message", "send", "--save", "Sent", "--json", message],
        );
        let expected = "{\"code\":\"capability-missing\",\"error\":\"Account `work` cannot \
            `message.add`: it configures no storage backend\",\"sources\":[],\
            \"backtrace\":null}\n";
        assert_eq!(printed, (String::from(expected), 1));

        let printed = flat(toml, &["message", "send", "--json", "nope"]);
        let expected = "{\"code\":null,\"error\":\"No file at `nope`, nor a header field \
            opening a message\",\"sources\":[],\"backtrace\":null}\n";
        assert_eq!(printed, (String::from(expected), 1));

        let both = [
            "flat",
            "message",
            "send",
            "--save",
            "Sent",
            "--no-save",
            message,
        ];
        assert!(Cli::try_parse_from(both).is_err());
    }

    /// A secret command IMAP and SMTP share runs once for the account,
    /// while their backends are built: both find its value kept, neither
    /// runs it again.
    #[test]
    fn a_secret_command_imap_and_smtp_share_runs_once() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("count");
        let secret = format!(
            "{{ authcid = \"alice\", passwd.command = \
            [\"sh\", \"-c\", \"echo run >> {}; echo s3cret\"] }}",
            count.display()
        );
        let path = dir.path().join("config.toml");
        let toml = format!(
            "[accounts.work]\ndefault = true\n\
            imap.server = \"imap://127.0.0.1:1\"\nimap.sasl.plain = {secret}\n\
            smtp.server = \"smtp://127.0.0.1:1\"\nsmtp.sasl.plain = {secret}\n"
        );
        fs::write(&path, toml).unwrap();
        let args = ["flat", "-c", path.to_str().unwrap(), "mailbox", "list"];
        let cli = Cli::try_parse_from(args).unwrap();
        let mut config = himalaya::config::Config::load(&cli.config.paths).unwrap();
        let (_, mut account) = config.take_account(None).unwrap();
        let (mut resolver, memo) = (SecretResolver::new(), Arc::default());

        let imap = account.imap.take().unwrap();
        let (imap, _, _) = imap_backend(imap, &mut resolver, &memo).unwrap();
        let smtp = account.smtp.take().unwrap();
        let (smtp, _) = smtp_backend(smtp, &mut resolver, &memo).unwrap();

        assert_eq!(fs::read_to_string(count).unwrap(), "run\n");
        let mut hand = Hand::new(&[]);
        for sasl in [imap.config.sasl, smtp.sasl] {
            let user = sasl.as_ref().and_then(PimSasl::user).unwrap();
            let secret = hand.pump(user.secret.get(IO)).unwrap();
            assert_eq!(secret.expose_secret(), "s3cret");
        }
        assert!(hand.asked.is_empty(), "{:?}", hand.asked);
    }
}
