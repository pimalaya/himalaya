//! # pimdir PIM
//!
//! pimdir as a backend of io-pim's contract: [`PimdirPimBackend`] lists
//! the mail collections and the envelopes of one, queues the creation,
//! renaming and deletion of a collection and a message to send for the
//! store's owner, and stages a message to add and the flags of messages,
//! through the client.

use std::mem;

use io_free::io::Io;
use io_pim::{
    error::{PimError, PimErrorCode, Result},
    mail::{
        envelope::{PimAddress, PimEnvelope, PimEnvelopeList, PimEnvelopes},
        flag::{PimFlag, PimFlagOp, PimFlagWrite, PimFlagged, pim_flags},
        mailbox::{
            PimMailbox, PimMailboxCreate, PimMailboxDelete, PimMailboxList, PimMailboxRename,
            PimMailboxRole, PimMailboxes,
        },
        message::{PimMessageAdd, PimSubmit},
    },
};

use crate::{
    error::{ErrorCode, code},
    pimdir::client::PimdirClient,
    unified::email::{
        address::Address,
        flag::{Flag, FlagOp},
    },
};

/// The pimdir backend: the client of the store, where a sent message is
/// queued and whether its copy is asked, and whether the last send
/// carried that copy.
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

impl<V> PimMailboxList<V> for PimdirPimBackend {
    /// The mail collections of the account by id, with the role the store
    /// records; with `counts`, the live total and unread.
    async fn mailbox_list(&mut self, _io: Io<V>, counts: bool) -> Result<PimMailboxes> {
        let listed = self.client.list_mailboxes(counts).map_err(failed)?;
        let mailboxes = listed.into_iter().map(|mailbox| PimMailbox {
            role: mailbox.role.and_then(|r| PimMailboxRole::known(r.as_str())),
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
    ) -> Result<(Option<String>, String)> {
        let parent = parent.map(|parent| self.client.resolve_mailbox_id(parent));
        let parent = parent.transpose().map_err(failed)?;
        let created = self.client.create_mailbox(name, parent.as_deref());
        created.map_err(failed)?;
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
    ) -> Result<(Option<String>, String)> {
        let mailbox = self.client.resolve_mailbox_id(mailbox).map_err(failed)?;
        self.client.rename_mailbox(&mailbox, name).map_err(failed)?;
        Ok((None, name.to_string()))
    }
}

impl<V> PimMailboxDelete<V> for PimdirPimBackend {
    /// Queues the deletion of the collection the mailbox names for the
    /// owner to perform, giving its id.
    async fn mailbox_delete(&mut self, _io: Io<V>, mailbox: &str) -> Result<String> {
        let mailbox = self.client.resolve_mailbox_id(mailbox).map_err(failed)?;
        self.client.delete_mailbox(&mailbox).map_err(failed)?;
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
    ) -> Result<PimEnvelopes> {
        let listed = self
            .client
            .list_envelopes_counted(mailbox, Some(page), size, attachment);
        let (listed, total) = listed.map_err(failed)?;
        let address = |address: Address| PimAddress {
            name: address.name,
            email: address.email,
        };
        let envelopes = listed.envelopes.into_iter().map(|e| PimEnvelope {
            id: e.id,
            message_id: e.message_id,
            in_reply_to: e.in_reply_to,
            flags: pim_flags(e.flags.iter().map(|flag| {
                PimFlag {
                    raw: flag.raw().to_string(),
                    iana: flag
                        .iana()
                        .and_then(|i| PimFlag::from_raw(Flag::from_iana(i).raw()).iana),
                }
            })),
            subject: e.subject,
            from: e.from.into_iter().map(address).collect(),
            to: e.to.into_iter().map(address).collect(),
            date: e.date,
            size: e.size,
            has_attachment: e.has_attachment,
        });

        Ok(PimEnvelopes {
            envelopes: envelopes.collect(),
            more: listed.more,
            total,
            errors: Vec::new(),
        })
    }
}

impl<V> PimSubmit<V> for PimdirPimBackend {
    /// Queues the message under [`Self::outbox`] for the owner to send,
    /// carrying its copy when asked and a source declares sending.
    async fn submit(&mut self, _io: Io<V>, message: &[u8]) -> Result<()> {
        let outbox = self.outbox.as_deref();
        let sent = self
            .client
            .send_message(outbox, message.to_vec(), self.copy);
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
    ) -> Result<Option<String>> {
        if mem::take(&mut self.carried) {
            return Ok(None);
        }

        let flags = Vec::from_iter(flags.iter().map(|flag| Flag::from_raw(flag.raw.as_str())));
        let staged = self.client.add_message(mailbox, &flags, message.to_vec());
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
    ) -> Result<PimFlagged> {
        let mailbox = self.client.resolve_mailbox_id(mailbox).map_err(failed)?;
        let flags = Vec::from_iter(flags.iter().map(|flag| Flag::from_raw(flag.raw.as_str())));
        let op = match op {
            PimFlagOp::Add => FlagOp::Add,
            PimFlagOp::Remove => FlagOp::Remove,
            PimFlagOp::Set => FlagOp::Set,
        };
        let staged = self.client.store_flags(&mailbox, ids, &flags, op);
        let staged = staged.map_err(failed)?;
        let errors = staged.errors.into_iter().map(|err| {
            let code = match err.code {
                Some(ErrorCode::MessageNotFound) => PimErrorCode::MessageNotFound,
                _ => PimErrorCode::Backend,
            };
            let (text, sources) = (err.error, err.sources);
            (
                err.id,
                PimError {
                    code,
                    text,
                    sources,
                },
            )
        });

        let count = staged.value;
        let errors = errors.collect();
        Ok(PimFlagged { count, errors })
    }
}

/// A failure of the client, its text and causes kept, under the contract's
/// code of Himalaya's where there is one, `backend` otherwise.
fn failed(err: anyhow::Error) -> PimError {
    let code = match code(&err) {
        Some(ErrorCode::MailboxNotFound) => PimErrorCode::MailboxNotFound,
        Some(ErrorCode::MailboxDuplicate) => PimErrorCode::MailboxDuplicate,
        Some(ErrorCode::MailboxUnreadable) => PimErrorCode::MailboxUnreadable,
        Some(ErrorCode::MessageUnreadable) => PimErrorCode::MessageUnreadable,
        Some(ErrorCode::PermissionDenied) => PimErrorCode::PermissionDenied,
        Some(ErrorCode::CapabilityMissing) => PimErrorCode::Unsupported,
        _ => PimErrorCode::Backend,
    };
    let sources = err.chain().skip(1).map(ToString::to_string).collect();
    PimError {
        code,
        text: err.to_string(),
        sources,
    }
}
