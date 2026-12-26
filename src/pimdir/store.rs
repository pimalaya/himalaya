//! # pimdir store
//!
//! What only the raw `pimdir` commands print of the store: the rows of its
//! queue, the refusals and parked rows standing, the row a handle names and
//! what the store holds of the account. The rest is io-pimdir's session.
//!
//! A mailbox is its collection id verbatim (`imap/INBOX`, not `INBOX`):
//! the id is opaque to the store, so shortening it would guess at the
//! sync's namespacing, and `mailbox.alias` is how a user avoids typing it.

use std::ops::ControlFlow;

use anyhow::{Context, Result, bail};
use io_pim::{
    capability::PimDomain,
    mail::flag::{PimFlag, PimFlagOp},
};
use io_pimdir::{
    client::{
        PimdirError,
        pim::{
            PimdirPimSession, SCAN_BATCH,
            mail::{PimdirFlagged, mail_summary},
        },
        producer::{PimdirActionStatus, PimdirParkedAction},
        reader::{PimdirItem, PimdirReader},
    },
    codec::{
        PimdirAction, PimdirActionError, PimdirActionHandle, PimdirPayloadOutcome,
        PimdirStoreIdentity, action_from_payload, payload_outcome,
    },
    intent::{self, PimdirSubmit},
    object::PimdirHash,
    summary::mail,
};
use log::warn;

use crate::{
    error::{
        item::ItemError,
        pimdir::{pimdir_error, pimdir_failure},
    },
    pimdir::{
        queue::list::{PimdirQueueRefused, PimdirQueueRow},
        status::{
            PimdirMailboxStatus, PimdirParkedStatus, PimdirRefusedStatus, PimdirStatusOutput,
        },
    },
    unified::email::{
        flag::{Flag, FlagOp},
        outcome::Outcome,
    },
};

/// The mailbox's pending rows, every action kind, in append order, as
/// `pimdir queue list` prints them.
///
/// A queued action carries no summary, so the subject is derived from the
/// pinned body as the owner will. An undecodable payload makes the
/// mailbox the one item error.
pub fn queued_rows(pim: &PimdirPimSession, mailbox: &str) -> Result<Outcome<Vec<PimdirQueueRow>>> {
    let collection = pim.hub_id(mailbox).map_err(pimdir_failure)?;
    let queued = match pim.reader.pending_actions(&collection) {
        Ok(queued) => queued,
        Err(err @ PimdirError::Action(_)) => {
            let err =
                pimdir_error(err).context(format!("Cannot decode a queued row of `{collection}`"));
            return Ok(Outcome {
                value: Vec::new(),
                errors: vec![ItemError::new(Some(&collection), &err)],
            });
        }
        Err(err) => {
            let context = format!("List the queued rows of `{mailbox}`");
            return Err(pimdir_error(err).context(context));
        }
    };
    let identity = pim.store_identity().map_err(pimdir_failure)?;
    let mut errors = Vec::new();

    let rows: Vec<PimdirQueueRow> = queued
        .into_iter()
        .filter_map(|queued| {
            if let Some(err) = undecodable(&queued.action) {
                let id = handle(&identity, queued.id);
                let err = pimdir_error(PimdirError::Action(err))
                    .context(format!("Cannot decode queued row {id} of `{collection}`"));
                errors.push(ItemError::new(Some(&id), &err));
                return None;
            }

            let addressed = addressed(pim, &queued.collection, &queued.action);

            Some(PimdirQueueRow {
                row: queued.id,
                handle: handle(&identity, queued.id),
                kind: queued.action.kind().to_owned(),
                collection: queued.collection,
                link_id: addressed.link_id,
                item_id: addressed.item_id,
                producer: queued.producer,
                queued_at: queued.created_at,
                attempts: u64::try_from(queued.attempts).unwrap_or_default(),
                unconfirmed: false,
                error: None,
                subject: addressed.subject,
            })
        })
        .collect();

    Ok(Outcome {
        value: rows,
        errors,
    })
}

/// The refusals standing in the mailbox, per message and source, as
/// `pimdir queue list` prints them (pimdir STORAGE §15.4).
pub fn refused_rows(pim: &PimdirPimSession, mailbox: &str) -> Result<Vec<PimdirQueueRefused>> {
    let collection = pim.hub_id(mailbox).map_err(pimdir_failure)?;
    collection_refusals(pim, collection)
}

/// The refusals standing in `collection`, an id the store lists, read
/// without resolving it again.
fn collection_refusals(
    pim: &PimdirPimSession,
    collection: String,
) -> Result<Vec<PimdirQueueRefused>> {
    let refusals = pim
        .reader
        .refusals(&collection)
        .map_err(pimdir_error)
        .with_context(|| format!("Read the refusals of pimdir mailbox `{collection}`"))?;

    Ok(refusals
        .into_iter()
        .map(|refusal| PimdirQueueRefused {
            collection: collection.clone(),
            item_id: refusal.seq.to_string(),
            source: refusal.source,
            reason: refusal.reason,
            refused_at: refusal.refused_at,
        })
        .collect())
}

/// The mailbox's parked rows, any action kind, in append order, as
/// `pimdir queue list` prints them.
pub fn parked_rows(pim: &PimdirPimSession, mailbox: &str) -> Result<Vec<PimdirQueueRow>> {
    let parked = parked_actions(pim, mailbox)?;
    let identity = pim.store_identity().map_err(pimdir_failure)?;

    Ok(parked
        .into_iter()
        .map(|parked| {
            let addressed = action_from_payload(&parked.action, &parked.payload)
                .map(|action| addressed(pim, &parked.collection, &action))
                .unwrap_or_default();

            PimdirQueueRow {
                row: parked.id,
                handle: handle(&identity, parked.id),
                unconfirmed: parked.unconfirmed().is_some(),
                kind: parked.action,
                collection: parked.collection,
                link_id: addressed.link_id,
                item_id: addressed.item_id,
                producer: parked.producer,
                queued_at: parked.created_at,
                attempts: u64::try_from(parked.attempts).unwrap_or_default(),
                error: Some(parked.error),
                subject: addressed.subject,
            }
        })
        .collect())
}

/// The item `seq` of `collection` as committed, which a pending move or
/// removal takes out of the overlaid read.
fn committed_item(pim: &PimdirPimSession, collection: &str, seq: i64) -> Option<PimdirItem> {
    let reader = PimdirReader::open(&pim.root).ok()?;
    reader.get_item(collection, seq).ok().flatten()
}

/// What a row holding `action` addresses: a creation's link id or the
/// target's public id, and a subject from the pinned body or target.
///
/// A parked `submit` names no body, its payload's subject standing in.
fn addressed(pim: &PimdirPimSession, collection: &str, action: &PimdirAction) -> Addressed {
    let pinned = |hash: &PimdirHash| {
        let body = pim.blobs.get(hash).ok().flatten()?;
        let summary = mail::derive(&body).summary;
        mail_summary(summary.as_ref()).map(|mail| mail.subject.clone())
    };

    let stored = |seq: i64| {
        let item = pim
            .reader
            .get_item(collection, seq)
            .ok()
            .flatten()
            .or_else(|| committed_item(pim, collection, seq));
        let subject = item
            .and_then(|item| mail_summary(item.summary.as_ref()).map(|mail| mail.subject.clone()));

        Addressed {
            item_id: Some(seq.to_string()),
            subject,
            ..Default::default()
        }
    };

    match action {
        PimdirAction::Add {
            link_id, object, ..
        } => Addressed {
            link_id: link_id.as_ref().map(|id| id.0.clone()),
            subject: object.as_ref().and_then(pinned),
            ..Default::default()
        },
        PimdirAction::Update { seq, object, .. } => {
            let addressed = stored(*seq);

            Addressed {
                subject: pinned(object).or(addressed.subject),
                ..addressed
            }
        }
        PimdirAction::SetFlags { seq, .. }
        | PimdirAction::Remove { seq, .. }
        | PimdirAction::Move { seq, .. }
        | PimdirAction::Copy { seq, .. }
        | PimdirAction::SetProperty { seq, .. } => stored(*seq),
        PimdirAction::Unknown {
            kind,
            payload,
            object_hash,
        } if kind == intent::SUBMIT => {
            let declared = || PimdirSubmit::from_payload(payload).ok()?.subject;

            Addressed {
                subject: object_hash.as_ref().and_then(pinned).or_else(declared),
                ..Default::default()
            }
        }
        PimdirAction::SetPerformer { .. } | PimdirAction::Unknown { .. } => Addressed::default(),
    }
}

/// Stages a flag op as io-pimdir's session does, an id the mailbox does
/// not hold skipped with a warning.
pub fn stage_flags(
    pim: &PimdirPimSession,
    mailbox: &str,
    ids: &[&str],
    flags: &[Flag],
    op: FlagOp,
) -> Result<Vec<PimdirFlagged>> {
    let flags = Vec::from_iter(flags.iter().map(|flag| PimFlag::from_raw(flag.raw())));
    let op = match op {
        FlagOp::Add => PimFlagOp::Add,
        FlagOp::Remove => PimFlagOp::Remove,
        FlagOp::Set => PimFlagOp::Set,
    };
    let staged = pim.stage_flags(mailbox, ids, &flags, op);
    let (staged, errors) = staged.map_err(pimdir_failure)?;

    for (id, _) in errors {
        let id = id.unwrap_or_default();
        warn!("Message `{id}` not found in `{mailbox}`, skipped");
    }

    Ok(staged)
}

/// The flags a message carries as the store shows it, staged changes
/// folded in, or `None` when the store never read them.
pub fn read_flags(pim: &PimdirPimSession, mailbox: &str, id: &str) -> Result<Option<Vec<String>>> {
    let collection = pim.hub_id(mailbox).map_err(pimdir_failure)?;
    let Some(item) = pim.item(&collection, id).map_err(pimdir_failure)? else {
        bail!("Message `{id}` not found in `{collection}`");
    };
    Ok(item.flags.known().map(|set| set.iter().cloned().collect()))
}

/// Where the row `handle` names stands (pimdir STORAGE §15.4), reset when
/// of another store.
///
/// A row of another account's or app's collection reads as unknown, one
/// applied on a collection gone since as applied.
pub fn queue_row(
    pim: &PimdirPimSession,
    handle: &PimdirActionHandle,
) -> Result<PimdirActionStatus> {
    let status = pim
        .reader
        .action_status(handle)
        .map_err(pimdir_error)
        .with_context(|| format!("Read queue row {handle}"))?;
    let collection = match &status {
        PimdirActionStatus::Pending { collection, .. }
        | PimdirActionStatus::Parked { collection, .. }
        | PimdirActionStatus::Unconfirmed { collection, .. }
        | PimdirActionStatus::Applied {
            collection: Some(collection),
            ..
        } => collection,
        PimdirActionStatus::Applied {
            collection: None, ..
        }
        | PimdirActionStatus::Unknown
        | PimdirActionStatus::Reset => return Ok(status),
    };

    let ours = pim
        .mail_collections()
        .map_err(pimdir_failure)?
        .iter()
        .any(|ours| &ours.id == collection);
    Ok(if ours {
        status
    } else {
        PimdirActionStatus::Unknown
    })
}

/// The row `handle` names as `pimdir queue list` prints it, while `status`
/// holds it queued; `None` once applied or gone.
pub fn listed_row(
    pim: &PimdirPimSession,
    handle: &PimdirActionHandle,
    status: &PimdirActionStatus,
) -> Result<Option<PimdirQueueRow>> {
    let rows = match status {
        PimdirActionStatus::Pending { collection, .. } => queued_rows(pim, collection)?.value,
        PimdirActionStatus::Parked { collection, .. }
        | PimdirActionStatus::Unconfirmed { collection, .. } => parked_rows(pim, collection)?,
        _ => return Ok(None),
    };

    Ok(rows.into_iter().find(|row| row.row == handle.id))
}

/// The mailbox's parked rows in append order, left to an operator (pimdir
/// STORAGE §15.3) and shown by no other listing.
pub fn parked_actions(pim: &PimdirPimSession, mailbox: &str) -> Result<Vec<PimdirParkedAction>> {
    let collection = pim.hub_id(mailbox).map_err(pimdir_failure)?;
    let parked = pim
        .reader
        .parked_actions()
        .map_err(pimdir_error)
        .with_context(|| format!("List parked actions in `{mailbox}`"))?;

    Ok(parked
        .into_iter()
        .filter(|parked| parked.collection == collection)
        .collect())
}

/// The messages of `collection` holding a local body, of its `total`.
///
/// The store's bodiless count reads committed rows only, so it serves only
/// where the overlay is quiet; elsewhere the items are walked.
fn count_bodies(pim: &PimdirPimSession, collection: &str, total: u64) -> Result<u64> {
    let quiet = pim.overlay_quiet(collection).map_err(pimdir_failure)?;

    if quiet {
        let coverage = pim
            .reader
            .search_coverage(&[collection], None, None)
            .map_err(pimdir_error)
            .with_context(|| format!("Count the bodies of `{collection}`"))?;
        let bodiless: u64 = coverage.local.kinds.values().map(|k| k.bodiless).sum();
        return Ok(total.saturating_sub(bodiless));
    }

    let mut hydrated = 0;
    let walked = pim.walk(collection, None, false, SCAN_BATCH, |item| {
        hydrated += u64::from(item.object.is_some());
        ControlFlow::Continue(SCAN_BATCH)
    });
    walked.map_err(pimdir_failure)?;
    Ok(hydrated)
}

/// What the store holds of the account, as `pimdir status` reports it,
/// local bodies counted off the summaries, no body opened.
pub fn status(pim: &PimdirPimSession) -> Result<PimdirStatusOutput> {
    let accounts = pim
        .reader
        .list_accounts()
        .map_err(pimdir_error)
        .context("List the pimdir store accounts")?;
    let mut collections = pim.mail_collections().map_err(pimdir_failure)?;
    collections.sort_by(|a, b| a.id.cmp(&b.id));

    let mut mailboxes = Vec::new();
    let mut refused = Vec::new();

    for collection in &collections {
        let id = collection.id.as_str();
        refused.extend(
            collection_refusals(pim, collection.id.clone())?
                .into_iter()
                .map(|row| PimdirRefusedStatus {
                    mailbox_id: row.collection,
                    item_id: row.item_id,
                    source: row.source,
                    reason: row.reason,
                    refused_at: row.refused_at,
                }),
        );

        let total = pim.count_items(id).map_err(pimdir_failure)?;
        let hydrated = count_bodies(pim, id, total)?;
        let queued = pim
            .reader
            .pending_actions(id)
            .map_err(pimdir_error)
            .with_context(|| format!("List queued messages in `{id}`"))?
            .iter()
            .filter(|queued| is_queued_mail(&queued.action))
            .count();

        mailboxes.push(PimdirMailboxStatus {
            id: collection.id.clone(),
            name: match collection.name.is_empty() {
                true => collection.id.clone(),
                false => collection.name.clone(),
            },
            total,
            hydrated,
            queued: u64::try_from(queued).unwrap_or_default(),
        });
    }

    let identity = pim.store_identity().map_err(pimdir_failure)?;
    let parked = pim
        .reader
        .parked_actions()
        .map_err(pimdir_error)
        .context("List parked actions")?
        .into_iter()
        .filter(|parked| collections.iter().any(|c| c.id == parked.collection))
        .map(|parked| PimdirParkedStatus {
            row: parked.id,
            handle: handle(&identity, parked.id),
            mailbox_id: parked.collection,
            kind: parked.action,
            error: parked.error,
        })
        .collect();

    Ok(PimdirStatusOutput {
        name: String::new(),
        account: pim.account(PimDomain::Mail).map_err(pimdir_failure)?,
        accounts,
        mailboxes,
        parked,
        refused,
    })
}

/// The handle of the row `id` of the store `identity`, as `pimdir queue
/// list` and `pimdir status` print it.
pub fn handle(identity: &PimdirStoreIdentity, id: i64) -> String {
    PimdirActionHandle {
        id,
        store: Some(identity.clone()),
    }
    .to_string()
}

/// Why a pending row's payload does not decode, `None` for one that does
/// or that names an action no schema here knows (pimdir STORAGE §15.3).
fn undecodable(action: &PimdirAction) -> Option<PimdirActionError> {
    let PimdirAction::Unknown { kind, payload, .. } = action else {
        return None;
    };
    match payload_outcome(kind, payload) {
        PimdirPayloadOutcome::Malformed => action_from_payload(kind, payload).err(),
        PimdirPayloadOutcome::Valid | PimdirPayloadOutcome::Unknown => None,
    }
}

/// Whether a queued action is a message waiting for a public id: a create,
/// or a send the owner performs.
fn is_queued_mail(action: &PimdirAction) -> bool {
    match action {
        PimdirAction::Add { .. } => true,
        PimdirAction::Unknown { kind, .. } => kind == intent::SUBMIT,
        _ => false,
    }
}

/// What a queue row addresses, as `pimdir queue list` prints it.
#[derive(Clone, Debug, Default)]
struct Addressed {
    /// The link id of the message the row creates.
    link_id: Option<String>,
    /// The public id of the stored message the row acts on.
    item_id: Option<String>,
    /// The subject of the body the row pins, else of the message it acts
    /// on.
    subject: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::{fs, ops::ControlFlow};

    use io_pim::capability::{PimCapability, PimDomain};
    use io_pim_backends::BackendKind;
    use io_pimdir::{
        capability,
        client::{
            pim::{MAIL_KIND, PimdirPimSession, SCAN_BATCH},
            producer::{PimdirActionStatus, PimdirParkedAction},
            reader::PimdirItem,
        },
        codec::{PimdirAction, PimdirActionHandle},
        collection::PimdirCollectionId,
        intent::{self, PimdirSubmit},
        object::PimdirHash,
        placement::{PimdirFlags, PimdirLevel, PimdirLinkId},
        summary::{
            PimdirAddress, PimdirSummary,
            mail::{self, PimdirMailSummary},
        },
    };
    use rusqlite::params;
    use serde_json::json;

    use crate::{
        config::{pim::pimdir_config, pimdir::PimdirConfig},
        error::{code::ErrorCode, pimdir::pimdir_failure},
        pimdir::{
            queue::list::{PimdirQueueRefused, PimdirQueueRow},
            raw::{cancel_queued, named, set_performer},
            status::PimdirStatusOutput,
            store::{
                Addressed, addressed, listed_row, parked_actions, parked_rows, queue_row,
                queued_rows, refused_rows, stage_flags, status,
            },
        },
        session::Session,
        unified::{
            email::{
                flag::{Flag, FlagOp},
                outcome::Outcome,
            },
            run::unified,
        },
    };

    /// The raw commands' reads as methods of the session they read, so the
    /// tests read as the commands call them.
    trait Raw {
        fn queued_rows(&self, mailbox: &str) -> anyhow::Result<Outcome<Vec<PimdirQueueRow>>>;
        fn refused_rows(&self, mailbox: &str) -> anyhow::Result<Vec<PimdirQueueRefused>>;
        fn parked_rows(&self, mailbox: &str) -> anyhow::Result<Vec<PimdirQueueRow>>;
        fn parked_actions(&self, mailbox: &str) -> anyhow::Result<Vec<PimdirParkedAction>>;
        fn queue_row(&self, handle: &PimdirActionHandle) -> anyhow::Result<PimdirActionStatus>;
        fn listed_row(
            &self,
            handle: &PimdirActionHandle,
            status: &PimdirActionStatus,
        ) -> anyhow::Result<Option<PimdirQueueRow>>;
        fn status(&self) -> anyhow::Result<PimdirStatusOutput>;
        fn cancel_queued(&self, handle: &PimdirActionHandle) -> anyhow::Result<String>;
        fn named(&self, given: &PimdirActionHandle) -> anyhow::Result<PimdirActionHandle>;
        fn set_performer(&self, capability: &str, source: Option<&str>) -> anyhow::Result<()>;
        fn addressed(&self, collection: &str, action: &PimdirAction) -> Addressed;
    }

    impl Raw for PimdirPimSession {
        fn queued_rows(&self, mailbox: &str) -> anyhow::Result<Outcome<Vec<PimdirQueueRow>>> {
            queued_rows(self, mailbox)
        }

        fn refused_rows(&self, mailbox: &str) -> anyhow::Result<Vec<PimdirQueueRefused>> {
            refused_rows(self, mailbox)
        }

        fn parked_rows(&self, mailbox: &str) -> anyhow::Result<Vec<PimdirQueueRow>> {
            parked_rows(self, mailbox)
        }

        fn parked_actions(&self, mailbox: &str) -> anyhow::Result<Vec<PimdirParkedAction>> {
            parked_actions(self, mailbox)
        }

        fn queue_row(&self, handle: &PimdirActionHandle) -> anyhow::Result<PimdirActionStatus> {
            queue_row(self, handle)
        }

        fn listed_row(
            &self,
            handle: &PimdirActionHandle,
            status: &PimdirActionStatus,
        ) -> anyhow::Result<Option<PimdirQueueRow>> {
            listed_row(self, handle, status)
        }

        fn status(&self) -> anyhow::Result<PimdirStatusOutput> {
            status(self)
        }

        fn cancel_queued(&self, handle: &PimdirActionHandle) -> anyhow::Result<String> {
            cancel_queued(self, handle)
        }

        fn named(&self, given: &PimdirActionHandle) -> anyhow::Result<PimdirActionHandle> {
            named(self, given)
        }

        fn set_performer(&self, capability: &str, source: Option<&str>) -> anyhow::Result<()> {
            set_performer(self, capability, source)
        }

        fn addressed(&self, collection: &str, action: &PimdirAction) -> Addressed {
            addressed(self, collection, action)
        }
    }

    /// Opens the session Himalaya opens on the store `config` names, its
    /// failures worded as Himalaya reports them.
    fn open(config: PimdirConfig) -> anyhow::Result<PimdirPimSession> {
        PimdirPimSession::open(&pimdir_config(&config)).map_err(pimdir_failure)
    }

    /// Every item of `collection`, overlay applied, in store order.
    fn scan_items(client: &PimdirPimSession, collection: &str) -> anyhow::Result<Vec<PimdirItem>> {
        let mut items = Vec::new();
        let walked = client.walk(collection, None, false, SCAN_BATCH, |item| {
            items.push(item);
            ControlFlow::Continue(SCAN_BATCH)
        });
        walked.map_err(pimdir_failure)?;
        Ok(items)
    }

    fn known(flags: &[&str]) -> PimdirFlags {
        PimdirFlags::from_iter(flags.iter().copied())
    }

    fn person(address: &str, name: Option<&str>) -> PimdirAddress {
        PimdirAddress {
            address: address.into(),
            name: name.map(String::from),
        }
    }

    /// A queued add's row takes its subject from the pinned body and names
    /// the receipt's link id, with no placeholder for the missing id.
    #[test]
    fn a_queued_creation_names_its_link_id_and_its_subject() {
        let (_dir, client) = sent_store();
        let body = b"Message-ID: <draft@x.org>\r\nSubject: Re: lunch\r\n\r\nbody";
        let staged = client.add_message("imap/Sent", &[], body).unwrap();

        let rows = client.queued_rows("imap/Sent").unwrap().value;

        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].row, staged.queue_id.id);
        assert_eq!(rows[0].kind, "add");
        assert_eq!(rows[0].collection, "imap/Sent");
        assert_eq!(rows[0].link_id.as_deref(), Some("draft@x.org"));
        assert_eq!(rows[0].item_id, None);
        assert_eq!(rows[0].subject.as_deref(), Some("Re: lunch"));
        assert_eq!((rows[0].attempts, rows[0].unconfirmed), (0, false));
        assert_eq!(rows[0].error, None);
    }

    /// An undecodable pending row is one item error named by its handle,
    /// coded by io-pimdir, the mailbox's other rows still listed.
    #[test]
    fn an_undecodable_row_is_an_item_error_the_others_listed() {
        let (dir, client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();
        let other = b"Message-ID: <d2@x.org>\r\nSubject: other\r\n\r\nhello";
        client.add_message("imap/Sent", &[], other).unwrap();

        let conn = rusqlite::Connection::open(dir.path().join("pimdir.db")).unwrap();
        let update = "UPDATE queue SET payload = '{' WHERE id = ?1";
        conn.execute(update, [staged.queue_id.id]).unwrap();
        drop(conn);

        let queued = client.queued_rows("imap/Sent").unwrap();
        assert_eq!(queued.value.len(), 1, "{:?}", queued.value);
        assert_eq!(queued.value[0].subject.as_deref(), Some("other"));
        assert_eq!(queued.errors.len(), 1, "{:?}", queued.errors);
        let handle = staged.queue_id.to_string();
        assert_eq!(queued.errors[0].id.as_deref(), Some(handle.as_str()));
        assert_eq!(queued.errors[0].code, Some(ErrorCode::ActionMalformed));
    }

    /// A row acting on a stored message names it by its public id, its
    /// subject `null` when the store holds no such message.
    #[test]
    fn a_row_acting_on_a_message_names_its_public_id() {
        let (_dir, client) = sent_store();
        let removal = PimdirAction::Remove {
            seq: 42,
            if_match: None,
            resolves: None,
        };

        let addressed = client.addressed("imap/Sent", &removal);

        assert_eq!(addressed.item_id.as_deref(), Some("42"));
        assert_eq!(addressed.link_id, None);
        assert_eq!(addressed.subject, None);
    }

    /// A bare `pimdir queue list` covers the whole account, a queued send
    /// included; `--mailbox` narrows it to one mailbox.
    #[test]
    fn the_queue_list_covers_the_account_unless_narrowed() {
        use clap::Parser;
        use pimalaya_cli::printer::CapturePrinter;

        use crate::{account::Account, pimdir::queue::list::PimdirQueueListCommand};

        let (dir, mut client) = sent_store();
        let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        store.ensure_collection("imap/INBOX", MAIL_KIND).unwrap();
        drop(store);
        syncs(dir.path());
        client.send_message(Some("imap/Sent"), RAW, false).unwrap();

        let list = |client: &mut PimdirPimSession, args: &[&str]| {
            let command = PimdirQueueListCommand::try_parse_from(args).unwrap();
            let mut printer = CapturePrinter::default();
            let mut account = Account::default();
            command.execute(&mut printer, &mut account, client).unwrap();
            printer.into_single().unwrap()
        };

        let all = list(&mut client, &["list"]);
        assert_eq!(all["actions"][0]["kind"], "submit", "{all}");
        assert_eq!(all["actions"][0]["collection"], "imap/Sent", "{all}");

        let inbox = list(&mut client, &["list", "-m", "imap/INBOX"]);
        assert_eq!(inbox["actions"], json!([]), "{inbox}");
    }

    /// A store holding one mail collection, `imap/Sent`, and the client
    /// reading it.
    fn sent_store() -> (tempfile::TempDir, PimdirPimSession) {
        let dir = tempfile::tempdir().unwrap();
        let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        store.ensure_collection("imap/Sent", MAIL_KIND).unwrap();
        drop(store);

        let config = PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        };
        (dir, open(config).unwrap())
    }

    const RAW: &[u8] = b"From: a@x.org\r\nTo: b@y.org\r\nBcc: c@y.org\r\nSubject: hi\r\n\r\nhello";

    #[test]
    fn a_sent_message_is_one_submit_row_with_its_envelope() {
        let (dir, client) = sent_store();
        syncs(dir.path());

        client.send_message(Some("imap/Sent"), RAW, false).unwrap();

        let pending = client.reader.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 1);
        let PimdirAction::Unknown {
            kind,
            payload,
            object_hash,
        } = &pending[0].action
        else {
            panic!("expected a submit intent, got {:?}", pending[0].action);
        };
        assert_eq!(kind, intent::SUBMIT);

        let hash = object_hash.as_ref().unwrap();
        let json: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(
            json,
            json!({
                "v": 1,
                "source": "imap",
                "from": "a@x.org",
                "rcpts": ["b@y.org", "c@y.org"],
                "subject": "hi",
            })
        );
        assert_eq!(
            PimdirSubmit::from_payload(payload).unwrap(),
            PimdirSubmit {
                source: "imap".into(),
                from: "a@x.org".into(),
                rcpts: vec!["b@y.org".into(), "c@y.org".into()],
                subject: Some("hi".into()),
                copy: None,
            }
        );

        assert_eq!(client.blobs.get(hash).unwrap().as_deref(), Some(RAW));

        let queued = client.queued_rows("imap/Sent").unwrap().value;
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].row, pending[0].id);
        assert_eq!(queued[0].kind, "submit");
        assert_eq!(queued[0].collection, "imap/Sent");
        assert_eq!(queued[0].link_id, None);
        assert_eq!(queued[0].item_id, None);
        assert_eq!(queued[0].subject.as_deref(), Some("hi"));
        assert_eq!(queued[0].error, None);
    }

    const DRAFT: &[u8] =
        b"Message-ID: <d1@x.org>\r\nFrom: a@x.org\r\nTo: b@y.org\r\nSubject: hi\r\n\r\nhello";

    #[test]
    fn a_queue_row_is_pending_then_unknown_once_cancelled() {
        let (_dir, client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();

        let PimdirActionStatus::Pending {
            collection, kind, ..
        } = client.queue_row(&staged.queue_id).unwrap()
        else {
            panic!("expected a pending row");
        };
        assert_eq!(collection, "imap/Sent");
        assert_eq!(kind, "add");

        assert_eq!(client.cancel_queued(&staged.queue_id).unwrap(), "add");
        assert_eq!(
            client.queue_row(&staged.queue_id).unwrap(),
            PimdirActionStatus::Unknown
        );
    }

    /// A pending move names its message's subject, which the queue overlay
    /// already takes out of the mailbox the row is queued on.
    #[test]
    fn a_pending_move_names_its_subject() {
        let (dir, client) = sent_store();
        let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        store.ensure_collection("imap/Trash", MAIL_KIND).unwrap();
        drop(store);
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();
        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 1);
        drop(owner);
        let PimdirActionStatus::Applied { seq: Some(seq), .. } =
            client.queue_row(&staged.queue_id).unwrap()
        else {
            panic!("expected an applied add");
        };

        let id = seq.to_string();
        client
            .move_messages("imap/Sent", "imap/Trash", &[id.as_str()])
            .unwrap();

        let rows = client.queued_rows("imap/Sent").unwrap().value;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].kind, "move");
        assert_eq!(rows[0].item_id.as_deref(), Some(id.as_str()));
        assert_eq!(rows[0].subject.as_deref(), Some("hi"));
    }

    /// A queued `set-property` names its message in `queue list`, reads
    /// pending in `queue show`, and `queue cancel` drops it.
    #[test]
    fn a_set_property_row_names_its_message() {
        use clap::Parser;
        use pimalaya_cli::printer::CapturePrinter;

        use crate::{
            account::Account,
            pimdir::queue::{
                cancel::PimdirQueueCancelCommand, list::PimdirQueueListCommand,
                show::PimdirQueueShowCommand,
            },
        };

        let (dir, mut client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();
        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 1);
        drop(owner);
        let PimdirActionStatus::Applied { seq: Some(seq), .. } =
            client.queue_row(&staged.queue_id).unwrap()
        else {
            panic!("expected an applied add");
        };

        let mut producer =
            io_pimdir::client::producer::PimdirProducer::open(dir.path(), "labeller").unwrap();
        let labelled = PimdirAction::SetProperty {
            seq,
            key: "pimdir/label".into(),
            add: vec!["todo".into()],
            remove: Vec::new(),
        };
        let row = producer
            .enqueue("imap/Sent", &labelled, None)
            .unwrap()
            .handle
            .id
            .to_string();
        drop(producer);

        let mut account = Account::default();
        let mut run = |args: &[&str], client: &mut PimdirPimSession| {
            let mut printer = CapturePrinter::default();
            match args[0] {
                "list" => PimdirQueueListCommand::try_parse_from(args)
                    .unwrap()
                    .execute(&mut printer, &mut account, client),
                "show" => PimdirQueueShowCommand::try_parse_from(args)
                    .unwrap()
                    .execute(&mut printer, client),
                _ => PimdirQueueCancelCommand::try_parse_from(args)
                    .unwrap()
                    .execute(&mut printer, client),
            }
            .unwrap();
            printer.into_single().unwrap()
        };

        let listed = run(&["list"], &mut client);
        let action = &listed["actions"][0];
        assert_eq!(action["kind"], "set-property", "{listed}");
        assert_eq!(action["itemId"], seq.to_string(), "{listed}");
        assert_eq!(action["subject"], "hi", "{listed}");

        let shown = run(&["show", &row], &mut client);
        assert_eq!(shown["state"], "pending", "{shown}");
        assert_eq!(shown["kind"], "set-property", "{shown}");

        let cancelled = run(&["cancel", "--yes", &row], &mut client);
        assert_eq!(cancelled["kind"], "set-property", "{cancelled}");
        let listed = run(&["list"], &mut client);
        assert_eq!(listed["actions"], json!([]), "{listed}");
    }

    /// A receipt names its row under the store's identity (pimdir STORAGE
    /// §4.5), and the bare id `queue list` prints is taken all the same.
    #[test]
    fn a_receipt_handle_names_the_store_and_a_bare_id_still_cancels() {
        let (_dir, client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();

        let printed = staged.queue_id.to_string();
        assert!(staged.queue_id.store.is_some(), "{printed}");
        assert_eq!(
            printed.parse::<PimdirActionHandle>().unwrap(),
            staged.queue_id
        );

        let bare = PimdirActionHandle::from(staged.queue_id.id);
        assert_eq!(client.cancel_queued(&bare).unwrap(), "add");
    }

    /// A receipt's row and handle are those `queue list` prints, and
    /// `queue show` given the bare id prints the same pair.
    #[test]
    fn a_listed_row_carries_the_receipt_row_and_handle() {
        use crate::pimdir::queue::show::PimdirQueueShowOutput;

        let (_dir, client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();
        let handle = staged.queue_id.to_string();

        let rows = client.queued_rows("imap/Sent").unwrap().value;
        assert_eq!(
            (rows[0].row, rows[0].handle.as_str()),
            (staged.queue_id.id, handle.as_str())
        );

        let bare = PimdirActionHandle::from(staged.queue_id.id);
        let named = client.named(&bare).unwrap();
        let status = client.queue_row(&bare).unwrap();
        let listed = client.listed_row(&named, &status).unwrap();
        let shown = PimdirQueueShowOutput::new(&named, status, listed).unwrap();
        assert_eq!((shown.row, shown.handle), (staged.queue_id.id, handle));
    }

    /// A handle another store answered, a copy restored since, is refused
    /// `store-reset` and the row its id names is left queued.
    #[test]
    fn a_handle_of_another_store_is_refused_as_reset() {
        let (dir, client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();
        let mut other = staged.queue_id.clone();
        if let Some(store) = other.store.as_mut() {
            store.incarnation += 1;
        }

        assert_eq!(client.queue_row(&other).unwrap(), PimdirActionStatus::Reset);
        let err = client.cancel_queued(&other).unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::StoreReset),
            "{err:#}"
        );
        let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        assert_eq!(store.pending_actions("imap/Sent").unwrap().len(), 1);
    }

    /// A row another app queued on the account's address book reads as
    /// unknown, neither shown nor cancelled, each app keeping to its kind.
    #[test]
    fn a_queue_row_of_another_kind_is_unknown() {
        let (dir, client) = sent_store();
        let card = b"BEGIN:VCARD\r\nVERSION:4.0\r\nUID:u1\r\nFN:A\r\nEND:VCARD\r\n";
        let row = {
            let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
            store
                .ensure_collection("carddav/contacts", "text/vcard")
                .unwrap();
            drop(store);
            client
                .producer(PimDomain::Mail)
                .unwrap()
                .enqueue_with_body("carddav/contacts", card, |hash| PimdirAction::Add {
                    link_id: Some(PimdirLinkId("u1".into())),
                    flags: Default::default(),
                    object: Some(hash),
                    supersedes: None,
                })
                .unwrap()
                .handle
                .id
        };

        assert_eq!(
            client.queue_row(&row.into()).unwrap(),
            PimdirActionStatus::Unknown
        );
        let err = client.cancel_queued(&row.into()).unwrap_err().to_string();
        assert!(err.contains("No queued action"), "{err}");

        let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        assert_eq!(store.pending_actions("carddav/contacts").unwrap().len(), 1);
    }

    /// A cancel refuses a store another draft wrote, its stamp and queue
    /// left as they are, never reconciled.
    #[test]
    fn a_cancel_leaves_a_store_of_another_draft_alone() {
        let (dir, client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();
        stamp_format(dir.path(), "storage-draft-11");

        let err = client.cancel_queued(&staged.queue_id).unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::StoreVersion),
            "{err:#}"
        );
        assert!(
            format!("{err:#}").contains("move its directory aside"),
            "{err:#}"
        );
        let db = rusqlite::Connection::open(dir.path().join("pimdir.db")).unwrap();
        let (version, queued): (String, i64) = db
            .query_row(
                "SELECT format_version, (SELECT count(*) FROM queue WHERE id = ?1) \
                 FROM store_meta",
                [staged.queue_id.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            version, "storage-draft-11",
            "the cancel restamped the store"
        );
        assert_eq!(queued, 1, "the cancel dropped the row");
    }

    /// A cancel while a sync owns the store is refused at once, coded so a
    /// caller retries rather than reports a loss.
    #[test]
    fn a_cancel_during_a_sync_is_refused_as_owned() {
        let (dir, client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();
        let sync = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.path().join("owner.lock"))
            .unwrap();
        sync.lock().unwrap();

        let err = client.cancel_queued(&staged.queue_id).unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::StoreOwned),
            "{err:#}"
        );
    }

    /// Stamps the store in `dir` as a draft of the format wrote it, as a
    /// store a 0.x neverest left.
    fn stamp_format(dir: &std::path::Path, version: &str) {
        let db = rusqlite::Connection::open(dir.join("pimdir.db")).unwrap();
        db.execute(
            "UPDATE store_meta SET format_version = ?1 WHERE id = 1",
            [version],
        )
        .unwrap();
    }

    /// Stamps the store in `dir` as release `version` wrote it, reading
    /// it taking schema version `read` and enqueueing `produce`.
    fn stamp_release(dir: &std::path::Path, version: i64, read: i64, produce: i64) {
        let db = rusqlite::Connection::open(dir.join("pimdir.db")).unwrap();
        db.execute(
            "UPDATE store_meta SET format_version = ?1, version = ?2, \
             read_version = ?3, produce_version = ?4 WHERE id = 1",
            params![format!("storage-v{version}"), version, read, produce],
        )
        .unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
    }

    /// A draft's store, or a later one Himalaya cannot read, is refused
    /// `store-version` in the shared wording, and never deleted.
    #[test]
    fn a_store_of_another_version_is_refused_saying_which_is_earlier() {
        for (version, asks) in [
            ("storage-draft-11", "move its directory aside"),
            ("storage-draft-17", "move its directory aside"),
            ("storage-draft-99", "move its directory aside"),
            ("storage-v2", "upgrade himalaya"),
        ] {
            let (dir, _client) = sent_store();
            match version.strip_prefix("storage-v") {
                Some(major) => {
                    let major = major.parse().unwrap();
                    stamp_release(dir.path(), major, major, major);
                }
                None => stamp_format(dir.path(), version),
            }

            let err = open(PimdirConfig {
                root: dir.path().to_path_buf(),
                account: None,
            })
            .err()
            .unwrap();

            assert_eq!(
                pimalaya_cli::error::code_of::<ErrorCode>(&err),
                Some(ErrorCode::StoreVersion),
                "{err:#}"
            );
            let err = format!("{err:#}");
            assert!(err.contains(version), "{err}");
            assert!(err.contains(io_pimdir::sql::FORMAT_VERSION), "{err}");
            assert!(err.contains(asks), "{err}");
            assert!(!err.contains("delete"), "{err}");
        }
    }

    /// A later release's store opens while its `read_version` is at most
    /// Himalaya's, judged by `store_meta` alone (pimdir STORAGE §4.2).
    #[test]
    fn a_later_store_himalaya_still_reads_opens() {
        let (dir, _client) = sent_store();
        stamp_release(dir.path(), 2, 1, 1);

        let client = open(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        });

        assert!(client.is_ok(), "{:#}", client.err().unwrap());
    }

    #[test]
    fn a_database_another_program_wrote_is_refused_as_foreign() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pimdir.db");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE notes (body TEXT)").unwrap();
        drop(db);
        #[cfg(unix)]
        for (path, mode) in [(dir.path(), 0o700), (path.as_path(), 0o600)] {
            std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode))
                .unwrap();
        }

        let err = open(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .err()
        .unwrap();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::StoreForeign),
            "{err:#}"
        );
    }

    /// A store of this version whose schema lacks a canonical table is
    /// refused as corrupt, never reshaped nor deleted.
    #[test]
    fn a_damaged_store_is_refused_as_corrupt() {
        let (dir, _client) = sent_store();
        let db = rusqlite::Connection::open(dir.path().join("pimdir.db")).unwrap();
        db.execute_batch("DROP TABLE summary_value").unwrap();
        drop(db);

        let err = open(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .err()
        .unwrap();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::StoreCorrupt),
            "{err:#}"
        );
        assert!(!format!("{err:#}").contains("delete"), "{err:#}");
    }

    /// A store another user can read is refused before anything in it is
    /// read, saying to restrict it.
    #[cfg(unix)]
    #[test]
    fn a_store_others_can_read_is_refused_as_exposed() {
        use std::os::unix::fs::PermissionsExt;

        let (dir, _client) = sent_store();
        std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(0o755)).unwrap();

        let err = open(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .err()
        .unwrap();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::StoreExposed),
            "{err:#}"
        );
        assert!(format!("{err:#}").contains("chmod 700"), "{err:#}");
    }

    /// A store two accounts share, `work` and `home`, each holding one
    /// mailbox, and a client reading each.
    fn shared_store() -> (tempfile::TempDir, PimdirPimSession, PimdirPimSession) {
        let dir = tempfile::tempdir().unwrap();
        for account in ["work", "home"] {
            io_pimdir::client::PimdirStore::open(dir.path())
                .unwrap()
                .for_account(account)
                .ensure_collection(format!("{account}/INBOX"), MAIL_KIND)
                .unwrap();
        }

        let client = |account: &str| {
            open(PimdirConfig {
                root: dir.path().to_path_buf(),
                account: Some(account.into()),
            })
            .unwrap()
        };
        let (work, home) = (client("work"), client("home"));
        (dir, work, home)
    }

    #[test]
    fn a_cancel_refuses_another_accounts_row() {
        let (_dir, work, home) = shared_store();
        let staged = home.add_message("home/INBOX", &[], DRAFT).unwrap();

        let err = work.cancel_queued(&staged.queue_id).unwrap_err();

        assert!(err.to_string().contains("account"), "{err}");
        assert_eq!(home.reader.pending_actions("home/INBOX").unwrap().len(), 1);
        let ours = work.add_message("work/INBOX", &[], DRAFT).unwrap();
        assert_eq!(work.cancel_queued(&ours.queue_id).unwrap(), "add");
    }

    /// Refused as the store opens, a raw command as a unified one, before
    /// either runs.
    #[test]
    fn a_store_two_accounts_share_is_refused_without_an_account() {
        let (dir, _work, _home) = shared_store();
        let config_paths = [dir.path().join("config.toml")];
        let root = dir.path().display();
        let config = format!("[accounts.a]\ndefault = true\npimdir.root = \"{root}\"\n");
        fs::write(&config_paths[0], config).unwrap();
        let mut session = Session::new(&config_paths, None, None);

        let raw = session.raw(BackendKind::Pimdir, |_| unreachable!());
        let route = [PimCapability::EnvelopeList];
        let connected = unified(&mut session, &route, false, |client| client.connect());
        let ran = unified(&mut session, &route, false, |client| {
            client.run::<()>(&route, |_, _| unreachable!())
        });

        for refused in [raw, connected, ran] {
            let err = refused.unwrap_err();
            let code = Some(ErrorCode::StoreAccountAmbiguous);
            assert_eq!(pimalaya_cli::error::code_of::<ErrorCode>(&err), code);
            let err = err.to_string();
            assert!(err.contains("home, work"), "{err}");
            assert!(err.contains("pimdir.account"), "{err}");
        }
    }

    #[test]
    fn a_sent_message_reads_applied_once_its_sender_acknowledges_it() {
        let (dir, client) = sent_store();
        syncs(dir.path());
        let sent = client
            .send_message(Some("imap/Sent"), DRAFT, false)
            .unwrap();

        let mut owner = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        assert!(
            owner
                .acknowledge_action(sent.staged.queue_id.id, None)
                .unwrap()
        );
        drop(owner);

        let PimdirActionStatus::Applied {
            collection, seq, ..
        } = client.queue_row(&sent.staged.queue_id).unwrap()
        else {
            panic!("expected a sent row to read applied");
        };
        assert_eq!(collection.as_deref(), Some("imap/Sent"));
        assert_eq!(seq, None);
    }

    #[test]
    fn an_applied_add_names_the_seq_it_created() {
        let (dir, client) = sent_store();
        let staged = client.add_message("imap/Sent", &[], DRAFT).unwrap();

        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 1);
        drop(owner);

        let PimdirActionStatus::Applied {
            collection, seq, ..
        } = client.queue_row(&staged.queue_id).unwrap()
        else {
            panic!("expected an applied row");
        };
        assert_eq!(collection.as_deref(), Some("imap/Sent"));
        let seq = seq.expect("an add names the item it created");
        let item = client.item("imap/Sent", &seq.to_string()).unwrap().unwrap();
        assert_eq!(item.seq, seq);
    }

    /// Makes the source `imap` sync `imap/Sent`, declaring nothing, as an
    /// owner predating capabilities leaves it.
    fn syncs(dir: &std::path::Path) {
        io_pimdir::client::PimdirStore::open(dir)
            .unwrap()
            .for_source("imap")
            .unwrap()
            .write(vec![io_pimdir::change::PimdirWriteOp::SetCheckpoint {
                collection: io_pimdir::collection::PimdirCollectionId("imap/Sent".into()),
                checkpoint: io_pimdir::collection::PimdirCheckpoint(Vec::new()),
            }])
            .unwrap();
    }

    /// Declares `names` for the `imap` source syncing `imap/Sent`.
    fn declare(dir: &std::path::Path, names: &[&str]) {
        syncs(dir);
        let mut store = io_pimdir::client::PimdirStore::open(dir)
            .unwrap()
            .for_source("imap")
            .unwrap();
        let declaration: Vec<_> = names
            .iter()
            .map(|name| io_pimdir::capability::PimdirCapability {
                collection: None,
                name: name.to_string(),
                support: io_pimdir::capability::PimdirSupport::Full,
                detail: None,
            })
            .collect();
        store.declare("imap", &declaration).unwrap();
    }

    /// A chosen performer is a candidate, queued on a mailbox `pimdir
    /// queue list` reads, not on an attachments collection.
    #[test]
    fn a_performer_choice_is_a_candidate_queued_on_a_mailbox() {
        let (dir, client) = sent_store();
        declare(dir.path(), &[capability::COLLECTION_CREATE]);
        io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .ensure_collection("imap/\u{1}attachments", "application/octet-stream")
            .unwrap();

        let err = client
            .set_performer(capability::COLLECTION_DELETE, Some("imap"))
            .unwrap_err();
        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::NoPerformer),
            "{err:#}"
        );
        let err = client
            .set_performer(capability::COLLECTION_CREATE, Some("smtp"))
            .unwrap_err();
        assert!(format!("{err:#}").contains("imap"), "{err:#}");

        client
            .set_performer(capability::COLLECTION_CREATE, Some("imap"))
            .unwrap();
        client
            .set_performer(capability::COLLECTION_DELETE, None)
            .unwrap();

        let pending = client.reader.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 2, "{pending:?}");
    }

    /// Once the server renamed the mailbox, the receipt follows the
    /// collection to its new id (pimdir STORAGE Annex B.2).
    #[test]
    fn a_performed_renaming_reads_applied_under_the_new_id() {
        let (dir, client) = sent_store();
        declare(dir.path(), &[capability::COLLECTION_RENAME]);
        let renamed = client.rename_mailbox("imap/Sent", "Envoyés").unwrap();

        let mut owner = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        assert!(owner.acknowledge_action(renamed.queue_id.id, None).unwrap());
        owner
            .rename_collection("imap/Sent", "imap/Envoyés")
            .unwrap();
        drop(owner);

        let PimdirActionStatus::Applied {
            collection, seq, ..
        } = client.queue_row(&renamed.queue_id).unwrap()
        else {
            panic!("expected a performed renaming to read applied");
        };
        assert_eq!(collection.as_deref(), Some("imap/Envoyés"));
        assert_eq!(seq, None);
    }

    /// Once the server deleted the mailbox, the row still reads applied,
    /// naming no collection (pimdir STORAGE §15.4).
    #[test]
    fn a_performed_deletion_reads_applied_once_the_mailbox_left() {
        let (dir, client) = sent_store();
        declare(dir.path(), &[capability::COLLECTION_DELETE]);
        let deleted = client.delete_mailbox("imap/Sent").unwrap();

        let mut owner = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        assert!(owner.acknowledge_action(deleted.queue_id.id, None).unwrap());
        assert!(matches!(
            client.queue_row(&deleted.queue_id).unwrap(),
            PimdirActionStatus::Applied { .. }
        ));
        assert!(owner.delete_collection("imap/Sent").unwrap());
        drop(owner);

        assert!(matches!(
            client.queue_row(&deleted.queue_id).unwrap(),
            PimdirActionStatus::Applied {
                collection: None,
                ..
            }
        ));
    }

    /// One mail a seeded mailbox holds: its handle, its flags, and its
    /// summary, `None` for a row whose summary was never read.
    struct Seeded {
        handle: String,
        flags: PimdirFlags,
        summary: Option<PimdirMailSummary>,
    }

    /// `n` mails over six days of May 2026, mixing the edge cases a search
    /// pushdown must not drop: ties, undated, summaryless, flag spellings.
    fn mails(prefix: &str, n: usize) -> Vec<Seeded> {
        let words = ["release", "Invoice", "météo", "hello"];
        (0..n)
            .map(|i| {
                let date = (i % 17 != 0).then(|| {
                    format!(
                        "2026-05-{:02}T{:02}:{:02}:00Z",
                        10 + (i * 7) % 6,
                        (i * 13) % 24,
                        i % 2,
                    )
                });
                let mut flags = Vec::new();
                if i % 3 == 0 {
                    flags.push("\\Seen");
                }
                if i % 5 == 0 {
                    flags.push("\\seen");
                }
                if i % 7 == 0 {
                    flags.push("\\Flagged");
                }
                let flags = match i % 11 {
                    0 => PimdirFlags::Unknown,
                    _ => known(&flags),
                };
                let mut from = vec![person(
                    &format!("user{}@example.org", i % 5),
                    (i % 2 == 0).then_some("Alice Martin"),
                )];
                if i % 4 == 0 {
                    from.push(person("second@example.org", Some("Second")));
                }
                let summary = (i % 23 != 0).then(|| PimdirMailSummary {
                    message_id: Some(format!("{prefix}{i}@x.test")),
                    subject: format!("{} {i}", words[i % words.len()]),
                    sender: from.first().map(|from| from.address.clone()),
                    sender_name: from.first().and_then(|from| from.name.clone()),
                    date,
                    size: Some(100 + i as u64),
                    attachment: match i % 9 {
                        0 => None,
                        _ => Some(i % 2 == 0),
                    },
                    from,
                    to: vec![person("team@example.org", None)],
                    ..Default::default()
                });
                Seeded {
                    handle: format!("{prefix}{i}"),
                    flags,
                    summary,
                }
            })
            .collect()
    }

    /// Files `mails` in `collection` as the `imap` source lists them, at the
    /// `Meta` tier, in batches.
    fn seed(dir: &std::path::Path, collection: &str, mails: &[Seeded]) {
        use io_pimdir::{
            change::PimdirWriteOp,
            placement::{PimdirBase, PimdirHandle, PimdirPlacement, PimdirStatus},
        };

        let mut store = io_pimdir::client::PimdirStore::open(dir)
            .unwrap()
            .for_source("imap")
            .unwrap();
        store.ensure_collection(collection, MAIL_KIND).unwrap();
        for batch in mails.chunks(1000) {
            let ops = batch
                .iter()
                .map(|mail| {
                    let (link_id, sort_key) = match &mail.summary {
                        Some(summary) => (summary.link_id(), summary.sort_key()),
                        None => (
                            PimdirLinkId(format!("{}@x.test", mail.handle)),
                            Default::default(),
                        ),
                    };
                    PimdirWriteOp::UpsertPlacement(PimdirPlacement {
                        collection: PimdirCollectionId(collection.into()),
                        handle: PimdirHandle(mail.handle.clone()),
                        link_id: Some(link_id),
                        object: None,
                        level: PimdirLevel::Meta,
                        summary: mail.summary.clone().map(PimdirSummary::Mail),
                        server_object_id: None,
                        sort_key,
                        flags: mail.flags.clone(),
                        status: PimdirStatus::Clean,
                        conflict_revision: None,
                        conflict_object: None,
                        base: Some(PimdirBase {
                            flags: mail.flags.clone(),
                            revision: None,
                            object: None,
                        }),
                        origin: None,
                    })
                })
                .collect();
            store.write(ops).unwrap();
        }
    }

    /// `imap/INBOX` with `k0` unflagged, `k1` `act`, `k2` `\Seen`, `k3`
    /// flags unknown, `k4` `\seen` and `Junk`; `declared` the source's gate.
    fn flag_store(
        declared: Option<&[(&str, io_pimdir::capability::PimdirSupport)]>,
    ) -> (tempfile::TempDir, PimdirPimSession) {
        let dir = tempfile::tempdir().unwrap();
        let sets = [
            Some(&[][..]),
            Some(&["act"][..]),
            Some(&["\\Seen"][..]),
            None,
            Some(&["\\seen", "Junk"][..]),
        ];
        let mails: Vec<Seeded> = sets
            .iter()
            .enumerate()
            .map(|(i, flags)| Seeded {
                handle: format!("k{i}"),
                flags: flags.map_or(PimdirFlags::Unknown, known),
                summary: Some(PimdirMailSummary {
                    message_id: Some(format!("k{i}@x.test")),
                    subject: format!("keyword {i}"),
                    date: Some(format!("2026-05-1{i}T10:00:00Z")),
                    ..Default::default()
                }),
            })
            .collect();
        seed(dir.path(), "imap/INBOX", &mails);

        if let Some(declared) = declared {
            let mut store = io_pimdir::client::PimdirStore::open(dir.path())
                .unwrap()
                .for_source("imap")
                .unwrap();
            let declaration: Vec<_> = declared
                .iter()
                .map(|(name, support)| io_pimdir::capability::PimdirCapability {
                    collection: None,
                    name: name.to_string(),
                    support: *support,
                    detail: Some(format!("{name} as declared")),
                })
                .collect();
            store.declare("imap", &declaration).unwrap();
        }

        let client = open(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();
        (dir, client)
    }

    /// The public id of the mail `k<n>` in `imap/INBOX`.
    fn id_of(client: &mut PimdirPimSession, n: usize) -> String {
        let message_id = format!("k{n}@x.test");
        client
            .list_envelopes("imap/INBOX", None, None)
            .unwrap()
            .envelopes
            .into_iter()
            .find(|envelope| envelope.message_id.as_deref() == Some(message_id.as_str()))
            .unwrap()
            .id
    }

    fn keyword(raw: &str) -> Flag {
        Flag::from_raw(raw)
    }

    /// A flag change applied then refused for good reads applied with the
    /// refusal, in `queue show`, the queue list and `pimdir status`.
    #[test]
    fn a_refused_push_shows_on_its_row_and_beside_the_queue() {
        use io_pimdir::{
            change::{PimdirChangeKey, PimdirWriteOp},
            collection::PimdirCollectionId,
            placement::PimdirHandle,
        };

        use crate::pimdir::queue::show::PimdirQueueShowOutput;

        let (dir, mut client) = flag_store(None);
        let id = id_of(&mut client, 0);
        let staged = stage_flags(
            &client,
            "imap/INBOX",
            &[id.as_str()],
            &[keyword("todo")],
            FlagOp::Add,
        )
        .unwrap();
        let row = staged[0].queue_id.clone().unwrap();

        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 1);
        owner
            .write(vec![PimdirWriteOp::RefusePlacement {
                collection: PimdirCollectionId::from("imap/INBOX"),
                handle: PimdirHandle("k0".into()),
                key: PimdirChangeKey::from("892471aec94fc225"),
                reason: String::from("NO [CANNOT] keyword refused"),
            }])
            .unwrap();
        drop(owner);

        let show = PimdirQueueShowOutput::new(&row, client.queue_row(&row).unwrap(), None).unwrap();
        let json = serde_json::to_value(&show).unwrap();
        assert_eq!(json["state"], "applied", "{json}");
        assert_eq!(json["itemId"], id.as_str(), "{json}");
        assert_eq!(json["refusals"][0]["source"], "imap", "{json}");
        assert_eq!(json["refusals"][0]["collection"], "imap/INBOX", "{json}");
        let reason = "NO [CANNOT] keyword refused";
        assert_eq!(json["refusals"][0]["reason"], reason, "{json}");
        let text = show.to_string();
        assert!(text.contains("Refused by imap in imap/INBOX at "), "{text}");

        let refused = client.refused_rows("imap/INBOX").unwrap();
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].item_id, id);
        assert_eq!(refused[0].source, "imap");
        assert_eq!(refused[0].reason, reason);

        let status = client.status().unwrap();
        assert_eq!(status.refused.len(), 1, "{:?}", status.refused);
        assert_eq!(status.refused[0].mailbox_id, "imap/INBOX");
        assert_eq!(status.refused[0].item_id, id);
        assert_eq!(status.refused[0].reason, reason);
    }

    /// A row the owner parked shows in the mailbox it was queued in, with
    /// why, and is cancelled as a pending one is.
    #[test]
    fn a_parked_row_is_listed_and_cancelled() {
        let (dir, client) = sent_store();
        let twin = client.add_message("imap/Sent", &[], DRAFT).unwrap();
        let listed = PimdirMailSummary {
            message_id: Some("d1@x.org".into()),
            ..Default::default()
        };
        seed(
            dir.path(),
            "imap/Sent",
            &[Seeded {
                handle: "1".into(),
                flags: known(&[]),
                summary: Some(listed),
            }],
        );
        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        owner.drain().unwrap();
        drop(owner);

        let parked = client.parked_actions("imap/Sent").unwrap();
        assert_eq!(parked.len(), 1, "{parked:?}");
        assert_eq!(parked[0].id, twin.queue_id.id);
        assert_eq!(parked[0].action, "add");
        assert!(!parked[0].error.is_empty());

        let rows = client.parked_rows("imap/Sent").unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(
            (rows[0].row, rows[0].kind.as_str()),
            (twin.queue_id.id, "add")
        );
        assert_eq!(rows[0].link_id.as_deref(), Some(twin.link_id.as_str()));
        assert_eq!(rows[0].item_id, None);
        assert_eq!(rows[0].subject.as_deref(), Some("hi"));
        assert_eq!(rows[0].error.as_deref(), Some(parked[0].error.as_str()));
        assert!(!rows[0].unconfirmed);

        assert_eq!(client.cancel_queued(&twin.queue_id).unwrap(), "add");
        assert!(client.parked_actions("imap/Sent").unwrap().is_empty());
    }

    /// A conflicted draft in `imap/Drafts` beside an empty `imap/Trash`,
    /// the client, and the diverging body's hash.
    fn conflicted_store() -> (tempfile::TempDir, PimdirPimSession, PimdirHash) {
        use io_pimdir::{
            change::PimdirWriteOp,
            object::PimdirObject,
            placement::{PimdirBase, PimdirHandle, PimdirPlacement, PimdirStatus},
        };

        const THEIRS: &[u8] = b"Message-ID: <d1@x.org>\r\nSubject: hi\r\n\r\nhello there";

        let dir = tempfile::tempdir().unwrap();
        let mut store = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        for id in ["imap/Drafts", "imap/Trash"] {
            store.ensure_collection(id, MAIL_KIND).unwrap();
        }
        let object = |bytes: &[u8]| PimdirObject {
            hash: store.hash(bytes),
            size: bytes.len(),
        };
        let body = |bytes: &[u8]| PimdirWriteOp::StoreObject {
            object: object(bytes),
            body: Some(bytes.to_vec()),
        };
        let (ours, theirs) = (object(DRAFT).hash, object(THEIRS).hash);
        let derived = mail::derive(DRAFT);
        let draft = PimdirPlacement {
            collection: PimdirCollectionId("imap/Drafts".into()),
            handle: PimdirHandle("1".into()),
            link_id: Some(derived.link_id),
            object: Some(ours.clone()),
            level: PimdirLevel::Full,
            summary: derived.summary,
            server_object_id: None,
            sort_key: derived.sort_key,
            flags: known(&[]),
            status: PimdirStatus::Conflict,
            conflict_revision: Some("r2".into()),
            conflict_object: Some(theirs.clone()),
            base: Some(PimdirBase {
                flags: known(&[]),
                revision: Some("r1".into()),
                object: Some(ours),
            }),
            origin: None,
        };
        store
            .write(vec![
                body(DRAFT),
                body(THEIRS),
                PimdirWriteOp::UpsertPlacement(draft),
            ])
            .unwrap();
        drop(store);

        let config = PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        };
        (dir, open(config).unwrap(), theirs)
    }

    /// A move on a conflicted message is parked (pimdir SYNC §7, STORAGE
    /// §15.3): it stays listed where it was, its row parked naming the body.
    #[test]
    fn a_move_over_a_conflicted_message_stays_listed_and_parks() {
        use crate::pimdir::queue::show::{PimdirQueueShowOutput, PimdirQueueState};

        let (dir, mut client, theirs) = conflicted_store();
        let listed = |client: &mut PimdirPimSession, mailbox: &str| -> Vec<String> {
            client
                .list_envelopes(mailbox, None, None)
                .unwrap()
                .envelopes
                .into_iter()
                .map(|envelope| envelope.id)
                .collect()
        };
        let drafts = listed(&mut client, "imap/Drafts");
        assert_eq!(drafts.len(), 1);

        let moved = client
            .move_messages("imap/Drafts", "imap/Trash", &[drafts[0].as_str()])
            .unwrap();
        assert_eq!(moved.count, 1, "the move is queued");
        let row = client.reader.pending_actions("imap/Drafts").unwrap()[0].id;
        assert_eq!(listed(&mut client, "imap/Drafts"), drafts, "taken out");
        assert!(listed(&mut client, "imap/Trash").is_empty(), "brought in");

        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        let report = owner.drain().unwrap();
        drop(owner);
        assert_eq!((report.applied, report.parked), (0, 1));

        let parked = client.parked_actions("imap/Drafts").unwrap();
        assert_eq!(parked.len(), 1, "{parked:?}");
        assert_eq!((parked[0].id, parked[0].action.as_str()), (row, "move"));
        assert!(parked[0].error.contains(&theirs.0), "{}", parked[0].error);
        assert!(client.parked_actions("imap/Trash").unwrap().is_empty());

        let rows = client.parked_rows("imap/Drafts").unwrap();
        assert_eq!(rows[0].item_id.as_deref(), Some(drafts[0].as_str()));
        assert_eq!(rows[0].link_id, None);
        assert_eq!(rows[0].subject.as_deref(), Some("hi"));

        let named = client.named(&row.into()).unwrap();
        let status = client.queue_row(&named).unwrap();
        let row_listed = client.listed_row(&named, &status).unwrap();
        let shown = PimdirQueueShowOutput::new(&named, status, row_listed).unwrap();
        assert_eq!(shown.state, PimdirQueueState::Parked);
        assert_eq!(shown.item_id.as_deref(), Some(drafts[0].as_str()));
        assert_eq!(shown.subject.as_deref(), Some("hi"));
        assert_eq!(shown.kind.as_deref(), Some("move"));
        assert_eq!(shown.error.as_deref(), Some(parked[0].error.as_str()));

        let status = client.status().unwrap();
        assert_eq!(status.parked.len(), 1, "{:?}", status.parked);
        assert_eq!(status.parked[0].row, row);
        assert_eq!(status.parked[0].handle, named.to_string());
        assert_eq!(status.parked[0].kind, "move");
        assert_eq!(status.parked[0].mailbox_id, "imap/Drafts");
        let drafts_status = &status.mailboxes[0];
        assert_eq!(drafts_status.id, "imap/Drafts");
        assert_eq!((drafts_status.hydrated, drafts_status.total), (1, 1));
        assert_eq!(status.mailboxes[1].id, "imap/Trash");

        assert_eq!(listed(&mut client, "imap/Drafts"), drafts);
        assert!(listed(&mut client, "imap/Trash").is_empty());
    }

    /// `pimdir status` counts the local bodies of a mailbox as walking its
    /// messages does, its queue quiet or busy.
    #[test]
    fn a_status_counts_bodies_as_the_walk_does() {
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path(), "imap/INBOX", &mails("in", 3));
        seed(dir.path(), "imap/Archive", &mails("ar", 1));
        let client = open(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();
        client.add_message("imap/INBOX", &[], DRAFT).unwrap();
        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 1);
        drop(owner);

        let counts = |client: &PimdirPimSession| {
            let status = client.status().unwrap();
            let inbox = status.mailboxes.iter().find(|m| m.id == "imap/INBOX");
            let inbox = inbox.unwrap();
            (inbox.hydrated, inbox.total)
        };
        let walked = |client: &PimdirPimSession| {
            let items = scan_items(client, "imap/INBOX").unwrap();
            let hydrated = items.iter().filter(|item| item.object.is_some()).count();
            (hydrated as u64, items.len() as u64)
        };

        assert!(client.reader.overlay_quiet("imap/INBOX").unwrap());
        assert_eq!(counts(&client), (1, 4));
        assert_eq!(counts(&client), walked(&client));

        let bodiless = scan_items(&client, "imap/INBOX")
            .unwrap()
            .into_iter()
            .find(|item| item.object.is_none())
            .unwrap()
            .seq
            .to_string();
        client
            .move_messages("imap/INBOX", "imap/Archive", &[bodiless.as_str()])
            .unwrap();

        assert!(!client.reader.overlay_quiet("imap/INBOX").unwrap());
        assert_eq!(counts(&client), (1, 3));
        assert_eq!(counts(&client), walked(&client));
    }
}
