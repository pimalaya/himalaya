//! # pimdir PIM
//!
//! pimdir as a backend of io-pim's contract: [`PimdirPimBackend`] lists
//! the mail collections and the envelopes of one, searches them over the
//! store's own search and reads a message, and declares what it serves.
//! The raw `pimdir` commands run on it too.
//!
//! Himalaya's errors ride whole inside the contract's ([`PimdirFailure`]).
//!
//! It queues for the store's owner the creation, renaming and deletion of
//! a collection and a message to send, and stages a message to add, the
//! flags of messages and their copy, move and deletion.
//!
//! The store belongs to the sync engine. Reads take the lockless reader
//! role, so a sync in flight neither blocks Himalaya nor is blocked by
//! it, and writes take the shared lock for one enqueue.
//!
//! The reader overlays the queue, so an action this process staged shows
//! on the next read rather than wait for the owner to apply it.

use std::{error::Error, fmt, mem, path::PathBuf, sync::Arc};

use anyhow::{Context, Result};
use io_free::io::Io;
use io_pim::{
    capability::{
        PimCapabilities, PimCapability as C, PimSearchOption as O,
        PimSupport::{self, Full, None as Not},
    },
    error::{self as pim, PimError, PimErrorCode},
    mail::{
        envelope::{PimAddress, PimEnvelope, PimEnvelopeList, PimEnvelopes},
        flag::{PimFlag, PimFlagOp, PimFlagWrite, PimFlagged, pim_flags},
        mailbox::{
            PimMailbox, PimMailboxCreate, PimMailboxDelete, PimMailboxList, PimMailboxRename,
            PimMailboxRole, PimMailboxes,
        },
        message::{
            PimDeletion, PimMessage, PimMessageAdd, PimMessageCopy, PimMessageGet, PimMessageMove,
            PimMessageTrash, PimMessagesDeleted, PimMessagesDone, PimSubmit,
        },
        search::{PimEnvelopeSearch, PimSearch},
        vacation::{PimVacationGet, PimVacationSet},
    },
    session::PimSession,
};
use io_pimdir::{
    client::{
        PimdirError,
        blobs::PimdirBlobs,
        producer::{PimdirEnqueue, PimdirEnqueued, PimdirProducer},
        reader::PimdirReader,
    },
    codec::{PimdirAction, PimdirActionHandle, PimdirStoreIdentity},
};
use pimalaya_cli::error::{CodedError, code_of};

use crate::{
    config::pimdir::PimdirConfig,
    error::{ErrorCode, ItemError, pimdir_error},
    pimdir::backend::MAIL_KIND,
    unified::email::{
        address::Address,
        envelope::Envelope,
        flag::{Flag, FlagOp},
        mailbox::MailboxRole,
        search::query::SearchEmailsQuery,
    },
};

/// The producer name recorded on every action this backend enqueues, so
/// the owner's queue says which process staged a row.
const PRODUCER: &str = "himalaya";

/// The pimdir backend: an overlaying reader and a blob reader of the
/// store, the account its collections are grouped under.
///
/// It also keeps where a sent message is queued, whether its copy is
/// asked, and whether the last send carried that copy.
pub struct PimdirPimBackend {
    pub(crate) store: PimdirReader,
    pub(crate) blobs: PimdirBlobs,
    /// The store directory, reopened as a producer for each staged write.
    pub(crate) root: PathBuf,
    /// The account grouping this backend's collections (pimdir STORAGE
    /// §9.2), or `None` in a store holding a single ungrouped account.
    pub(crate) account: Option<String>,
    /// The mailbox a sent message is queued under.
    pub outbox: Option<String>,
    /// Whether the copy of a sent message is asked.
    pub copy: bool,
    /// Whether the last send carried its copy, filed by the owner.
    pub carried: bool,
    /// The query of the next search, which the store's own search reads
    /// whole, set by the caller.
    pub query: Option<Arc<SearchEmailsQuery>>,
}

impl PimdirPimBackend {
    /// Opens the pimdir store at the configured root, read-only, for the
    /// unified and the raw commands.
    ///
    /// The store has to exist: Himalaya reads a replica a sync populated, so
    /// creating one here would answer a mistyped root with an empty mailbox
    /// list rather than say the path is wrong.
    pub fn new(config: PimdirConfig) -> Result<Self> {
        let root = config.root.clone();

        if !root.join("pimdir.db").exists() {
            let message = format!(
                "No pimdir store at `{}`; check `pimdir.root`, and run a sync to create one",
                root.display(),
            );
            return Err(CodedError::new(ErrorCode::StoreUncreated, message).into());
        }

        let store = PimdirReader::open(&root)
            .map_err(pimdir_error)
            .with_context(|| format!("Open pimdir store `{}`", root.display()))?
            .with_pending();

        let account = resolve_account(&store, config.account.clone())?;
        let blobs = PimdirBlobs::open(&root);

        Ok(Self {
            store,
            blobs,
            root,
            account,
            outbox: None,
            copy: false,
            carried: false,
            query: None,
        })
    }

    /// Queues `actions` on `collection` as one batch (pimdir STORAGE
    /// §15.1), each gated once (§15.6), and answers their rows in order.
    ///
    /// A gate refusal or store failure stages nothing, the failure read by
    /// `context` with the refused id (`None` if none). No action, no write.
    pub(crate) fn enqueue_all(
        &self,
        collection: &str,
        actions: &[(&str, PimdirAction)],
        context: impl Fn(Option<&str>) -> String,
    ) -> Result<Vec<PimdirEnqueued>> {
        if actions.is_empty() {
            return Ok(Vec::new());
        }

        let mut producer = self.producer()?;
        let batch: Vec<PimdirEnqueue> = actions
            .iter()
            .map(|(_, action)| PimdirEnqueue::new(collection, action.clone()))
            .collect();

        producer.enqueue_batch(&batch).map_err(|err| {
            let refused = actions
                .iter()
                .find(|(_, action)| producer.check(collection, action).is_err())
                .map(|(id, _)| *id);
            pimdir_error(err).context(context(refused))
        })
    }

    /// Opens a producer for the length of one staging batch.
    ///
    /// A producer holds the store's shared lock, so it is opened for the
    /// writes it stages and dropped as they land.
    pub(crate) fn producer(&self) -> Result<PimdirProducer> {
        let producer = PimdirProducer::open(&self.root, PRODUCER)
            .map_err(pimdir_error)
            .with_context(|| format!("Open pimdir producer `{}`", self.root.display()))?;

        Ok(match &self.account {
            Some(account) => producer.for_account(account),
            None => producer,
        })
    }

    /// The store's identity, its id and incarnation (pimdir STORAGE §4.5),
    /// which a row's handle names.
    pub(crate) fn store_identity(&self) -> Result<PimdirStoreIdentity> {
        let cursor = self
            .store
            .change_cursor()
            .map_err(pimdir_error)
            .context("Read the pimdir store identity")?;

        Ok(PimdirStoreIdentity {
            store_id: cursor.store_id,
            incarnation: cursor.incarnation,
        })
    }

    /// The source performing an intent `capability` (pimdir STORAGE
    /// §15.6), `None` when `collection`'s sources declare nothing.
    ///
    /// Several candidates and no recorded choice are the user's to settle:
    /// Himalaya never picks one.
    pub(crate) fn performer(
        &self,
        producer: &PimdirProducer,
        collection: &str,
        capability: &str,
    ) -> Result<Option<String>> {
        let declared = producer
            .capabilities(collection)
            .map_err(pimdir_error)
            .with_context(|| format!("Read the capabilities of `{collection}`"))?
            .iter()
            .any(|source| source.declared.is_some())
            || !self.performers(capability)?.0.is_empty();
        if !declared {
            return Ok(None);
        }

        match producer.performer(collection, capability, None) {
            Ok(source) => Ok(Some(source)),
            Err(PimdirError::Ambiguous { candidates, .. }) => Err(CodedError::new(
                ErrorCode::AmbiguousPerformer,
                format!(
                    "Several sources can perform {capability} for this account ({}): \
                     choose one with `himalaya pimdir performer {capability} <SOURCE>`",
                    candidates.join(", "),
                ),
            )
            .into()),
            Err(err) => Err(pimdir_error(err)),
        }
    }

    /// The one source syncing `collection` when its sources declare nothing
    /// (pimdir STORAGE §15.6, Annex B.2), ungated but named in the payload.
    ///
    /// None or several are refused rather than guessed.
    pub(crate) fn undeclared_performer(
        &self,
        producer: &PimdirProducer,
        collection: &str,
        capability: &str,
    ) -> Result<String> {
        let sources: Vec<String> = producer
            .capabilities(collection)
            .map_err(pimdir_error)
            .with_context(|| format!("Read the sources of `{collection}`"))?
            .into_iter()
            .map(|source| source.source)
            .collect();

        match sources.as_slice() {
            [source] => Ok(source.clone()),
            [] => Err(CodedError::new(
                ErrorCode::NoPerformer,
                format!(
                    "No source syncs `{collection}` yet, so none performs {capability} \
                     there: run a sync first"
                ),
            )
            .into()),
            _ => Err(CodedError::new(
                ErrorCode::AmbiguousPerformer,
                format!(
                    "Several sources sync `{collection}` ({}) and none declares \
                     {capability}: their sync engine has to declare who performs it",
                    sources.join(", "),
                ),
            )
            .into()),
        }
    }

    /// The sources able to perform `capability` for this account, and the
    /// one the user chose among them, if any.
    pub fn performers(&self, capability: &str) -> Result<(Vec<String>, Option<String>)> {
        self.store
            .performers(self.account.as_deref(), capability)
            .map_err(pimdir_error)
            .with_context(|| format!("Read who performs {capability}"))
    }
}

/// pimdir: reads answered locally, writes queued for the sync engine, which
/// refuses one no source performs (`unsupported`, `no-performer`).
impl PimCapabilities for PimdirPimBackend {
    const CAPABILITIES: &'static [(C, PimSupport)] = &[
        (C::MailboxList, Full),
        (C::EnvelopeList, Full),
        (C::MessageRead, Full),
        (C::AttachmentList, Full),
        (C::MessageMove, Full),
        (C::FlagsSeen, Full),
        (C::FlagsFlagged, Full),
        (C::Search(O::Text), Full),
        (C::Search(O::Title), Full),
        (C::Search(O::Body), Full),
        (C::Search(O::From), Full),
        (C::Search(O::To), Full),
        (C::Search(O::Cc), Full),
        (C::Search(O::Bcc), Full),
        (C::Search(O::With), Full),
        (C::Search(O::IsRead), Full),
        (C::Search(O::IsFlagged), Full),
        (C::Search(O::IsAnswered), Full),
        (C::Search(O::IsDraft), Full),
        (C::Search(O::Tag), Full),
        (C::Search(O::HasAttachment), Full),
        (C::Search(O::Date), Full),
        (C::Search(O::DateInstant), Full),
        (C::Search(O::Mid), Full),
        (C::Search(O::SortNewestFirst), Full),
        (C::Search(O::SortOldestFirst), Full),
        (C::Search(O::SortTitle), Full),
        (C::Search(O::SortSender), Full),
        (
            C::Search(O::SortRelevance),
            Not("no ranking without an index; a pimdir store's index ranks"),
        ),
        (C::MailboxCreate, Full),
        (C::MailboxRename, Full),
        (C::MailboxDelete, Full),
        (C::FlagsImportant, Full),
        (C::FlagsJunk, Full),
        (
            C::Vacation,
            Not("the auto-reply lives on the provider; configure its JMAP or Gmail block"),
        ),
        (C::EnvelopeSearch, Full),
        (C::MessageAdd, Full),
        (C::MessageCopy, Full),
        (C::MessageRemove, Full),
        (C::MessageTrash, Full),
        (C::FlagsAnswered, Full),
        (C::FlagsDraft, Full),
        (C::Submit, Full),
        (C::SubmitCopy, Full),
    ];
}

/// Stateless: each call reads the store anew.
impl<V> PimSession<V> for PimdirPimBackend {}

impl<V> PimMailboxList<V> for PimdirPimBackend {
    /// The mail collections of the account by id, with the role the store
    /// records; with `counts`, the live total and unread.
    async fn mailbox_list(&mut self, _io: Io<V>, counts: bool) -> pim::Result<PimMailboxes> {
        let listed = self.list_mailboxes(counts).map_err(failed)?;
        let mailboxes = listed.into_iter().map(|mailbox| PimMailbox {
            role: mailbox
                .role
                .map(|role| PimMailboxRole::parse(role.as_str())),
            id: mailbox.id,
            name: mailbox.name,
            total: mailbox.total,
            unread: mailbox.unread,
        });

        Ok(PimMailboxes {
            mailboxes: mailboxes.collect(),
            errors: Vec::new(),
        })
    }
}

impl<V> PimMailboxCreate<V> for PimdirPimBackend {
    /// Queues the creation of `name` under the collection `parent` names
    /// for the owner to perform; no id until the sync brings it.
    async fn mailbox_create(
        &mut self,
        _io: Io<V>,
        name: &str,
        parent: Option<&str>,
    ) -> pim::Result<(Option<String>, String)> {
        let parent = parent.map(|parent| self.resolve_mailbox_id(parent));
        let parent = parent.transpose().map_err(failed)?;
        self.create_mailbox(name, parent.as_deref())
            .map_err(failed)?;
        Ok((None, name.to_string()))
    }
}

impl<V> PimMailboxRename<V> for PimdirPimBackend {
    /// Queues the renaming of the collection the mailbox names for the
    /// owner to perform; no id until the sync brings it.
    async fn mailbox_rename(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        name: &str,
    ) -> pim::Result<(Option<String>, String)> {
        let mailbox = self.resolve_mailbox_id(mailbox).map_err(failed)?;
        self.rename_mailbox(&mailbox, name).map_err(failed)?;
        Ok((None, name.to_string()))
    }
}

impl<V> PimMailboxDelete<V> for PimdirPimBackend {
    /// Queues the deletion of the collection the mailbox names for the
    /// owner to perform, giving its id.
    async fn mailbox_delete(&mut self, _io: Io<V>, mailbox: &str) -> pim::Result<String> {
        let mailbox = self.resolve_mailbox_id(mailbox).map_err(failed)?;
        self.delete_mailbox(&mailbox).map_err(failed)?;
        Ok(mailbox)
    }
}

impl<V> PimEnvelopeList<V> for PimdirPimBackend {
    /// The page of the collection the mailbox names, newest first, from
    /// the stored summaries, beside the collection's live total.
    async fn envelope_list(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        page: u32,
        size: Option<u32>,
        attachment: bool,
    ) -> pim::Result<PimEnvelopes> {
        let mailbox = self.resolve_mailbox_id(mailbox).map_err(failed)?;
        let listed = self.list_envelopes_counted(&mailbox, Some(page), size, attachment);
        let (listed, total) = listed.map_err(failed)?;

        Ok(PimEnvelopes {
            envelopes: listed.envelopes.into_iter().map(pim_envelope).collect(),
            more: listed.more,
            total,
            errors: Vec::new(),
        })
    }
}

impl<V> PimEnvelopeSearch<V> for PimdirPimBackend {
    /// The page of the hits of [`Self::query`], taken, in the collection
    /// the mailbox names, sorted in its order, else newest first, no total.
    ///
    /// The store's own search reads the query rather than `search`.
    async fn envelope_search(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        _search: &PimSearch<'_>,
        page: u32,
        size: Option<u32>,
        attachment: bool,
    ) -> pim::Result<PimEnvelopes> {
        let query = self.query.take();
        let mailbox = self.resolve_mailbox_id(mailbox).map_err(failed)?;
        let found = self.search_envelopes(&mailbox, query.as_deref(), Some(page), size, attachment);
        let (envelopes, more) = found.map_err(failed)?;

        Ok(PimEnvelopes {
            envelopes,
            more,
            total: None,
            errors: Vec::new(),
        })
    }
}

impl<V> PimMessageGet<V> for PimdirPimBackend {
    /// Reads the message of a collection, staging its seen flag when asked.
    async fn message_get(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        id: &str,
        seen: bool,
    ) -> pim::Result<PimMessage> {
        let (raw, flags) = self.get_message(mailbox, id, seen).map_err(failed)?;
        let flags = flags.iter().map(|flag| PimFlag::from_raw(flag.raw()));
        let flags = flags.collect();
        Ok(PimMessage { raw, flags })
    }
}

impl<V> PimSubmit<V> for PimdirPimBackend {
    /// Queues the message under [`Self::outbox`] for the owner to send,
    /// carrying its copy when asked and a source declares sending.
    async fn submit(&mut self, _io: Io<V>, message: &[u8]) -> pim::Result<()> {
        let outbox = self.outbox.clone();
        let sent = self.send_message(outbox.as_deref(), message.to_vec(), self.copy);
        self.carried = sent.map_err(failed)?.carried;
        Ok(())
    }
}

impl<V> PimMessageAdd<V> for PimdirPimBackend {
    /// Stages the message in the collection the mailbox names, giving its
    /// link id; the copy the last send carried is not staged again.
    async fn message_add(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        message: &[u8],
        flags: &[PimFlag],
    ) -> pim::Result<Option<String>> {
        if mem::take(&mut self.carried) {
            return Ok(None);
        }

        let mailbox = self.resolve_mailbox_id(mailbox).map_err(failed)?;
        let flags = Vec::from_iter(flags.iter().map(|flag| Flag::from_raw(flag.raw.as_str())));
        let staged = self.add_message(&mailbox, &flags, message.to_vec());
        Ok(Some(staged.map_err(failed)?.link_id))
    }
}

impl<V> PimFlagWrite<V> for PimdirPimBackend {
    /// Stages the flag write on the messages of `ids` the collection the
    /// mailbox names holds, for the owner to apply.
    async fn flag_write(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        ids: &[&str],
        flags: &[PimFlag],
        op: PimFlagOp,
    ) -> pim::Result<PimFlagged> {
        let mailbox = self.resolve_mailbox_id(mailbox).map_err(failed)?;
        let flags = Vec::from_iter(flags.iter().map(|flag| Flag::from_raw(flag.raw.as_str())));
        let op = match op {
            PimFlagOp::Add => FlagOp::Add,
            PimFlagOp::Remove => FlagOp::Remove,
            PimFlagOp::Set => FlagOp::Set,
        };
        let staged = self
            .store_flags(&mailbox, ids, &flags, op)
            .map_err(failed)?;
        let (count, errors) = (staged.value, pim_errors(staged.errors));
        Ok(PimFlagged { count, errors })
    }
}

impl<V> PimMessageCopy<V> for PimdirPimBackend {
    /// Stages the copy of the messages of `ids` between the collections
    /// the mailboxes name, for the owner to apply.
    async fn message_copy(
        &mut self,
        _io: Io<V>,
        from: &str,
        to: &str,
        ids: &[&str],
    ) -> pim::Result<PimMessagesDone> {
        let from = self.resolve_mailbox_id(from).map_err(failed)?;
        let to = self.resolve_mailbox_id(to).map_err(failed)?;
        let staged = self.copy_messages(&from, &to, ids).map_err(failed)?;
        let (count, errors) = (staged.value, pim_errors(staged.errors));
        Ok(PimMessagesDone { count, errors })
    }
}

impl<V> PimMessageMove<V> for PimdirPimBackend {
    /// Stages the move of the messages of `ids` between the collections
    /// the mailboxes name, for the owner to apply.
    async fn message_move(
        &mut self,
        _io: Io<V>,
        from: &str,
        to: &str,
        ids: &[&str],
    ) -> pim::Result<PimMessagesDone> {
        let from = self.resolve_mailbox_id(from).map_err(failed)?;
        let to = self.resolve_mailbox_id(to).map_err(failed)?;
        let staged = self.move_messages(&from, &to, ids).map_err(failed)?;
        let (count, errors) = (staged.value, pim_errors(staged.errors));
        Ok(PimMessagesDone { count, errors })
    }
}

impl<V> PimMessageTrash<V> for PimdirPimBackend {
    /// The store's collection of the trash role, `None` without one.
    async fn mailbox_trash(&mut self, _io: Io<V>) -> pim::Result<Option<String>> {
        self.role_mailbox_id(&MailboxRole::Trash).map_err(failed)
    }

    /// The id of the collection the mailbox names.
    async fn mailbox_resolve(&mut self, _io: Io<V>, mailbox: &str) -> pim::Result<String> {
        self.resolve_mailbox_id(mailbox).map_err(failed)
    }

    /// Stages the removal of the messages of `ids` from the trash, for the
    /// owner to apply.
    async fn message_expunge(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        ids: &[&str],
    ) -> pim::Result<PimMessagesDeleted> {
        let staged = self.delete_messages(mailbox, ids).map_err(failed)?;

        Ok(PimMessagesDeleted {
            deletion: PimDeletion::Removed,
            count: staged.value,
            errors: pim_errors(staged.errors),
        })
    }
}

impl<V> PimVacationGet<V> for PimdirPimBackend {}

impl<V> PimVacationSet<V> for PimdirPimBackend {}

/// A failure of the store as Himalaya words it, kept whole inside the
/// contract's error so that [`crate::pim::report`] gives it back.
#[derive(Debug)]
pub struct PimdirFailure(pub anyhow::Error);

impl fmt::Display for PimdirFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl Error for PimdirFailure {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.0.source()
    }
}

/// The contract's error of a failure of the store, under the contract's
/// code of its own, the failure kept as the origin.
fn failed(err: anyhow::Error) -> PimError {
    let code = pim_code(code_of::<ErrorCode>(&err));
    PimError::originated(code, PimdirFailure(err))
}

/// The contract's code of a Himalaya code, `backend` for one it has not.
fn pim_code(code: Option<ErrorCode>) -> PimErrorCode {
    match code {
        Some(ErrorCode::MailboxUnreadable) => PimErrorCode::MailboxUnreadable,
        Some(ErrorCode::MailboxNotFound) => PimErrorCode::MailboxNotFound,
        Some(ErrorCode::MessageUnreadable) => PimErrorCode::MessageUnreadable,
        Some(ErrorCode::RecipientRefused) => PimErrorCode::RecipientRefused,
        Some(ErrorCode::PermissionDenied) => PimErrorCode::PermissionDenied,
        Some(ErrorCode::QuotaExceeded) => PimErrorCode::QuotaExceeded,
        Some(ErrorCode::RateLimited) => PimErrorCode::RateLimited,
        Some(ErrorCode::MailboxDuplicate) => PimErrorCode::MailboxDuplicate,
        Some(ErrorCode::MessageNotFound) => PimErrorCode::MessageNotFound,
        Some(ErrorCode::StoreBusy) => PimErrorCode::Busy,
        Some(ErrorCode::CapabilityMissing) => PimErrorCode::Unsupported,
        Some(ErrorCode::SearchUnsupported) => PimErrorCode::SearchUnsupported,
        _ => PimErrorCode::Backend,
    }
}

/// The contract's envelope of Himalaya's, its flags in the contract's
/// order.
pub fn pim_envelope(envelope: Envelope) -> PimEnvelope {
    let address = |address: Address| PimAddress {
        name: address.name,
        email: address.email,
    };
    let flags = envelope.flags.iter().map(|flag| PimFlag {
        raw: flag.raw().to_string(),
        iana: flag
            .iana()
            .and_then(|i| PimFlag::from_raw(Flag::from_iana(i).raw()).iana),
    });

    PimEnvelope {
        id: envelope.id,
        message_id: envelope.message_id,
        in_reply_to: envelope.in_reply_to,
        flags: pim_flags(flags),
        subject: envelope.subject,
        from: envelope.from.into_iter().map(address).collect(),
        to: envelope.to.into_iter().map(address).collect(),
        date: envelope.date,
        size: envelope.size,
        has_attachment: envelope.has_attachment,
    }
}

/// The contract's item errors of Himalaya's, each code kept as the
/// contract's code Himalaya prints it back under, any other as `backend`.
fn pim_errors(errors: Vec<ItemError>) -> Vec<(Option<String>, PimError)> {
    let errors = errors.into_iter().map(|err| {
        let error = PimError {
            code: pim_code(err.code),
            text: err.error,
            sources: err.sources,
            origin: None,
        };
        (err.id, error)
    });
    errors.collect()
}

/// The account this backend reads, configured or derived.
///
/// Several mail accounts and no `pimdir.account` errors as
/// `store-account-ambiguous` rather than guess; a name a store with
/// collections lacks errors as `store-account-unknown`, not read as empty.
fn resolve_account(store: &PimdirReader, configured: Option<String>) -> Result<Option<String>> {
    if let Some(account) = configured {
        let held = store
            .accounts_of(None)
            .map_err(pimdir_error)
            .context("List pimdir accounts")?;
        let named = Some(account.as_str());
        if !held.is_empty() && !held.iter().any(|held| held.as_deref() == named) {
            let message = format!(
                "The pimdir store holds no account `{account}`; check `pimdir.account`, \
                 or run a sync of that account"
            );
            return Err(CodedError::new(ErrorCode::StoreAccountUnknown, message).into());
        }
        return Ok(Some(account));
    }

    let accounts = store
        .accounts_of(Some(MAIL_KIND))
        .map_err(pimdir_error)
        .context("List pimdir accounts")?;

    match accounts.as_slice() {
        [] | [_] => Ok(accounts.into_iter().next().flatten()),
        _ => {
            let names: Vec<&str> = accounts
                .iter()
                .map(|account| account.as_deref().unwrap_or("<ungrouped>"))
                .collect();
            let message = format!(
                "The pimdir store holds several accounts of mail ({}); name one with \
                 `pimdir.account`",
                names.join(", "),
            );
            Err(CodedError::new(ErrorCode::StoreAccountAmbiguous, message).into())
        }
    }
}

/// The handle of the row `id` of the store `identity`, as `pimdir queue
/// list` and `pimdir status` print it.
pub(crate) fn handle(identity: &PimdirStoreIdentity, id: i64) -> String {
    PimdirActionHandle {
        id,
        store: Some(identity.clone()),
    }
    .to_string()
}
