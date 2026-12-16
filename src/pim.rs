//! # PIM
//!
//! The unified commands (mailbox, envelope, flag, message, attachment and
//! vacation) over io-pim's contract: the account's storage opened as one
//! of the backends the libraries bind (IMAP, JMAP, Gmail, Graph, Maildir,
//! mbox, and pimdir in Himalaya) before the command.
//!
//! Its secrets are resolved ahead, the configuration converted by hand,
//! and the contract's answers converted into Himalaya's output.
//!
//! The storage a command reaches is the one [`Resolution`] picks, so
//! `--backend` and the refusals stay the unified commands'; the auto-reply
//! reaches the backend keeping it, which may not store the mail.

#[cfg(feature = "mbox")]
use std::env;
#[cfg(feature = "smtp")]
use std::net::Ipv4Addr;
use std::{fmt, iter, sync::Arc};

use anyhow::{Result, anyhow};
use chrono::{DateTime, FixedOffset, Local};
use io_free::{buffer::ReadBuffers, io::Io, run::Run};
#[cfg(feature = "gmail")]
use io_gmail::pim::{GmailPimBackend, GmailPimConfig};
#[cfg(any(feature = "jmap", feature = "gmail", feature = "msgraph"))]
use io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN;
#[cfg(feature = "imap")]
use io_imap::{
    client::ImapSession,
    pim::{ImapPimBackend, ImapPimConfig},
    rfc3501::noop::imap_noop,
    send::IMAP_MAX_MESSAGE_LEN,
    session::{ImapSessionOpenOptions, ImapSessionTransport},
};
#[cfg(feature = "jmap")]
use io_jmap::pim::{JmapPimAuth, JmapPimBackend, JmapPimConfig, jmap_keyword};
#[cfg(feature = "maildir")]
use io_maildir::{
    client::MaildirSession, flag::KeywordHeader, maildir::resolve::maildir_resolve,
    pim::MaildirPimBackend,
};
#[cfg(feature = "mbox")]
use io_mbox::{
    client::MboxSession, format::MboxFormat, lock::MboxLockOptions, path::MboxFsPath,
    pim::MboxPimBackend,
};
#[cfg(feature = "msgraph")]
use io_msgraph::pim::{MsgraphPimBackend, MsgraphPimConfig};
#[cfg(any(
    feature = "imap",
    feature = "jmap",
    feature = "gmail",
    feature = "msgraph"
))]
use io_net::connect::NetProfile;
#[cfg(feature = "smtp")]
use io_net_std::{
    NetProfileAddError,
    view::{NetProfileView, NetView},
};
#[cfg(any(
    feature = "smtp",
    feature = "jmap",
    feature = "gmail",
    feature = "msgraph"
))]
use io_pim::mail::message::PimSubmit;
#[cfg(any(feature = "jmap", feature = "gmail"))]
use io_pim::mail::vacation::{PimVacationGet, PimVacationSet};
#[cfg(any(
    feature = "imap",
    feature = "jmap",
    feature = "gmail",
    feature = "msgraph",
    feature = "maildir",
    feature = "mbox"
))]
use io_pim::mail::{
    envelope::PimEnvelopeList,
    flag::PimFlagWrite,
    mailbox::{PimMailboxCreate, PimMailboxDelete, PimMailboxList, PimMailboxRename},
    message::{PimMessageAdd, PimMessageCopy, PimMessageDelete, PimMessageGet, PimMessageMove},
    search::{PimEnvelopeSearch, PimSearch},
};
#[cfg(any(feature = "imap", feature = "smtp"))]
use io_pim::sasl::{PimSasl, PimSaslUser};
#[cfg(network)]
use io_pim::secret::{PimSecret, PimSecretMemo};
use io_pim::{
    error::{self as pim, PimError, PimErrorCode},
    mail::{
        envelope::{PimAddress, PimEnvelope, PimEnvelopes},
        flag::{PimFlag, PimFlagIana, PimFlagOp, PimFlagged},
        mailbox::PimMailboxes,
        message::{PimDeletion, PimMessage, PimMessagesDeleted, PimMessagesDone},
        vacation::{PimVacation, PimVacationPatch},
    },
};
#[cfg(feature = "smtp")]
use io_smtp::{
    client::SmtpSession,
    pim::SmtpPimBackend,
    send::SMTP_MAX_REPLY_LEN,
    session::{SmtpSessionOpenData, SmtpSessionOpenOptions, transport::SmtpSessionTransport},
};
#[cfg(feature = "smtp")]
use log::debug;
use pimalaya_cli::{
    error::with_code,
    listing::{Listing, ListingPage},
    printer::Printer,
    sanitize,
};
#[cfg(network)]
use pimalaya_config::secret::{Secret, SecretResolver};
use schemars::JsonSchema;
use serde::Serialize;
#[cfg(any(feature = "imap", feature = "jmap", feature = "smtp"))]
use url::Url;

#[cfg(feature = "gmail")]
use crate::config::gmail::GmailConfig;
#[cfg(feature = "maildir")]
use crate::config::maildir::{MaildirConfig, MaildirKeywordHeaderConfig, MaildirLayoutConfig};
#[cfg(feature = "mbox")]
use crate::config::mbox::{MboxConfig, MboxFormatConfig};
#[cfg(feature = "msgraph")]
use crate::config::msgraph::MsgraphConfig;
#[cfg(feature = "smtp")]
use crate::config::smtp::SmtpConfig;
#[cfg(feature = "mbox")]
use crate::mcp;
#[cfg(any(
    feature = "imap",
    feature = "jmap",
    feature = "gmail",
    feature = "msgraph",
    feature = "smtp"
))]
use crate::net::NetBackend;
#[cfg(feature = "pimdir")]
use crate::pimdir::{client::PimdirClient, pim::PimdirPimBackend};
#[cfg(any(feature = "imap", feature = "jmap", feature = "smtp"))]
use crate::server::parse_server;
use crate::{
    account::context::Account,
    app::{App, AppVocab},
    cli::resolve_account,
    config::{AccountConfig, sasl::SaslConfig},
    error::{ErrorCode, ItemError, page_token_invalid, partial_when, write_item_errors},
    listing::counts,
    session::{Session, SessionAccount},
    unified::{
        attachment::cli::AttachmentCommand,
        backend::Backend,
        capability::{self, Capability, Resolution},
        email::{
            mailbox::{Mailbox, MailboxRole, validate_name},
            outcome::Outcome,
            search::query::SearchEmailsQuery,
        },
        envelope::{
            list::EnvelopeListCommand,
            search::{EnvelopeSearchCommand, query_text},
        },
        flag::{arg::MessageIdsArg, cli::FlagCommand},
        mailbox::{
            arg::resolve_mailbox_or_default, create::MailboxCreateCommand,
            delete::MailboxDeleteCommand, list::MailboxListCommand, rename::MailboxRenameCommand,
        },
        message::{
            add::MessageAddCommand,
            cli::MessageCommand,
            delete::MessageDeleteCommand,
            handler::{self, MessageRouteOutput, Outcome as MessageOutcome},
            read::MessageReadCommand,
            send::MessageSendCommand,
        },
        vacation::{cli::VacationCommand, get::VacationGetOutput, set::VacationSetOutput},
    },
};
#[cfg(feature = "imap")]
use crate::{config::imap::ImapConfig, imap::id::resolve_auto_id_params};
#[cfg(feature = "jmap")]
use crate::{
    config::jmap::{JmapAuthConfig, JmapConfig},
    jmap::cli::jmap_account_open,
};
#[cfg(network)]
use crate::{net, secret};

/// The size each read buffer starts at, in octets.
const BUFFER_SIZE: usize = 16 * 1024;

/// The storage of the account, a backend of the contract or pimdir.
pub enum Storage {
    /// An IMAP account.
    #[cfg(feature = "imap")]
    Imap(ImapPimBackend),
    /// A JMAP account.
    #[cfg(feature = "jmap")]
    Jmap(Box<JmapPimBackend>),
    /// A Gmail account.
    #[cfg(feature = "gmail")]
    Gmail(Box<GmailPimBackend>),
    /// A Microsoft Graph account.
    #[cfg(feature = "msgraph")]
    Msgraph(Box<MsgraphPimBackend>),
    /// A Maildir store.
    #[cfg(feature = "maildir")]
    Maildir(MaildirPimBackend),
    /// An mbox store.
    #[cfg(feature = "mbox")]
    Mbox(MboxPimBackend),
    /// A pimdir store.
    #[cfg(feature = "pimdir")]
    Pimdir(Box<PimdirPimBackend>),
}

impl Storage {
    /// Opens the IMAP session or reads the JMAP one before the command: an
    /// unreachable server fails it before anything else runs.
    ///
    /// The Gmail and Graph sessions open on their token, no request sent.
    async fn open(&mut self, _io: Io<AppVocab>) -> pim::Result<()> {
        match *self {
            #[cfg(feature = "imap")]
            Self::Imap(ref mut imap) => imap.session(_io).await.map(drop),
            #[cfg(feature = "jmap")]
            Self::Jmap(ref mut jmap) => jmap.session(_io).await.map(drop),
            #[cfg(feature = "gmail")]
            Self::Gmail(ref mut gmail) => gmail.session(_io).await.map(drop),
            #[cfg(feature = "msgraph")]
            Self::Msgraph(ref mut msgraph) => msgraph.session(_io).await.map(drop),
            #[cfg(feature = "maildir")]
            Self::Maildir(_) => Ok(()),
            #[cfg(feature = "mbox")]
            Self::Mbox(_) => Ok(()),
            #[cfg(feature = "pimdir")]
            Self::Pimdir(_) => Ok(()),
        }
    }

    /// Tells a storage queuing its sends for a sync engine (pimdir) the
    /// mailbox it queues the next one under and whether it has the copy.
    fn queue(&mut self, _outbox: Option<&str>, _copy: bool) {
        match self {
            #[cfg(feature = "pimdir")]
            Self::Pimdir(pimdir) => {
                pimdir.outbox = _outbox.map(String::from);
                pimdir.copy = _copy;
            }
            #[allow(unreachable_patterns)]
            _ => {}
        }
    }

    /// Whether the storage queues its writes for a sync engine (pimdir),
    /// so a confirmation says queued rather than done.
    fn queues(&self) -> bool {
        match *self {
            #[cfg(feature = "pimdir")]
            Self::Pimdir(_) => true,
            #[allow(unreachable_patterns)]
            _ => false,
        }
    }
}

/// The dispatch: each capability of the storage handed to its backend,
/// named by its method, its arguments past `io` and its output.
///
/// The contract's errors are reported as Himalaya's, pimdir's passed
/// through.
macro_rules! dispatch {
    ($($method:ident($($arg:ident: $ty:ty),*) -> $output:ty;)*) => {
        impl Storage {$(
            #[cfg_attr(not(backend), allow(unused_variables))]
            async fn $method(&mut self, io: Io<AppVocab>, $($arg: $ty),*) -> Result<$output> {
                match *self {
                    #[cfg(feature = "imap")]
                    Self::Imap(ref mut imap) => imap.$method(io, $($arg),*).await.map_err(report),
                    #[cfg(feature = "jmap")]
                    Self::Jmap(ref mut jmap) => jmap.$method(io, $($arg),*).await.map_err(report),
                    #[cfg(feature = "gmail")]
                    Self::Gmail(ref mut gmail) => {
                        gmail.$method(io, $($arg),*).await.map_err(report)
                    }
                    #[cfg(feature = "msgraph")]
                    Self::Msgraph(ref mut msgraph) => {
                        msgraph.$method(io, $($arg),*).await.map_err(report)
                    }
                    #[cfg(feature = "maildir")]
                    Self::Maildir(ref mut maildir) => {
                        maildir.$method(io, $($arg),*).await.map_err(report)
                    }
                    #[cfg(feature = "mbox")]
                    Self::Mbox(ref mut mbox) => mbox.$method(io, $($arg),*).await.map_err(report),
                    #[cfg(feature = "pimdir")]
                    Self::Pimdir(ref mut pimdir) => pimdir.$method(io, $($arg),*).await,
                }
            }
        )*}
    };
}

dispatch! {
    mailbox_list(counts: bool) -> PimMailboxes;
    mailbox_create(name: &str, parent: Option<&str>) -> (Option<String>, String);
    mailbox_rename(mailbox: &str, name: &str) -> (Option<String>, String);
    mailbox_delete(mailbox: &str) -> String;
    envelope_list(mailbox: &str, page: u32, size: Option<u32>, attachment: bool) -> PimEnvelopes;
    message_get(mailbox: &str, id: &str, seen: bool) -> PimMessage;
    message_add(mailbox: &str, message: &[u8], flags: &[PimFlag]) -> Option<String>;
    message_copy(from: &str, to: &str, ids: &[&str]) -> PimMessagesDone;
    message_move(from: &str, to: &str, ids: &[&str]) -> PimMessagesDone;
    message_delete(mailbox: &str, ids: &[&str], trash: Option<&str>) -> Option<PimMessagesDeleted>;
    flag_write(mailbox: &str, ids: &[&str], flags: &[PimFlag], op: PimFlagOp) -> PimFlagged;
}

impl Storage {
    /// Searches a page of envelopes with `query`, the contract's errors
    /// reported as Himalaya's, pimdir's passed through.
    ///
    /// A server gets its filter and order, a store of raw messages its
    /// order (the `App`'s search module holding `query` evaluates it),
    /// pimdir the query itself.
    #[cfg_attr(not(backend), allow(unused_variables))]
    async fn envelope_search(
        &mut self,
        io: Io<AppVocab>,
        mailbox: &str,
        query: &SearchEmailsQuery,
        (page, size): (u32, Option<u32>),
        attachment: bool,
    ) -> Result<PimEnvelopes> {
        #[cfg(any(
            feature = "imap",
            feature = "jmap",
            feature = "gmail",
            feature = "msgraph",
            feature = "maildir",
            feature = "mbox"
        ))]
        let search = PimSearch {
            filter: query.filter.as_ref(),
            sort: query.sort.as_ref(),
        };

        match *self {
            #[cfg(feature = "imap")]
            Self::Imap(ref mut imap) => imap
                .envelope_search(io, mailbox, &search, page, size, attachment)
                .await
                .map_err(report),
            #[cfg(feature = "jmap")]
            Self::Jmap(ref mut jmap) => jmap
                .envelope_search(io, mailbox, &search, page, size, attachment)
                .await
                .map_err(report),
            #[cfg(feature = "gmail")]
            Self::Gmail(ref mut gmail) => gmail
                .envelope_search(io, mailbox, &search, page, size, attachment)
                .await
                .map_err(report),
            #[cfg(feature = "msgraph")]
            Self::Msgraph(ref mut msgraph) => msgraph
                .envelope_search(io, mailbox, &search, page, size, attachment)
                .await
                .map_err(report),
            #[cfg(feature = "maildir")]
            Self::Maildir(ref mut maildir) => maildir
                .envelope_search(io, mailbox, &search, page, size, attachment)
                .await
                .map_err(report),
            #[cfg(feature = "mbox")]
            Self::Mbox(ref mut mbox) => mbox
                .envelope_search(io, mailbox, &search, page, size, attachment)
                .await
                .map_err(report),
            #[cfg(feature = "pimdir")]
            Self::Pimdir(ref mut pimdir) => {
                pimdir
                    .envelope_search(io, mailbox, query, page, size, attachment)
                    .await
            }
        }
    }

    /// Reads the auto-reply, or changes what `patch` names then reads it,
    /// on Gmail, refused on the others.
    ///
    /// JMAP runs on the `jmap` slot. The contract's errors are reported as
    /// Himalaya's.
    #[cfg_attr(not(feature = "gmail"), allow(unused_variables, unreachable_code))]
    async fn vacation(
        &mut self,
        io: Io<AppVocab>,
        account: &str,
        patch: Option<PimVacationPatch>,
    ) -> Result<PimVacation> {
        let vacation: pim::Result<PimVacation> = match (self, patch) {
            #[cfg(feature = "gmail")]
            (Self::Gmail(gmail), None) => gmail.vacation_get(io).await,
            #[cfg(feature = "gmail")]
            (Self::Gmail(gmail), Some(patch)) => gmail.vacation_set(io, patch).await,
            #[allow(unreachable_patterns)]
            _ => {
                let text = "cannot `vacation`: this build keeps no client for it";
                return Err(capability::missing(format!("Account `{account}` {text}")));
            }
        };
        vacation.map_err(report)
    }
}

/// The `mailbox list` output, the mailboxes of the account.
#[derive(Serialize, JsonSchema)]
pub struct MailboxListOutput {
    /// The name of the account listed.
    #[serde(skip)]
    pub account: String,
    /// The storage backend the account resolved to.
    #[serde(skip)]
    pub backend: Option<&'static str>,
    /// Whether the counts are printed.
    #[serde(skip)]
    pub counts: bool,
    /// The mailboxes, in the order the backend returned them.
    pub mailboxes: Vec<Mailbox>,
    /// The error of each mailbox the account could not read, in the
    /// order met.
    pub errors: Vec<ItemError>,
}

impl MailboxListOutput {
    /// The output of `listing`, each item error under Himalaya's code.
    fn new(account: String, counts: bool, listing: PimMailboxes) -> Self {
        let mailboxes = listing.mailboxes.into_iter().map(|m| Mailbox {
            id: m.id,
            name: m.name,
            role: m.role.map(|role| MailboxRole::parse(role.name())),
            total: m.total,
            unread: m.unread,
        });
        Self {
            account,
            backend: None,
            counts,
            mailboxes: mailboxes.collect(),
            errors: item_errors(listing.errors),
        }
    }
}

impl fmt::Display for MailboxListOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut listing = Listing::new(&self.account, self.backend);

        for mailbox in &self.mailboxes {
            let id = sanitize::text(&mailbox.id).into_owned();
            let role = mailbox.role.as_ref().map(ToString::to_string);
            let mut row = vec![id, role.unwrap_or_default()];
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

/// The `mailbox create` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxCreateOutput {
    /// The new mailbox's id, `null` when the backend queued the creation
    /// for its sync engine, the id arriving with the sync.
    pub id: Option<String>,
    /// Its full name, the parent's path joined where the backend names
    /// the hierarchy by path.
    pub name: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxCreateOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = sanitize::text(&self.name);
        match &self.id {
            _ if self.queued => writeln!(f, "Mailbox `{name}` queued for creation"),
            Some(id) => writeln!(
                f,
                "Successfully created mailbox `{name}` as `{}`",
                sanitize::text(id)
            ),
            None => writeln!(f, "Successfully created mailbox `{name}`"),
        }
    }
}

/// The `mailbox rename` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxRenameOutput {
    /// The mailbox's id once renamed, which a backend naming mailboxes by
    /// path changes, `null` when the backend queued the rename.
    pub id: Option<String>,
    /// Its new full name, the parent kept where the backend names the
    /// hierarchy by path.
    pub name: String,
    /// The mailbox as it was given, for the confirmation.
    #[serde(skip)]
    pub mailbox: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxRenameOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (mailbox, name) = (sanitize::text(&self.mailbox), sanitize::text(&self.name));
        if self.queued {
            return writeln!(f, "Rename of mailbox `{mailbox}` to `{name}` queued");
        }
        writeln!(f, "Successfully renamed mailbox `{mailbox}` to `{name}`")
    }
}

/// The `mailbox delete` output.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MailboxDeleteOutput {
    /// The id of the mailbox deleted.
    pub id: String,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
}

impl fmt::Display for MailboxDeleteOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = sanitize::text(&self.id);
        if self.queued {
            return writeln!(f, "Deletion of mailbox `{id}` queued");
        }
        writeln!(f, "Successfully deleted mailbox `{id}`")
    }
}

/// The `envelope list` output, the envelopes of one page and the cursor
/// of the next.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeListOutput {
    /// The name of the account listed.
    #[serde(skip)]
    pub account: String,
    /// The storage backend the account resolved to.
    #[serde(skip)]
    pub backend: Option<&'static str>,
    /// The mailbox listed, its alias resolved.
    #[serde(skip)]
    pub mailbox: String,
    /// The search query as given, `None` for a plain listing.
    #[serde(skip)]
    pub query: Option<String>,
    /// The page listed.
    #[serde(skip)]
    pub page: ListingPage,
    /// The cells of the plain listing.
    #[serde(skip)]
    pub rows: Vec<[String; 5]>,
    /// The envelopes of this page.
    #[schemars(with = "Vec<crate::unified::email::envelope::Envelope>")]
    pub envelopes: Vec<Envelope>,
    /// The cursor of the next page, `null` once the listing is complete,
    /// given back through `--page-token`.
    pub next_page: Option<String>,
    /// How many messages the mailbox holds, `null` when the backend does
    /// not answer it within the listing, and always for a search.
    pub total: Option<u64>,
    /// The error of each envelope the page could not list, in the order
    /// met.
    pub errors: Vec<ItemError>,
}

/// An envelope.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    /// The id commands take.
    pub id: String,
    /// The bare `Message-ID`.
    pub message_id: Option<String>,
    /// The bare ids of `In-Reply-To`.
    pub in_reply_to: Vec<String>,
    /// The flags.
    pub flags: Vec<Flag>,
    /// The subject.
    pub subject: Option<String>,
    /// The senders.
    pub from: Vec<Address>,
    /// The recipients.
    pub to: Vec<Address>,
    /// The date.
    pub date: Option<DateTime<FixedOffset>>,
    /// The size, in octets.
    pub size: Option<u64>,
    /// Whether the message holds an attachment, `null` when not asked.
    pub has_attachment: Option<bool>,
}

/// A flag, serialized as v3's [`crate::unified::email::flag::Flag`].
#[derive(Serialize)]
pub struct Flag {
    /// The flag as the backend spells it.
    pub raw: String,
    /// The IANA keyword it stands for.
    pub iana: Option<&'static str>,
}

/// The `flag add`, `flag remove` and `flag set` output, naming the flags
/// written.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlagOutput {
    /// What the write did, for the confirmation.
    #[serde(skip)]
    pub op: PimFlagOp,
    /// The flags written.
    #[schemars(with = "Vec<crate::unified::email::flag::Flag>")]
    pub flags: Vec<Flag>,
    /// How many of the given messages were acted on.
    pub count: usize,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// The error of each message not acted on, in the order given.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for FlagOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.count;
        let flags = Vec::from_iter(self.flags.iter().map(|flag| flag.raw.as_str()));
        let flags = flags.join(", ");
        let line = match (self.op, self.queued) {
            (PimFlagOp::Add, false) => "Successfully added flags to",
            (PimFlagOp::Add, true) => "Flags queued for adding on",
            (PimFlagOp::Remove, false) => "Successfully removed flags from",
            (PimFlagOp::Remove, true) => "Flags queued for removal from",
            (PimFlagOp::Set, false) => "Successfully set flags on",
            (PimFlagOp::Set, true) => "Flags queued for setting on",
        };
        writeln!(f, "{line} {count} message(s): {flags}")?;
        write_item_errors(f, &self.errors)
    }
}

/// An address.
#[derive(Serialize)]
pub struct Address {
    /// The display name.
    pub name: Option<String>,
    /// The address.
    pub email: String,
}

/// How the plain listing prints an envelope: its date format, whether in
/// the local zone, and whether the recipients stand for the senders.
struct Rows<'a> {
    datetime_fmt: &'a str,
    local_tz: bool,
    recipient: bool,
}

impl Rows<'_> {
    /// The cells of an envelope, sanitized: its id, its flags, its date,
    /// its senders or `to` its recipients, its subject.
    ///
    /// The flags read `*` unread, `R` answered, `!` flagged, `@` attachment.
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
        backend: Option<&'static str>,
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
            query: None,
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
        let mut listing = Listing::new(&self.account, self.backend);
        listing.head("Mailbox", &self.mailbox);

        if let Some(query) = &self.query {
            listing.head("Query", query);
        }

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

/// The `message copy` and `message move` output: how many messages were
/// copied or moved.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CopyOutput {
    /// Whether the messages were moved rather than copied.
    #[serde(skip)]
    pub moved: bool,
    /// How many of the given messages were copied or moved.
    pub count: usize,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// The error of each message not acted on, in the order given.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for CopyOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.count;
        let verb = if self.moved { "moving" } else { "copying" };
        let done = if self.moved { "moved" } else { "copied" };

        if self.queued {
            writeln!(f, "{count} message(s) queued for {verb}")?;
        } else {
            writeln!(f, "{count} message(s) successfully {done}")?;
        }

        write_item_errors(f, &self.errors)
    }
}

/// The `message delete` output: what was done, and to how many messages.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MessageDeleteOutput")]
pub struct DeleteOutput {
    /// What became of the messages.
    pub action: DeleteAction,
    /// How many messages were acted on.
    pub count: usize,
    /// The ids of the messages acted on, as given and in that order, those
    /// of `errors` left out.
    pub ids: Vec<String>,
    /// Whether a sync engine applies the write later rather than now.
    pub queued: bool,
    /// The error of each message not acted on, in the order given.
    pub errors: Vec<ItemError>,
}

impl fmt::Display for DeleteOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.count;
        match (&self.action, self.queued) {
            (DeleteAction::MovedToTrash, true) => {
                writeln!(f, "Queued the move of {count} message(s) to the trash")
            }
            (DeleteAction::Deleted, true) => {
                writeln!(
                    f,
                    "Queued the deletion of {count} message(s) from the trash"
                )
            }
            (DeleteAction::MovedToTrash, false) => {
                writeln!(f, "Successfully moved {count} message(s) to the trash")
            }
            (DeleteAction::Deleted, false) => {
                writeln!(f, "Successfully deleted {count} message(s) from the trash")
            }
            (DeleteAction::Flagged, _) if count == 0 => {
                writeln!(f, "Flagged no message as deleted")
            }
            (DeleteAction::Flagged, _) => writeln!(
                f,
                "Flagged {count} message(s) as deleted; run an expunge on the trash to remove them",
            ),
        }?;

        write_item_errors(f, &self.errors)
    }
}

/// What `message delete` did to the messages it was given.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DeleteAction {
    /// They were moved to the trash.
    MovedToTrash,
    /// They were in the trash and were removed for good.
    Deleted,
    /// They were in the trash and were flagged `\Deleted`, an expunge
    /// still owing.
    Flagged,
}

/// An account opened for the commands of a session: its merged settings,
/// the storage resolved and the `smtp` block when it sends.
///
/// It holds the App the commands run on, its read buffer bound.
pub struct Opened {
    name: String,
    account: Account,
    resolution: Resolution,
    storage: Option<Storage>,
    #[cfg(feature = "smtp")]
    smtp: Option<SmtpConfig>,
    app: App<'static>,
    #[cfg(feature = "smtp")]
    limit: usize,
    #[cfg(feature = "smtp")]
    resolver: SecretResolver,
    #[cfg(feature = "smtp")]
    memo: Arc<PimSecretMemo>,
}

impl Opened {
    /// Whether a command lost the storage's connection, every later one
    /// being refused: a session opens the account again then.
    fn is_lost(&self) -> bool {
        match &self.storage {
            #[cfg(feature = "imap")]
            Some(Storage::Imap(imap)) => imap.session.as_ref().is_some_and(ImapSession::is_lost),
            _ => false,
        }
    }

    /// Keeps the storage's connection alive for an idle caller: `NOOP` on
    /// an IMAP session, nothing for a stateless backend.
    pub fn keep_alive(&mut self) -> Result<()> {
        #[cfg(feature = "imap")]
        if let Some(Storage::Imap(imap)) = &mut self.storage
            && let Some(session) = &mut imap.session
        {
            let noop = async |io| session.run(imap_noop(io, session.handle)).await;
            self.app.run(noop)?;
        }
        Ok(())
    }

    /// The merged settings of the account.
    pub fn account(&self) -> &Account {
        &self.account
    }

    /// The backends the account resolved to.
    pub fn resolution(&self) -> &Resolution {
        &self.resolution
    }

    /// Opens the storage, when the account has one, before the command.
    fn connect(&mut self) -> Result<()> {
        if let Some(storage) = &mut self.storage {
            self.app.run(|io| storage.open(io)).map_err(report)?;
        }
        Ok(())
    }

    /// The raw message `id` of `mailbox`, the source of a reply or a
    /// forward, left unseen.
    pub fn message_get(&mut self, mailbox: &str, id: &str) -> Result<Vec<u8>> {
        let storage = stored(&mut self.storage)?;
        let message = self
            .app
            .run(|io| storage.message_get(io, mailbox, id, false));
        Ok(message?.raw)
    }

    /// Adds the keyword `flag` to the message `id` of `mailbox`: the error
    /// of the message when not flagged.
    pub fn flag_add(
        &mut self,
        mailbox: &str,
        id: &str,
        flag: PimFlagIana,
    ) -> Result<Vec<ItemError>> {
        let storage = stored(&mut self.storage)?;
        let (ids, flags, op) = ([id], [PimFlag::from_iana(flag)], PimFlagOp::Add);
        let written = self
            .app
            .run(|io| storage.flag_write(io, mailbox, &ids, &flags, op))?;
        Ok(sorted_errors(written.errors, &ids))
    }

    /// Prints a composed message, or saves it flagged seen, sends it, or
    /// both, as `route` does: the receipt, `None` once printed.
    ///
    /// It saves in `save`, or where `message.send.save-copy` puts a sent
    /// one, unless `no_save`.
    pub fn route(
        &mut self,
        printer: &mut impl Printer,
        message: Vec<u8>,
        save: Option<&str>,
        no_save: bool,
        send: bool,
    ) -> Result<Option<MessageRouteOutput>> {
        let save = self
            .account
            .resolve_save(save, no_save, send)
            .map(String::from);
        if !send && save.is_none() {
            handler::print(printer, message)?;
            return Ok(None);
        }

        let flags = [PimFlag::from_iana(PimFlagIana::Seen)];
        route(self, &message, &flags, save.as_deref(), send)
    }
}

/// Runs `command` over the account the session keeps opened, opened when
/// none is kept and dropped once the command fails or loses its connection.
///
/// Refused first when the account does not serve `capabilities` (nor
/// `--no-save` with `no_copy`), a refusal keeping it.
fn kept(
    session: &mut Session,
    capabilities: &[Capability],
    no_copy: bool,
    command: impl FnOnce(&mut Opened) -> Result<()>,
) -> Result<()> {
    if let Some(opened) = &session.pim {
        opened.resolution.require(capabilities)?;
        if no_copy {
            opened.resolution.require_no_copy()?;
        }
    }

    let opened = match &mut session.pim {
        Some(opened) => opened,
        slot => slot.insert(open(session.account, capabilities, no_copy)?),
    };
    let result = command(opened);

    if result.is_err() || opened.is_lost() {
        session.pim = None;
    }

    result
}

/// Lists the mailboxes of the account, the role aliases laid over them.
pub fn mailbox_list(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MailboxListCommand,
) -> Result<()> {
    kept(session, &[Capability::MailboxList], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        let listing = app.run(|io| storage.mailbox_list(io, cmd.counts))?;
        let mut output = MailboxListOutput::new(opened.name.clone(), cmd.counts, listing);
        account.apply_role_aliases(&mut output.mailboxes, |_alias| match &*storage {
            #[cfg(feature = "maildir")]
            Storage::Maildir(maildir) => {
                let found = app.run(|io| maildir_resolve(io, &maildir.store, _alias));
                found.ok().map(|maildir| maildir.path().to_string())
            }
            #[allow(unreachable_patterns)]
            _ => None,
        });

        output.backend = opened.resolution.storage.map(Backend::as_str);
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Creates a mailbox at the top of the account or under `--parent`, its
/// alias resolved.
pub fn mailbox_create(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MailboxCreateCommand,
) -> Result<()> {
    kept(session, &[Capability::MailboxCreate], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;
        validate_name(&cmd.name)?;

        let parent = cmd.parent.as_deref();
        let parent = parent.map(|parent| account.resolve_mailbox(parent).to_string());
        let created = app.run(|io| storage.mailbox_create(io, &cmd.name, parent.as_deref()));
        let (id, name) = created?;
        let queued = storage.queues();
        printer.out(MailboxCreateOutput { id, name, queued })
    })
}

/// Renames the last level of a mailbox, its alias resolved.
pub fn mailbox_rename(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MailboxRenameCommand,
) -> Result<()> {
    kept(session, &[Capability::MailboxRename], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let mailbox = account.resolve_mailbox(&cmd.mailbox).to_string();
        validate_name(&cmd.name)?;
        let renamed = app.run(|io| storage.mailbox_rename(io, &mailbox, &cmd.name));
        let (id, name) = renamed?;
        let queued = storage.queues();
        printer.out(MailboxRenameOutput {
            id,
            name,
            mailbox,
            queued,
        })
    })
}

/// Deletes a mailbox and the messages it holds, its alias resolved.
pub fn mailbox_delete(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MailboxDeleteCommand,
) -> Result<()> {
    kept(session, &[Capability::MailboxDelete], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let mailbox = account.resolve_mailbox(&cmd.mailbox).to_string();
        let id = app.run(|io| storage.mailbox_delete(io, &mailbox))?;
        let queued = storage.queues();
        printer.out(MailboxDeleteOutput { id, queued })
    })
}

/// Lists one page of envelopes of a mailbox, most recent first.
pub fn envelope_list(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: EnvelopeListCommand,
) -> Result<()> {
    kept(session, &[Capability::EnvelopeList], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let page = match &cmd.page_token.token {
            None => cmd.page,
            Some(token) => {
                let page = token.parse().ok().filter(|page: &u32| *page > 0);
                page.ok_or_else(|| page_token_invalid(token))?
            }
        };
        let size = cmd.page_size.unwrap_or(account.envelopes_list_page_size());
        let size = Some(size).filter(|size| *size > 0);
        let mailbox = cmd.mailbox.resolve(account);
        let attachment = cmd.has_attachment;
        let listing = app.run(|io| storage.envelope_list(io, &mailbox, page, size, attachment))?;
        let rows = Rows {
            datetime_fmt: account.datetime_fmt(),
            local_tz: account.datetime_local_tz(),
            recipient: cmd.recipient,
        };

        let backend = opened.resolution.storage.map(Backend::as_str);
        let page = (page, size);
        let name = opened.name.clone();
        let output = EnvelopeListOutput::new(name, backend, mailbox, page, rows, listing);
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Searches one page of envelopes of a mailbox with the pimdir query
/// language, in the order asked, no total.
///
/// A refused query fails before the account opens.
pub fn envelope_search(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: EnvelopeSearchCommand,
) -> Result<()> {
    let json = printer.is_json();
    let capabilities = cmd.capabilities(json)?;
    kept(session, &capabilities, false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let page = match &cmd.page_token.token {
            None => cmd.page,
            Some(token) => {
                let page = token.parse().ok().filter(|page: &u32| *page > 0);
                page.ok_or_else(|| page_token_invalid(token))?
            }
        };
        let size = cmd.page_size.unwrap_or(account.envelopes_list_page_size());
        let size = Some(size).filter(|size| *size > 0);
        let mailbox = cmd.mailbox.resolve(account);
        let query = Arc::new(cmd.search_query(json)?);
        let attachment = cmd.has_attachment;
        #[cfg(any(feature = "maildir", feature = "mbox"))]
        {
            app.modules.search.query = Some(Arc::clone(&query));
        }
        let listing =
            app.run(|io| storage.envelope_search(io, &mailbox, &query, (page, size), attachment));
        #[cfg(any(feature = "maildir", feature = "mbox"))]
        {
            app.modules.search.query = None;
        }
        let listing = listing?;
        let rows = Rows {
            datetime_fmt: account.datetime_fmt(),
            local_tz: account.datetime_local_tz(),
            recipient: cmd.recipient,
        };

        let backend = opened.resolution.storage.map(Backend::as_str);
        let page = (page, size);
        let name = opened.name.clone();
        let mut output = EnvelopeListOutput::new(name, backend, mailbox, page, rows, listing);
        output.query = query_text(cmd.query.as_deref());
        output.total = None;
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Adds, removes or sets flags on messages of a mailbox, its alias
/// resolved, each id once.
///
/// An id it does not hold is an item error, the errors in the order of
/// the ids. JMAP writes keywords, which the receipt names.
pub fn flag_write(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: FlagCommand,
) -> Result<()> {
    kept(session, &cmd.capabilities(), false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let (op, mailbox, ids, flags) = match cmd {
            FlagCommand::Add(cmd) => (PimFlagOp::Add, cmd.mailbox, cmd.message_ids, cmd.flags),
            FlagCommand::Remove(cmd) => {
                (PimFlagOp::Remove, cmd.mailbox, cmd.message_ids, cmd.flags)
            }
            FlagCommand::Set(cmd) => (PimFlagOp::Set, cmd.mailbox, cmd.message_ids, cmd.flags),
        };
        let (mailbox, ids) = (mailbox.resolve(account), ids.ids());
        let flags = Vec::from_iter(flags.inner.iter().map(PimFlag::from));
        let written = app.run(|io| storage.flag_write(io, &mailbox, &ids, &flags, op))?;
        let errors = sorted_errors(written.errors, &ids);

        let flags = flags.iter().map(|flag| {
            #[allow(unreachable_patterns)]
            let raw = match storage {
                #[cfg(feature = "jmap")]
                Storage::Jmap(_) => jmap_keyword(flag),
                _ => flag.raw.clone(),
            };
            let iana = PimFlag::from_raw(raw.as_str()).iana.map(PimFlagIana::name);
            Flag { raw, iana }
        });

        let output = FlagOutput {
            op,
            flags: flags.collect(),
            count: written.count,
            queued: storage.queues(),
            errors,
        };
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Sends a raw message through the storage when it submits (JMAP, Gmail,
/// Graph, pimdir, which queues it), else through the `smtp` block.
///
/// Then files its copy where asked. Graph files every message it sends in
/// Sent Items itself, so its copy is always asked, whatever the mailbox.
pub fn message_send(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageSendCommand,
) -> Result<()> {
    let mut capabilities = vec![Capability::Submit];
    if cmd.save.is_some() {
        capabilities.insert(0, Capability::SubmitCopy);
    }
    kept(session, &capabilities, cmd.no_save, |opened| {
        opened.connect()?;
        let message = cmd.message.parse()?;
        let save = opened
            .account
            .resolve_save(cmd.save.as_deref(), cmd.no_save, true);
        let save = save.map(String::from);
        let flags = [PimFlag::from_iana(PimFlagIana::Seen)];
        let routed = route(opened, &message, &flags, save.as_deref(), true)?;
        routed.map_or(Ok(()), |output| output.print(printer))
    })
}

/// Adds a raw message to a mailbox, its alias resolved, with the flags
/// asked.
///
/// With `--send`, sends it first and files it there as `message send
/// --save` does.
pub fn message_add(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageAddCommand,
) -> Result<()> {
    kept(session, &cmd.capabilities(), false, |opened| {
        opened.connect()?;
        let message = cmd.message.parse()?;
        let flags = Vec::from_iter(cmd.flag.iter().map(PimFlag::from));
        let routed = route(opened, &message, &flags, Some(&cmd.mailbox), cmd.send)?;
        routed.map_or(Ok(()), |output| output.print(printer))
    })
}

/// Builds a message from the flags of `message compose`, `reply` or
/// `forward`, then prints, saves or sends it.
///
/// A reply or a forward reads its source first; a sent reply flags its
/// source answered, a sent forward its source forwarded.
pub fn message_compose(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageCommand,
) -> Result<()> {
    let (capabilities, no_copy) = (cmd.capabilities(), cmd.keeps_no_copy());
    kept(session, &capabilities, no_copy, |opened| {
        opened.connect()?;
        cmd.execute(printer, opened)
    })
}

/// Copies, or moves when `moved`, the messages of `ids` from the mailbox
/// `from`, the inbox when omitted, to `to`, both aliases resolved.
///
/// An id the mailbox does not hold is an item error, in the order of the
/// ids.
pub fn message_copy(
    printer: &mut impl Printer,
    session: &mut Session,
    (ids, from, to): (MessageIdsArg, Option<String>, String),
    moved: bool,
) -> Result<()> {
    let capability = match moved {
        true => Capability::MessageMove,
        false => Capability::MessageCopy,
    };
    kept(session, &[capability], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let from = resolve_mailbox_or_default(account, from.as_deref());
        let to = account.resolve_mailbox(&to).to_string();
        let ids = ids.ids();
        let done = match moved {
            true => app.run(|io| storage.message_move(io, &from, &to, &ids))?,
            false => app.run(|io| storage.message_copy(io, &from, &to, &ids))?,
        };

        let output = CopyOutput {
            moved,
            count: done.count,
            queued: storage.queues(),
            errors: sorted_errors(done.errors, &ids),
        };
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Moves the messages of `ids` of a mailbox, its alias resolved, to the
/// trash, or removes them when already there.
///
/// The trash is `mailbox.alias.trash`, else the one the backend marks.
pub fn message_delete(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageDeleteCommand,
) -> Result<()> {
    kept(session, &[Capability::MessageTrash], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let mailbox = cmd.mailbox.resolve(account);
        let ids = cmd.message_ids.ids();
        let trash = account.mailbox_alias.get("trash").map(String::as_str);
        let deleted = app.run(|io| storage.message_delete(io, &mailbox, &ids, trash))?;
        let Some(deleted) = deleted else {
            let resolution = &opened.resolution;
            let backend = match resolution.transport(Capability::MessageTrash) {
                Some(backend) => format!(" over {backend}"),
                None => String::new(),
            };
            return Err(capability::missing(format!(
                "Account `{}` cannot `{}`{backend}: no mailbox is marked as the trash; set \
                `mailbox.alias.trash`",
                resolution.account,
                Capability::MessageTrash,
            )));
        };

        let action = match deleted.deletion {
            PimDeletion::Trashed => DeleteAction::MovedToTrash,
            PimDeletion::Removed => DeleteAction::Deleted,
            PimDeletion::Flagged => DeleteAction::Flagged,
        };
        let errors = sorted_errors(deleted.errors, &ids);
        let failed = |id: &&&str| errors.iter().any(|err| err.id.as_deref() == Some(**id));
        let done = ids.iter().filter(|id| !failed(id)).map(ToString::to_string);

        let output = DeleteOutput {
            action,
            count: deleted.count,
            ids: done.collect(),
            queued: storage.queues(),
            errors,
        };
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Reads a message of a mailbox, its alias resolved, marked seen with
/// `--seen`, and prints it.
pub fn message_read(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageReadCommand,
) -> Result<()> {
    kept(session, &cmd.capabilities(), false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let mailbox = cmd.mailbox.resolve(account);
        let message = app.run(|io| storage.message_get(io, &mailbox, &cmd.id, cmd.seen))?;
        cmd.print(printer, message)
    })
}

/// Reads a message of a mailbox, its alias resolved, and lists its
/// attachments or writes them.
pub fn attachment(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: AttachmentCommand,
) -> Result<()> {
    cmd.check()?;
    kept(session, &[Capability::AttachmentList], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.run(|io| storage.open(io)).map_err(report)?;

        let (mailbox, id) = match &cmd {
            AttachmentCommand::List(cmd) => (&cmd.mailbox, &cmd.message_id),
            AttachmentCommand::Download(cmd) => (&cmd.mailbox, &cmd.message_id),
        };
        let mailbox = mailbox.resolve(account);
        let raw = app
            .run(|io| storage.message_get(io, &mailbox, id, false))?
            .raw;

        let resolution = &opened.resolution;
        match cmd {
            AttachmentCommand::List(cmd) => cmd.print(printer, resolution, mailbox, &raw),
            AttachmentCommand::Download(cmd) => {
                cmd.print(printer, account, resolution, mailbox, &raw)
            }
        }
    })
}

/// Reads the auto-reply, or changes it then reads it, over the first
/// configured backend `--backend` allows that keeps one.
///
/// Whatever backend stores the mail: refused before anything opens, then
/// kept by the session for the commands after it, dropped once one fails;
/// over JMAP the session of the `jmap` commands, as v3 shared its client.
pub fn vacation(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: VacationCommand,
) -> Result<()> {
    let account = session.account;
    let (_, name, account_config) = resolve_account(account.config_paths, account.name)?;
    let resolution = Resolution::of(&name, &account_config, account.backend);
    let capabilities = [Capability::Vacation];
    resolution.require(&capabilities)?;

    #[cfg(feature = "jmap")]
    if resolution.features == Some(Backend::Jmap) {
        let slot = &mut session.jmap;
        return account.run(
            printer,
            slot,
            jmap_account_open,
            |printer, _, (jmap, app)| {
                vacation_print(printer, cmd, |patch| {
                    app.run(|io| async move {
                        match patch {
                            None => jmap.vacation_get(io).await.map_err(report),
                            Some(patch) => jmap.vacation_set(io, patch).await.map_err(report),
                        }
                    })
                })
            },
        );
    }

    let opened = match &mut session.vacation {
        Some(opened) => opened,
        slot => slot.insert(open(account, &capabilities, false)?),
    };
    let (app, name) = (&mut opened.app, opened.name.as_str());
    let storage = stored(&mut opened.storage)?;
    let result = vacation_print(printer, cmd, |patch| {
        app.run(|io| storage.vacation(io, name, patch))
    });

    if result.is_err() {
        session.vacation = None;
    }

    result
}

/// Prints the auto-reply `vacation` reads, or changes with the patch of a
/// `set` then reads.
fn vacation_print(
    printer: &mut impl Printer,
    cmd: VacationCommand,
    vacation: impl FnOnce(Option<PimVacationPatch>) -> Result<PimVacation>,
) -> Result<()> {
    match cmd {
        VacationCommand::Get(_) => {
            let vacation = vacation(None)?.into();
            printer.out(VacationGetOutput { vacation })
        }
        VacationCommand::Set(cmd) => {
            let vacation = vacation(Some(cmd.patch()))?.into();
            printer.out(VacationSetOutput { vacation })
        }
    }
}

/// Saves `message` with `flags` in `save`, its alias resolved, sends it,
/// or both, as v3's handler did: the receipt, `None` with neither.
///
/// The send goes first, a sender filing every copy itself (Graph) keeps
/// its own whatever is asked, a copy failing after the send is an item
/// error.
fn route(
    opened: &mut Opened,
    message: &[u8],
    flags: &[PimFlag],
    save: Option<&str>,
    send: bool,
) -> Result<Option<MessageRouteOutput>> {
    let mut mailbox = save.map(|mailbox| opened.account.resolve_mailbox(mailbox).to_string());
    if send && opened.resolution.sender == Some(Backend::Msgraph) {
        mailbox.get_or_insert_with(|| String::from("sent"));
    } else if mailbox.is_some() {
        opened.resolution.require(&[Capability::MessageAdd])?;
    }

    let outcome = match mailbox.as_deref() {
        None if !send => MessageOutcome::Stdout,
        Some(mailbox) if !send => {
            let storage = stored(&mut opened.storage)?;
            let added = opened
                .app
                .run(|io| storage.message_add(io, mailbox, message, flags));
            MessageOutcome::Saved {
                id: added?,
                sent: false,
            }
        }
        mailbox => match deliver(opened, mailbox, message, flags)? {
            Some(Ok(id)) => MessageOutcome::Saved { id, sent: true },
            Some(Err(err)) => {
                let mailbox = mailbox.unwrap_or_default();
                let text = format!("Message sent, but saving a copy to {mailbox} failed");
                MessageOutcome::Unsaved(err.context(text))
            }
            None => MessageOutcome::Sent,
        },
    };

    let queued = opened.storage.as_ref().is_some_and(Storage::queues);
    Ok(MessageRouteOutput::new(outcome, queued))
}

/// Sends `message` through the sender, then files its copy in `mailbox`
/// with `flags` when given: the filing, `None` when no copy is asked.
///
/// A storage queuing its sends (pimdir) is told the mailbox first.
fn deliver(
    opened: &mut Opened,
    mailbox: Option<&str>,
    message: &[u8],
    flags: &[PimFlag],
) -> Result<Option<Result<Option<String>>>> {
    let sent = opened.account.mailbox_alias.get("sent");
    let outbox = mailbox.or(sent.map(String::as_str));
    let copy = mailbox.is_some();
    if let Some(storage) = &mut opened.storage {
        storage.queue(outbox, copy);
    }

    #[cfg(feature = "smtp")]
    let smtp = opened.smtp.clone();
    #[cfg(feature = "smtp")]
    let smtp = smtp.filter(|_| opened.resolution.sender == Some(Backend::Smtp));
    #[cfg(feature = "smtp")]
    let mut smtp = match smtp {
        Some(config) => {
            let (smtp, view) = smtp_backend(config, &mut opened.resolver, &opened.memo)?;
            let profile = smtp_profile(view)?;
            if let Err(NetProfileAddError::Exists(_)) =
                opened.app.modules.net.profile_add(net::SMTP, profile)
            {
                debug!("keep the SMTP profile an earlier send added");
            }
            let limit = opened.limit.max(2 * SMTP_MAX_REPLY_LEN);
            opened.app.buffers = ReadBuffers::new(BUFFER_SIZE, limit);
            Some(smtp)
        }
        None => None,
    };

    let storage = opened.storage.as_mut();
    opened.app.run(|io| {
        send(
            io,
            #[cfg(feature = "smtp")]
            smtp.as_mut(),
            storage,
            mailbox,
            message,
            flags,
        )
    })
}

/// Submits `message` through `smtp` when given, else through the storage
/// when it submits (JMAP, Gmail, Graph, pimdir).
///
/// Then files its copy in `mailbox` with `flags`: the filing, `None` when
/// no copy is asked, a failure never failing the send.
async fn send(
    io: Io<AppVocab>,
    #[cfg(feature = "smtp")] smtp: Option<&mut SmtpPimBackend>,
    mut storage: Option<&mut Storage>,
    mailbox: Option<&str>,
    message: &[u8],
    flags: &[PimFlag],
) -> Result<Option<Result<Option<String>>>> {
    #[cfg(feature = "smtp")]
    let submitted = match smtp {
        Some(smtp) => {
            smtp.submit(io, message).await.map_err(report)?;
            true
        }
        None => false,
    };
    #[cfg(not(feature = "smtp"))]
    let submitted = false;

    if !submitted {
        match &mut storage {
            #[cfg(feature = "jmap")]
            Some(Storage::Jmap(jmap)) => jmap.submit(io, message).await.map_err(report)?,
            #[cfg(feature = "gmail")]
            Some(Storage::Gmail(gmail)) => gmail.submit(io, message).await.map_err(report)?,
            #[cfg(feature = "msgraph")]
            Some(Storage::Msgraph(msgraph)) => msgraph.submit(io, message).await.map_err(report)?,
            #[cfg(feature = "pimdir")]
            Some(Storage::Pimdir(pimdir)) => pimdir.submit(io, message).await?,
            _ => {
                let text = "No send-capable backend (JMAP/Gmail/Graph/pimdir) or SMTP is \
                    configured for this account";
                return Err(anyhow!(text));
            }
        }
    }

    match storage.zip(mailbox) {
        #[cfg(feature = "imap")]
        Some((Storage::Imap(imap), mailbox)) => {
            let filed = imap.message_file(io, mailbox, message, flags).await;
            Ok(Some(filed.map_err(report)))
        }
        #[allow(unreachable_patterns)]
        Some((storage, mailbox)) => {
            Ok(Some(storage.message_add(io, mailbox, message, flags).await))
        }
        None => Ok(None),
    }
}

/// Resolves the account the session names, then builds its storage, or
/// for the auto-reply the backend keeping it.
///
/// Refuses first the first of `capabilities` it does not serve (and
/// `--no-save` when `no_copy` and its sender keeps a copy anyway). The
/// secrets are resolved ahead, the configuration converted by hand.
fn open(session: SessionAccount, capabilities: &[Capability], no_copy: bool) -> Result<Opened> {
    let (config, name, mut account_config) = resolve_account(session.config_paths, session.name)?;
    let resolution = Resolution::of(&name, &account_config, session.backend);

    if resolution.storage.is_none() && resolution.sender.is_none() {
        let compiled = Backend::COMPILED.iter().copied();
        let supported = Vec::from_iter(compiled.filter(|b| *b != Backend::Sieve));
        return Err(account_config.no_backend_error(&name, session.backend, &supported));
    }

    resolution.require(capabilities)?;
    if no_copy {
        resolution.require_no_copy()?;
    }

    let logins = logins(&account_config);
    #[cfg(network)]
    let (resolver, memo) = (SecretResolver::new(), Arc::<PimSecretMemo>::default());
    #[cfg(any(
        feature = "imap",
        feature = "jmap",
        feature = "gmail",
        feature = "msgraph"
    ))]
    let mut resolver = resolver;
    #[cfg(feature = "smtp")]
    let smtp = account_config.smtp.take();

    let backend = match capabilities {
        [Capability::Vacation] => resolution.features,
        _ => resolution.storage,
    };
    let (storage, mut app, limit) = match backend {
        #[cfg(feature = "maildir")]
        Some(Backend::Maildir) => {
            let config = account_config.maildir.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `maildir`"))?;
            let maildir = Storage::Maildir(maildir_backend(config));
            (Some(maildir), App::local(), BUFFER_SIZE)
        }
        #[cfg(feature = "jmap")]
        Some(Backend::Jmap) => {
            let config = account_config.jmap.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `jmap`"))?;
            let (jmap, app) = jmap_backend(config, &mut resolver, &memo)?;
            let limit = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;
            (Some(Storage::Jmap(Box::new(jmap))), app, limit)
        }
        #[cfg(feature = "imap")]
        Some(Backend::Imap) => {
            let config = account_config.imap.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `imap`"))?;
            let (imap, app) = imap_backend(config, &mut resolver, &memo)?;
            (Some(Storage::Imap(imap)), app, 2 * IMAP_MAX_MESSAGE_LEN)
        }
        #[cfg(feature = "gmail")]
        Some(Backend::Gmail) => {
            let config = account_config.gmail.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `gmail`"))?;
            let (gmail, app) = gmail_backend(config, &mut resolver, &memo)?;
            let limit = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;
            (Some(Storage::Gmail(Box::new(gmail))), app, limit)
        }
        #[cfg(feature = "mbox")]
        Some(Backend::Mbox) => {
            let config = account_config.mbox.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `mbox`"))?;
            let mbox = Storage::Mbox(mbox_backend(config));
            (Some(mbox), App::local(), BUFFER_SIZE)
        }
        #[cfg(feature = "pimdir")]
        Some(Backend::Pimdir) => {
            let config = account_config.pimdir.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `pimdir`"))?;
            let pimdir = PimdirPimBackend {
                client: PimdirClient::new(config)?,
                outbox: None,
                copy: false,
                carried: false,
            };
            (
                Some(Storage::Pimdir(Box::new(pimdir))),
                App::local(),
                BUFFER_SIZE,
            )
        }
        #[cfg(feature = "msgraph")]
        Some(Backend::Msgraph) => {
            let config = account_config.msgraph.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `msgraph`"))?;
            let (msgraph, app) = msgraph_backend(config, &mut resolver, &memo)?;
            let limit = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;
            (Some(Storage::Msgraph(Box::new(msgraph))), app, limit)
        }
        _ => (None, App::local(), BUFFER_SIZE),
    };

    app.buffers = ReadBuffers::new(BUFFER_SIZE, limit);
    let account = Account {
        logins,
        ..Account::from(config).merge(Account::from(account_config))
    };

    Ok(Opened {
        name,
        account,
        resolution,
        storage,
        #[cfg(feature = "smtp")]
        smtp,
        app,
        #[cfg(feature = "smtp")]
        limit,
        #[cfg(feature = "smtp")]
        resolver,
        #[cfg(feature = "smtp")]
        memo,
    })
}

/// The addresses the account logs in as, each once: the IMAP and SMTP SASL
/// user names holding an `@` (for PLAIN the acted-as identity too).
fn logins(account_config: &AccountConfig) -> Vec<String> {
    let blocks = [
        account_config.imap.as_ref().and_then(|c| c.sasl.as_ref()),
        account_config.smtp.as_ref().and_then(|c| c.sasl.as_ref()),
    ];
    let mut logins: Vec<String> = Vec::new();

    for sasl in blocks.into_iter().flatten() {
        let names = match sasl {
            SaslConfig::Anonymous(_) => vec![],
            SaslConfig::Login(config) => vec![Some(&config.username)],
            SaslConfig::Plain(config) => vec![Some(&config.authcid), config.authzid.as_ref()],
            SaslConfig::Oauthbearer(config) => vec![Some(&config.username)],
            SaslConfig::Xoauth2(config) => vec![Some(&config.username)],
            SaslConfig::ScramSha256(config) => vec![Some(&config.username)],
        };
        for name in names.into_iter().flatten() {
            if name.contains('@') && !logins.contains(name) {
                logins.push(name.clone());
            }
        }
    }

    logins
}

/// The storage of an account the resolver gave one, which it refused
/// otherwise.
fn stored(storage: &mut Option<Storage>) -> Result<&mut Storage> {
    let text = "No storage backend is configured for this account";
    storage.as_mut().ok_or_else(|| anyhow!(text))
}

#[cfg(feature = "maildir")]
impl From<MaildirKeywordHeaderConfig> for KeywordHeader {
    fn from(header: MaildirKeywordHeaderConfig) -> Self {
        match header {
            MaildirKeywordHeaderConfig::XKeywords => Self::XKeywords,
            MaildirKeywordHeaderConfig::XLabel => Self::XLabel,
        }
    }
}

/// The binding of a `maildir` block, for the unified and the raw commands,
/// the store taking the platform's info separator as io-maildir's session.
#[cfg(feature = "maildir")]
pub fn maildir_backend(config: MaildirConfig) -> MaildirPimBackend {
    let MaildirSession {
        mut store,
        mut options,
    } = MaildirSession::new(config.root.as_path());
    store.maildirpp = config.layout == MaildirLayoutConfig::MaildirPlusPlus;
    options.dovecot_keywords = config.keywords.dovecot;
    options.keywords_header = config.keywords.header.map(Into::into);
    MaildirPimBackend { store, options }
}

#[cfg(feature = "mbox")]
impl From<MboxFormatConfig> for MboxFormat {
    fn from(format: MboxFormatConfig) -> Self {
        match format {
            MboxFormatConfig::Mboxo => Self::MboxO,
            MboxFormatConfig::Mboxrd => Self::MboxRd,
            MboxFormatConfig::Mboxcl => Self::MboxCl,
            MboxFormatConfig::Mboxcl2 => Self::MboxCl2,
        }
    }
}

/// The binding of an `mbox` block, for the unified and the raw commands:
/// its spool, format and locks, an absolute path taken but under MCP.
///
/// A rewrite's temporary file goes beside the mbox, or in the system's
/// directory where that cannot be written to: without the fallback a
/// spool the user cannot write beside could not be rewritten at all.
#[cfg(feature = "mbox")]
pub fn mbox_backend(config: MboxConfig) -> MboxPimBackend {
    let mut session = MboxSession::new(config.root.as_path());
    session.store.inbox = config.inbox.as_deref().map(Into::into);
    session.store.thunderbird = config.thunderbird;
    session.format = config.format.into();
    session.scanner.content_length = session.format.has_content_length();
    session.lock = MboxLockOptions {
        skip_dotlock: !config.lock.dotlock,
        skip_fcntl: !config.lock.fcntl,
        timeout_secs: config.lock.timeout,
        stale_secs: None,
    };
    session.temp_fallback_dir = Some(MboxFsPath::from(env::temp_dir()));
    let absolute = !mcp::paths_closed();
    MboxPimBackend { session, absolute }
}

/// The library configuration of an `imap` block, with the App on its
/// network settings.
///
/// The SASL secret and the proxy password are resolved up front in the
/// account's `resolver`, none over a unix socket.
#[cfg(feature = "imap")]
fn imap_backend(
    config: ImapConfig,
    resolver: &mut SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<(ImapPimBackend, App<'static>)> {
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

    let auto_id = resolve_auto_id_params(&config.id)?;
    let sasl = sasl.map(|sasl| pim_sasl(sasl, resolver, memo));
    let config = ImapPimConfig {
        sasl: sasl.transpose()?,
        transport: ImapSessionTransport::from_url(&server)?,
        session: ImapSessionOpenOptions {
            starttls: config.starttls,
            auto_id,
            sasl_ir: config.sasl_ir,
            alpn: config.alpn,
            ..Default::default()
        },
        sort_fallback: config.sort.fallback,
    };

    let session = None;
    Ok((ImapPimBackend { config, session }, App::open(view)))
}

/// Opens the session of an `imap` block through its binding, for the raw
/// `imap` commands and `account check`, its secrets resolved in `resolver`.
#[cfg(feature = "imap")]
pub fn imap_open(
    config: ImapConfig,
    resolver: &mut SecretResolver,
) -> Result<(ImapPimBackend, App<'static>)> {
    let (mut imap, mut app) = imap_backend(config, resolver, &Arc::default())?;
    app.buffers = ReadBuffers::new(BUFFER_SIZE, 2 * IMAP_MAX_MESSAGE_LEN);
    app.run(|io| imap.session(io)).map_err(report)?;
    Ok((imap, app))
}

/// Parses an IMAP server string into a URL: a full `imap://` or `imaps://`
/// URL, a bare authority or host taking `imaps://`, or a `unix://` socket.
#[cfg(feature = "imap")]
pub fn parse_imap_server(server: &str) -> Result<Url> {
    parse_server(server, "imaps", &["imap", "imaps", "unix"])
}

/// Opens the session of an `smtp` block through its binding, for the raw
/// `smtp` commands and `account check`, its secrets resolved in `resolver`.
#[cfg(feature = "smtp")]
pub fn smtp_open(
    config: SmtpConfig,
    resolver: &mut SecretResolver,
) -> Result<(App<'static>, SmtpSession, SmtpSessionOpenData)> {
    let (smtp, view) = smtp_backend(config, resolver, &Arc::default())?;
    let mut app = App::open(view);
    app.buffers = ReadBuffers::new(BUFFER_SIZE, 2 * SMTP_MAX_REPLY_LEN);
    let (session, data) = app.run(|io| smtp.session(io)).map_err(report)?;
    Ok((app, session, data))
}

/// Parses an SMTP server string into a URL.
///
/// A full `smtp://` or `smtps://` URL, a bare authority or host taking
/// `smtps://`, or a `unix://` socket for a local proxy such as sirup.
#[cfg(feature = "smtp")]
pub fn parse_smtp_server(server: &str) -> Result<Url> {
    parse_server(server, "smtps", &["smtp", "smtps", "unix"])
}

/// The library configuration of an `smtp` block, greeting as 127.0.0.1,
/// with the network settings of its [`net::SMTP`] profile.
///
/// Its secrets are resolved in the account's `resolver`, a command the
/// storage ran not run again, none over a unix socket.
#[cfg(feature = "smtp")]
fn smtp_backend(
    config: SmtpConfig,
    resolver: &mut SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<(SmtpPimBackend, NetView)> {
    let server = parse_smtp_server(&config.server)?;
    let sasl = config.sasl.as_ref().filter(|_| server.scheme() != "unix");
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    let secrets = sasl.and_then(SaslConfig::secret);
    secret::resolve(resolver, secrets.into_iter().chain(password))?;

    let backend = NetBackend {
        profile: net::SMTP,
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], resolver)?;

    let sasl = config.sasl.filter(|_| server.scheme() != "unix");
    let backend = SmtpPimBackend {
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
    Ok((backend, view))
}

/// The [`net::SMTP`] profile of `view`, holding the view's deadlines it
/// sets none of, for the App of another session to add at the send.
#[cfg(feature = "smtp")]
fn smtp_profile(mut view: NetView) -> Result<NetProfileView> {
    let mut profile = view
        .profiles
        .remove(&net::SMTP)
        .ok_or_else(|| anyhow!("The SMTP network profile is missing"))?;

    profile.connect_timeout = profile.connect_timeout.or(view.connect_timeout);
    profile.read_timeout = profile.read_timeout.or(view.read_timeout);
    profile.write_timeout = profile.write_timeout.or(view.write_timeout);

    Ok(profile)
}

/// The library configuration of a `jmap` block, with the App on its
/// network settings.
///
/// Its secret and the proxy password are resolved up front in the
/// account's `resolver`.
#[cfg(feature = "jmap")]
fn jmap_backend(
    config: JmapConfig,
    resolver: &mut SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<(JmapPimBackend, App<'static>)> {
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    let (JmapAuthConfig::Header(token)
    | JmapAuthConfig::Bearer { token }
    | JmapAuthConfig::Basic {
        password: token, ..
    }) = &config.auth;
    secret::resolve(resolver, iter::once(token).chain(password))?;

    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], resolver)?;

    let auth = match config.auth {
        JmapAuthConfig::Header(token) => JmapPimAuth::Header(pim_secret(token, resolver, memo)?),
        JmapAuthConfig::Bearer { token } => JmapPimAuth::Bearer(pim_secret(token, resolver, memo)?),
        JmapAuthConfig::Basic { username, password } => JmapPimAuth::Basic {
            username,
            password: pim_secret(password, resolver, memo)?,
        },
    };

    let config = JmapPimConfig {
        server: parse_jmap_server(&config.server)?,
        alpn: config.alpn,
        auth,
        identity_id: config.identity_id,
        drafts_mailbox_id: config.drafts_mailbox_id,
        sent_mailbox_id: config.sent_mailbox_id,
    };
    let session = None;
    Ok((JmapPimBackend { config, session }, App::open(view)))
}

/// Reads the session of a `jmap` block through its binding, for the raw
/// `jmap` commands and `account check`, its secrets resolved in `resolver`.
#[cfg(feature = "jmap")]
pub fn jmap_open(
    config: JmapConfig,
    resolver: &mut SecretResolver,
) -> Result<(JmapPimBackend, App<'static>)> {
    let (mut jmap, mut app) = jmap_backend(config, resolver, &Arc::default())?;
    app.buffers = ReadBuffers::new(BUFFER_SIZE, 16 * HTTP_DEFAULT_MAX_HEADERS_LEN);
    app.run(|io| jmap.session(io)).map_err(report)?;
    Ok((jmap, app))
}

/// Parses the JMAP `server` field into a URL, a bare host taking
/// `https://`, any scheme but `http` and `https` refused.
#[cfg(feature = "jmap")]
pub fn parse_jmap_server(server: &str) -> Result<Url> {
    parse_server(server, "https", &["http", "https"])
}

/// The library configuration of a `gmail` block, with the App on its
/// network settings.
///
/// Its token and the proxy password are resolved up front in the
/// account's `resolver`.
#[cfg(feature = "gmail")]
fn gmail_backend(
    config: GmailConfig,
    resolver: &mut SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<(GmailPimBackend, App<'static>)> {
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    secret::resolve(resolver, [&config.auth.token].into_iter().chain(password))?;

    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], resolver)?;

    let config = GmailPimConfig {
        token: pim_secret(config.auth.token, resolver, memo)?,
        user_id: config.user_id,
        alpn: config.alpn,
    };
    let (session, sent) = (None, None);
    Ok((
        GmailPimBackend {
            config,
            session,
            sent,
        },
        App::open(view),
    ))
}

/// The library configuration of an `msgraph` block, with the App on its
/// network settings.
///
/// Its token and the proxy password are resolved up front in the
/// account's `resolver`.
#[cfg(feature = "msgraph")]
fn msgraph_backend(
    config: MsgraphConfig,
    resolver: &mut SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<(MsgraphPimBackend, App<'static>)> {
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    secret::resolve(resolver, [&config.auth.token].into_iter().chain(password))?;

    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], resolver)?;

    let config = MsgraphPimConfig {
        token: pim_secret(config.auth.token, resolver, memo)?,
        user_id: config.user_id,
        alpn: config.alpn,
    };
    let (session, sent) = (None, None);
    Ok((
        MsgraphPimBackend {
            config,
            session,
            sent,
        },
        App::open(view),
    ))
}

/// The contract's view of a secret, the value of a command, resolved,
/// kept in the account's memo.
#[cfg(network)]
fn pim_secret(
    secret: Secret,
    resolver: &SecretResolver,
    memo: &Arc<PimSecretMemo>,
) -> Result<PimSecret> {
    Ok(match &secret {
        Secret::Raw(raw) => PimSecret::Raw(raw.clone()),
        Secret::Command(command) => {
            let value = secret::get(resolver, &secret)?;
            let memo = memo.clone();
            let mut values = memo
                .lock()
                .map_err(|_| anyhow!("The secret memo is poisoned"))?;
            values.insert(command.argv(), value);
            drop(values);
            let argv = command.argv();
            PimSecret::Command { argv, memo }
        }
    })
}

/// The contract's view of a `sasl` block, its secret as [`pim_secret`]
/// gives it.
#[cfg(any(feature = "imap", feature = "smtp"))]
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

/// Himalaya's item errors of the contract's, in the order of `ids`, an
/// error naming none of them last.
fn sorted_errors(errors: Vec<(Option<String>, PimError)>, ids: &[&str]) -> Vec<ItemError> {
    let errors = item_errors(errors);
    Outcome { value: (), errors }.sorted_by(ids).errors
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
        PimErrorCode::MailboxDuplicate => Some(ErrorCode::MailboxDuplicate),
        PimErrorCode::MessageNotFound => Some(ErrorCode::MessageNotFound),
        PimErrorCode::Busy => Some(ErrorCode::StoreBusy),
        PimErrorCode::Unsupported => Some(ErrorCode::CapabilityMissing),
        PimErrorCode::SearchUnsupported => Some(ErrorCode::SearchUnsupported),
        PimErrorCode::Secret
        | PimErrorCode::Session
        | PimErrorCode::Backend
        | PimErrorCode::MessageInvalid => None,
    }
}

/// A failure as Himalaya reports it: the text, then each source, under
/// its code.
pub fn report(err: PimError) -> anyhow::Error {
    let code = code(err.code);
    let mut chain = iter::once(err.text).chain(err.sources).rev();
    let innermost = anyhow!(chain.next().unwrap_or_default());
    let err = chain.fold(innermost, |err, text| err.context(text));
    with_code(err, move |_| code)
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use io_pim::mail::{
        envelope::{PimAddress, PimEnvelope, PimEnvelopes},
        flag::{PimFlag, PimFlagIana},
    };
    use pimalaya_config::toml::TomlConfig;

    use super::{EnvelopeListOutput, Rows};
    use crate::{
        config::Config,
        error::{ErrorCode, ItemError},
    };

    /// The listing of `envelopes` of `INBOX` in the `work` IMAP account,
    /// page `page` of `size`, a page following when `more`.
    fn listed(
        (page, size): (u32, u32),
        envelopes: Vec<PimEnvelope>,
        more: bool,
        recipient: bool,
    ) -> EnvelopeListOutput {
        let rows = Rows {
            datetime_fmt: "%F %R",
            local_tz: false,
            recipient,
        };
        let listing = PimEnvelopes {
            envelopes,
            more,
            ..Default::default()
        };
        let (account, mailbox) = (String::from("work"), String::from("INBOX"));
        let page = (page, Some(size));
        EnvelopeListOutput::new(account, Some("imap"), mailbox, page, rows, listing)
    }

    fn envelope(id: &str, flags: &[PimFlagIana], from: PimAddress, subject: &str) -> PimEnvelope {
        PimEnvelope {
            id: String::from(id),
            flags: flags.iter().copied().map(PimFlag::from_iana).collect(),
            subject: Some(String::from(subject)),
            from: vec![from],
            date: DateTime::parse_from_rfc3339("2026-11-11T10:00:00+01:00").ok(),
            size: Some(2048),
            ..Default::default()
        }
    }

    fn address(name: Option<&str>, email: &str) -> PimAddress {
        PimAddress {
            name: name.map(String::from),
            email: String::from(email),
        }
    }

    fn alice() -> PimAddress {
        address(Some("Alice"), "alice@example.org")
    }

    /// One aligned line per envelope (id, flags, date, sender, subject, `-`
    /// when empty) under the account, the mailbox and the page.
    #[test]
    fn an_envelope_prints_on_one_line() {
        let mut unread = envelope("42", &[PimFlagIana::Flagged], alice(), "Lunch on Friday?");
        unread.has_attachment = Some(true);

        let bob = address(None, "bob@example.org");
        let flags = [PimFlagIana::Seen, PimFlagIana::Answered];
        let mut answered = envelope("41", &flags, bob, "Re: the report");
        answered.has_attachment = Some(false);

        let carol = address(Some("Carol"), "carol@example.org");
        let mut seen = envelope("40", &[PimFlagIana::Seen], carol, "");
        seen.date = None;

        let envelopes = listed((1, 25), vec![unread, answered, seen], false, false);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     1, envelopes 1 to 3, the last

42  * !@  2026-11-11 10:00  Alice            Lunch on Friday?
41   R    2026-11-11 10:00  bob@example.org  Re: the report
40        -                 Carol            -
";
        assert_eq!(envelopes.to_string(), expected);
    }

    /// The header names the envelopes the page holds, then the flag
    /// reaching the next page while one follows, its values in one column.
    #[test]
    fn the_header_tells_where_the_page_stands() {
        let seen = [PimFlagIana::Seen];
        let page = vec![
            envelope("4", &seen, alice(), "Hi"),
            envelope("3", &seen, alice(), "Re: Hi"),
        ];
        let envelopes = listed((2, 2), page, true, false);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     2, envelopes 3 to 4

4        2026-11-11 10:00  Alice  Hi
3        2026-11-11 10:00  Alice  Re: Hi

Next page: --page 3
";
        assert_eq!(envelopes.to_string(), expected);

        let page = vec![envelope("4", &seen, alice(), "Hi")];
        let envelopes = listed((3, 2), page, false, false);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     3, envelope 5, the last

4        2026-11-11 10:00  Alice  Hi
";
        assert_eq!(envelopes.to_string(), expected);

        let envelopes = listed((4, 2), Vec::new(), false, false);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     4, empty
";
        assert_eq!(envelopes.to_string(), expected);
    }

    /// Each envelope the page could not list prints an aligned `Error:` line
    /// after the items and a blank line, `-` for an absent id or code.
    #[test]
    fn an_item_error_prints_after_the_items() {
        let page = vec![envelope("4", &[PimFlagIana::Seen], alice(), "Hi")];
        let mut envelopes = listed((1, 2), page, true, false);
        envelopes.errors = vec![
            ItemError {
                id: None,
                code: Some(ErrorCode::MessageUnreadable),
                error: String::from("Cannot decode a line of the FETCH response"),
                sources: Vec::new(),
            },
            ItemError {
                id: Some(String::from("3")),
                code: None,
                error: String::from("Gone"),
                sources: Vec::new(),
            },
        ];

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     1, envelope 1

4        2026-11-11 10:00  Alice  Hi

Next page: --page 2

Error:  -  message-unreadable  Cannot decode a line of the FETCH response
Error:  3  -                   Gone
";
        assert_eq!(envelopes.to_string(), expected);

        let json = serde_json::to_value(&envelopes).unwrap();
        assert_eq!(json["errors"][0]["id"], serde_json::Value::Null);
        assert_eq!(json["errors"][0]["code"], "message-unreadable");
    }

    /// A search names its query under the mailbox.
    #[test]
    fn a_search_names_its_query() {
        let mut envelopes = listed((1, 25), Vec::new(), false, false);
        envelopes.query = Some(String::from("from alice order by date asc"));

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Query:    from alice order by date asc
Page:     1, empty
";
        assert_eq!(envelopes.to_string(), expected);
    }

    /// Under `--recipient`, the addresses read as recipients, and an
    /// envelope without any prints none.
    #[test]
    fn recipients_print_after_to() {
        let me = || address(None, "me@example.org");
        let mut sent = envelope("2", &[PimFlagIana::Seen], me(), "Hi");
        sent.to = vec![address(Some("Bob"), "bob@example.org")];
        let mut draft = envelope("1", &[PimFlagIana::Seen], me(), "Notes");
        draft.date = None;

        let envelopes = listed((1, 25), vec![sent, draft], false, true);

        let expected = "\
Account:  work (imap)
Mailbox:  INBOX
Page:     1, envelopes 1 to 2, the last

2        2026-11-11 10:00  to Bob  Hi
1        -                 -       Notes
";
        assert_eq!(envelopes.to_string(), expected);
    }

    #[test]
    fn control_characters_from_the_sender_are_not_printed() {
        let envelope = PimEnvelope {
            id: String::from("1"),
            subject: Some(String::from("Hi\x1b]52;c;ZWNobyBoaQ==\x07\x1b[2J")),
            from: vec![address(Some("Eve\x1b[8m"), "eve@example.org")],
            ..Default::default()
        };

        let output = listed((1, 25), vec![envelope], false, false).to_string();

        assert!(!output.contains('\x1b'), "{output:?}");
        assert!(!output.contains('\x07'), "{output:?}");
        assert!(output.contains("Hi"), "{output:?}");
    }

    /// An account's logins are its IMAP and SMTP SASL user names reading
    /// as addresses, each once.
    #[test]
    fn the_logins_are_the_sasl_names_holding_an_address() {
        let toml = "[accounts.icloud]\n\
                    imap.server = \"imap.example.org\"\n\
                    imap.sasl.plain.username = \"me@example.org\"\n\
                    imap.sasl.plain.password.raw = \"x\"\n\
                    imap.sasl.plain.authzid = \"shared@example.org\"\n\
                    smtp.server = \"smtp.example.org\"\n\
                    smtp.sasl.login.username = \"me@example.org\"\n\
                    smtp.sasl.login.password.raw = \"x\"\n\
                    [accounts.local]\n\
                    imap.server = \"imap.example.org\"\n\
                    imap.sasl.login.username = \"me\"\n\
                    imap.sasl.login.password.raw = \"x\"\n";

        let mut config: Config = toml::from_str(toml).unwrap();
        let (_, icloud) = config.take_account(Some("icloud")).unwrap();
        assert_eq!(
            super::logins(&icloud),
            ["me@example.org", "shared@example.org"]
        );
        let (_, local) = config.take_account(Some("local")).unwrap();
        assert!(super::logins(&local).is_empty());
    }

    #[cfg(feature = "jmap")]
    #[test]
    fn a_non_ascii_jmap_host_is_refused() {
        use super::parse_jmap_server;

        assert!(parse_jmap_server("https://b\u{fc}cher.example/jmap").is_err());
        assert!(parse_jmap_server("b\u{fc}cher.example").is_err());

        let url = parse_jmap_server("https://xn--bcher-kva.example/jmap").unwrap();
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
        let url = parse_jmap_server("xn--bcher-kva.example").unwrap();
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
    }

    /// Blob downloads on a foreign authority over the raw commands' session
    /// run the credential command once, with the session, on one connection.
    #[cfg(feature = "jmap")]
    #[test]
    fn blob_downloads_reuse_the_credential_and_the_connection() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
            thread,
        };

        use io_jmap::client::JmapRun;
        use pimalaya_config::secret::SecretResolver;
        use serde_json::json;

        use crate::config::jmap::JmapConfig;

        fn answer(listener: TcpListener, body: String, accepted: Arc<AtomicUsize>) {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                accepted.fetch_add(1, Ordering::SeqCst);
                let body = body.clone();
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut out = stream;
                    let mut line = String::new();
                    while reader.read_line(&mut line).unwrap_or(0) > 0 {
                        if line == "\r\n" {
                            let len = body.len();
                            let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json";
                            write!(out, "{head}\r\nContent-Length: {len}\r\n\r\n{body}").unwrap();
                        }
                        line.clear();
                    }
                });
            }
        }

        let api = TcpListener::bind("127.0.0.1:0").unwrap();
        let blobs = TcpListener::bind("127.0.0.1:0").unwrap();
        let api_url = format!("http://{}", api.local_addr().unwrap());
        let blob_url = format!("http://{}", blobs.local_addr().unwrap());
        let session = json!({
            "username": "user",
            "accounts": {},
            "primaryAccounts": { "urn:ietf:params:jmap:mail": "A" },
            "capabilities": { "urn:ietf:params:jmap:core": {}, "urn:ietf:params:jmap:mail": {} },
            "apiUrl": format!("{api_url}/api"),
            "downloadUrl": format!("{blob_url}/download/{{accountId}}/{{blobId}}"),
            "uploadUrl": format!("{api_url}/upload/{{accountId}}"),
            "eventSourceUrl": format!("{api_url}/events"),
            "state": "s",
        });
        let downloads = Arc::new(AtomicUsize::new(0));
        let accepted = downloads.clone();
        thread::spawn(move || answer(api, session.to_string(), Arc::default()));
        thread::spawn(move || answer(blobs, String::from("blob"), accepted));

        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs");
        let command = format!("echo run >> '{}'; echo token", runs.display());
        let config = format!("server = \"{api_url}/session\"\nauth.header.command = {command:?}\n");
        let config: JmapConfig = toml::from_str(&config).unwrap();

        let (mut jmap, mut app) = super::jmap_open(config, &mut SecretResolver::new()).unwrap();
        let state = jmap.session.as_mut().unwrap();
        for blob in ["B1", "B2"] {
            let url = url::Url::parse(&format!("{blob_url}/download/A/{blob}")).unwrap();
            let blob = app.jmap_blob_download(state, &url).unwrap();
            assert_eq!(blob, b"blob");
        }

        let runs = std::fs::read_to_string(runs).unwrap();
        assert_eq!(runs.lines().count(), 1, "{runs}");
        assert_eq!(downloads.load(Ordering::SeqCst), 1);
    }
}
