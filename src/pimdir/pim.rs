//! # pimdir PIM
//!
//! pimdir beside io-pim's contract: [`PimdirPimBackend`] lists the mail
//! collections and the envelopes of one, searches them over the store's
//! own search and reads a message. Its methods mirror the contract's and
//! keep Himalaya's errors.
//!
//! Through the client, it queues for the store's owner the creation,
//! renaming and deletion of a collection and a message to send, and
//! stages a message to add, the flags of messages and their copy, move
//! and deletion.

use std::mem;

use anyhow::Result;
use io_free::io::Io;
use io_pim::{
    error::{PimError, PimErrorCode},
    mail::{
        envelope::{PimAddress, PimEnvelope, PimEnvelopes},
        flag::{PimFlag, PimFlagOp, PimFlagged, pim_flags},
        mailbox::{PimMailbox, PimMailboxRole, PimMailboxes},
        message::{PimDeletion, PimMessage, PimMessagesDeleted, PimMessagesDone},
    },
};

use crate::{
    error::{ErrorCode, ItemError},
    pimdir::client::PimdirClient,
    unified::email::{
        address::Address,
        envelope::Envelope,
        flag::{Flag, FlagOp},
        mailbox::MailboxRole,
        search::query::SearchEmailsQuery,
    },
};

/// The pimdir backend: the client of the store, where a sent message is
/// queued and whether its copy is asked.
///
/// It also keeps whether the last send carried that copy.
pub struct PimdirPimBackend {
    /// The client of the store.
    pub client: PimdirClient,
    /// The mailbox a sent message is queued under.
    pub outbox: Option<String>,
    /// Whether the copy of a sent message is asked.
    pub copy: bool,
    /// Whether the last send carried its copy, filed by the owner.
    pub carried: bool,
}

impl PimdirPimBackend {
    /// The mail collections of the account by id, with the role the store
    /// records; with `counts`, the live total and unread.
    pub async fn mailbox_list<V>(&mut self, _io: Io<V>, counts: bool) -> Result<PimMailboxes> {
        let listed = self.client.list_mailboxes(counts)?;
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

    /// Queues the creation of `name` under the collection `parent` names
    /// for the owner to perform; no id until the sync brings it.
    pub async fn mailbox_create<V>(
        &mut self,
        _io: Io<V>,
        name: &str,
        parent: Option<&str>,
    ) -> Result<(Option<String>, String)> {
        let parent = parent.map(|parent| self.client.resolve_mailbox_id(parent));
        let parent = parent.transpose()?;
        self.client.create_mailbox(name, parent.as_deref())?;
        Ok((None, name.to_string()))
    }

    /// Queues the renaming of the collection the mailbox names for the
    /// owner to perform; no id until the sync brings it.
    pub async fn mailbox_rename<V>(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        name: &str,
    ) -> Result<(Option<String>, String)> {
        let mailbox = self.client.resolve_mailbox_id(mailbox)?;
        self.client.rename_mailbox(&mailbox, name)?;
        Ok((None, name.to_string()))
    }

    /// Queues the deletion of the collection the mailbox names for the
    /// owner to perform, giving its id.
    pub async fn mailbox_delete<V>(&mut self, _io: Io<V>, mailbox: &str) -> Result<String> {
        let mailbox = self.client.resolve_mailbox_id(mailbox)?;
        self.client.delete_mailbox(&mailbox)?;
        Ok(mailbox)
    }

    /// The page of the collection the mailbox names, newest first, from
    /// the stored summaries, beside the collection's live total.
    pub async fn envelope_list<V>(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        page: u32,
        size: Option<u32>,
        attachment: bool,
    ) -> Result<PimEnvelopes> {
        let mailbox = self.client.resolve_mailbox_id(mailbox)?;
        let listed = self
            .client
            .list_envelopes_counted(&mailbox, Some(page), size, attachment);
        let (listed, total) = listed?;

        Ok(PimEnvelopes {
            envelopes: listed.envelopes.into_iter().map(pim_envelope).collect(),
            more: listed.more,
            total,
            errors: Vec::new(),
        })
    }

    /// The page of the hits of `query` in the collection the mailbox
    /// names, sorted in its order, else newest first, no total.
    pub async fn envelope_search<V>(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        query: &SearchEmailsQuery,
        page: u32,
        size: Option<u32>,
        attachment: bool,
    ) -> Result<PimEnvelopes> {
        let mailbox = self.client.resolve_mailbox_id(mailbox)?;
        let found =
            self.client
                .search_envelopes(&mailbox, Some(query), Some(page), size, attachment);
        let (envelopes, more) = found?;

        Ok(PimEnvelopes {
            envelopes,
            more,
            total: None,
            errors: Vec::new(),
        })
    }

    /// Reads the message of a collection, staging its seen flag when asked.
    pub async fn message_get<V>(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        id: &str,
        seen: bool,
    ) -> Result<PimMessage> {
        let (raw, flags) = self.client.get_message(mailbox, id, seen)?;
        let flags = flags.iter().map(|flag| PimFlag::from_raw(flag.raw()));
        let flags = flags.collect();
        Ok(PimMessage { raw, flags })
    }

    /// Queues the message under [`Self::outbox`] for the owner to send,
    /// carrying its copy when asked and a source declares sending.
    pub async fn submit<V>(&mut self, _io: Io<V>, message: &[u8]) -> Result<()> {
        let outbox = self.outbox.as_deref();
        let sent = self
            .client
            .send_message(outbox, message.to_vec(), self.copy);
        self.carried = sent?.carried;
        Ok(())
    }

    /// Stages the message in the collection the mailbox names, giving its
    /// link id; the copy the last send carried is not staged again.
    pub async fn message_add<V>(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        message: &[u8],
        flags: &[PimFlag],
    ) -> Result<Option<String>> {
        if mem::take(&mut self.carried) {
            return Ok(None);
        }

        let mailbox = self.client.resolve_mailbox_id(mailbox)?;
        let flags = Vec::from_iter(flags.iter().map(|flag| Flag::from_raw(flag.raw.as_str())));
        let staged = self.client.add_message(&mailbox, &flags, message.to_vec());
        Ok(Some(staged?.link_id))
    }

    /// Stages the flag write on the messages of `ids` the collection the
    /// mailbox names holds, for the owner to apply.
    pub async fn flag_write<V>(
        &mut self,
        _io: Io<V>,
        mailbox: &str,
        ids: &[&str],
        flags: &[PimFlag],
        op: PimFlagOp,
    ) -> Result<PimFlagged> {
        let mailbox = self.client.resolve_mailbox_id(mailbox)?;
        let flags = Vec::from_iter(flags.iter().map(|flag| Flag::from_raw(flag.raw.as_str())));
        let op = match op {
            PimFlagOp::Add => FlagOp::Add,
            PimFlagOp::Remove => FlagOp::Remove,
            PimFlagOp::Set => FlagOp::Set,
        };
        let staged = self.client.store_flags(&mailbox, ids, &flags, op)?;
        let (count, errors) = (staged.value, pim_errors(staged.errors));
        Ok(PimFlagged { count, errors })
    }

    /// Stages the copy of the messages of `ids` between the collections
    /// the mailboxes name, for the owner to apply.
    pub async fn message_copy<V>(
        &mut self,
        _io: Io<V>,
        from: &str,
        to: &str,
        ids: &[&str],
    ) -> Result<PimMessagesDone> {
        let from = self.client.resolve_mailbox_id(from)?;
        let to = self.client.resolve_mailbox_id(to)?;
        let staged = self.client.copy_messages(&from, &to, ids)?;
        let (count, errors) = (staged.value, pim_errors(staged.errors));
        Ok(PimMessagesDone { count, errors })
    }

    /// Stages the move of the messages of `ids` between the collections
    /// the mailboxes name, for the owner to apply.
    pub async fn message_move<V>(
        &mut self,
        _io: Io<V>,
        from: &str,
        to: &str,
        ids: &[&str],
    ) -> Result<PimMessagesDone> {
        let from = self.client.resolve_mailbox_id(from)?;
        let to = self.client.resolve_mailbox_id(to)?;
        let staged = self.client.move_messages(&from, &to, ids)?;
        let (count, errors) = (staged.value, pim_errors(staged.errors));
        Ok(PimMessagesDone { count, errors })
    }

    /// Stages the move of the messages of `ids` to `trash`, or their
    /// removal when already there; `None` without a trash.
    ///
    /// Without `trash`, the store's collection of the trash role is used.
    pub async fn message_delete<V>(
        &mut self,
        io: Io<V>,
        mailbox: &str,
        ids: &[&str],
        trash: Option<&str>,
    ) -> Result<Option<PimMessagesDeleted>> {
        let trash = match trash {
            Some(trash) => trash.to_string(),
            None => match self.client.role_mailbox_id(&MailboxRole::Trash)? {
                Some(trash) => trash,
                None => return Ok(None),
            },
        };

        let mailbox = self.client.resolve_mailbox_id(mailbox)?;
        let trash = self.client.resolve_mailbox_id(&trash)?;
        let (deletion, done) = match mailbox == trash {
            true => {
                let staged = self.client.delete_messages(&mailbox, ids)?;
                let (count, errors) = (staged.value, pim_errors(staged.errors));
                (PimDeletion::Removed, PimMessagesDone { count, errors })
            }
            false => {
                let moved = self.message_move(io, &mailbox, &trash, ids).await?;
                (PimDeletion::Trashed, moved)
            }
        };

        Ok(Some(PimMessagesDeleted {
            deletion,
            count: done.count,
            errors: done.errors,
        }))
    }
}

/// The contract's envelope of the client's, its flags in the contract's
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

/// The contract's item errors of the client's, each code kept as the
/// contract's code Himalaya prints it back under, any other as `backend`.
fn pim_errors(errors: Vec<ItemError>) -> Vec<(Option<String>, PimError)> {
    let errors = errors.into_iter().map(|err| {
        let code = match err.code {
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
        };
        let text = err.error;
        let sources = err.sources;
        (
            err.id,
            PimError {
                code,
                text,
                sources,
            },
        )
    });
    errors.collect()
}
