//! # pimdir backend
//!
//! The pimdir store the unified commands run over, through
//! [`crate::pimdir::pim`], and the raw `pimdir` commands read: its index
//! and blobs.
//!
//! Envelopes are built from the stored mail summary with no body read,
//! so an item whose body is not local still lists and reads as not
//! fetched rather than as an error.
//!
//! Writes enqueue actions for the store's owner to apply. Himalaya is a
//! producer, never the owner: it mutates no index and collects nothing,
//! so a staged flag change cannot race a sync mid-hydration.
//!
//! A mailbox is its collection id verbatim (`imap/INBOX`, not `INBOX`):
//! the id is opaque to the store, so shortening it would guess at the
//! sync's namespacing, and `mailbox.alias` is how a user avoids typing it.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::ControlFlow,
};

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime};
use io_pim::{
    capability::PimCapability,
    mail::{
        envelope::PimEnvelope,
        flag::PimFlagIana,
        search::{PimSearchFilter, PimSearchSort, PimSearchSortKey, pim_envelopes_sort},
    },
};
use io_pimdir::{
    capability,
    client::{
        PimdirError,
        producer::{PimdirActionStatus, PimdirEnqueued, PimdirParkedAction},
        reader::{
            PimdirCollection, PimdirItem, PimdirMailCursor, PimdirMailFilter, PimdirReader,
            PimdirRoundState,
        },
    },
    codec::{
        PimdirAction, PimdirActionError, PimdirActionHandle, PimdirPayloadOutcome,
        action_from_payload, payload_outcome,
    },
    collection::{self, PimdirCollectionId, PimdirCoverage},
    intent::{self, PimdirSubmit},
    object::PimdirHash,
    placement::PimdirFlags,
    search::mail::PimdirMail,
    summary::{
        PimdirAddress, PimdirSummary,
        mail::{self, PimdirMailSummary},
    },
};
use log::{info, warn};
use pimalaya_cli::{capability::CapabilityLevel, error::CodedError};

use crate::{
    error::{
        ErrorCode, ItemError, existing_mailbox, mailbox_not_found, message_not_found,
        missing_message, pimdir_error,
    },
    pimdir::{
        pim::{PimdirPimBackend, handle, pim_envelope},
        queue::list::{PimdirQueueRefused, PimdirQueueRow},
        status::{
            PimdirMailboxStatus, PimdirParkedStatus, PimdirRefusedStatus, PimdirStatusOutput,
        },
    },
    unified::{
        capability::{StoreSupport, missing},
        email::{
            address::Address,
            envelope::{Envelope, EnvelopePage, page_follows},
            flag::{Flag, FlagOp, IanaFlag},
            mailbox::{Mailbox, MailboxIndex, MailboxRole},
            outcome::Outcome,
            search::query::SearchEmailsQuery,
            submission::SubmissionEnvelope,
        },
    },
};

/// The mail media type a pimdir collection carries to be a mailbox.
pub(crate) const MAIL_KIND: &str = "message/rfc822";

/// How many items to pull per keyset page when scanning a whole collection.
const SCAN_BATCH: usize = 500;

/// The smallest keyset page a filtered search reads, so a sparse match
/// does not cost a query per row.
const WALK_MIN: usize = 64;

/// The sort key of a dated mail: its summary date (pimdir STORAGE Annex A.1).
const KEY_FORMAT: &str = "%Y-%m-%dT%H:%M:%SZ";

impl PimdirPimBackend {
    /// The collection a user-typed mailbox addresses: itself, else the
    /// mailbox carrying the role it names.
    ///
    /// The id is checked against the account's mail collections, an unknown
    /// id otherwise reading as an existing, empty mailbox.
    pub(crate) fn hub_id(&self, mailbox: &str) -> Result<String> {
        let resolved = self.resolve_mailbox_id(mailbox)?;
        let mut ids: Vec<String> = self
            .mail_collections()?
            .into_iter()
            .map(|collection| collection.id)
            .collect();

        if ids.contains(&resolved) {
            return Ok(resolved);
        }

        ids.sort();

        Err(mailbox_not_found(format!(
            "Mailbox `{mailbox}` not found in the pimdir store, which holds: {}",
            ids.join(", "),
        )))
    }

    /// Maps a mailbox onto its collection id: an account id passes, a role
    /// resolves to its one mailbox (several error), anything else returns.
    ///
    /// A collection's name is not matched: two sources may each hold a
    /// mailbox of one name.
    pub fn resolve_mailbox_id(&self, mailbox: &str) -> Result<String> {
        let index = self.mailbox_index()?;
        if index.0.iter().any(|known| known.id == mailbox) {
            return Ok(mailbox.to_string());
        }

        if let Some(role) = MailboxRole::known(mailbox)
            && let Some(id) = index.with_role(&role)?
        {
            return Ok(id);
        }

        Ok(mailbox.to_string())
    }

    /// The id of the mailbox the store records `role` on, `None` when none
    /// carries it.
    pub fn role_mailbox_id(&self, role: &MailboxRole) -> Result<Option<String>> {
        self.mailbox_index()?.with_role(role)
    }

    /// The account's mailboxes with the roles the store records, no counts.
    fn mailbox_index(&self) -> Result<MailboxIndex> {
        let mailboxes = self
            .mail_collections()?
            .into_iter()
            .map(|collection| Mailbox {
                role: collection.role.as_deref().map(MailboxRole::parse),
                id: collection.id,
                name: collection.name,
                total: None,
                unread: None,
            })
            .collect();
        Ok(MailboxIndex(mailboxes))
    }

    /// The ids of the account's mail collections, in store order, as
    /// `mailbox list` prints them.
    pub fn mail_collection_ids(&self) -> Result<Vec<String>> {
        let collections = self.mail_collections()?;
        Ok(collections
            .into_iter()
            .map(|collection| collection.id)
            .collect())
    }

    /// The account's mail collections, in store order.
    fn mail_collections(&self) -> Result<Vec<PimdirCollection>> {
        Ok(self
            .store
            .list_collections_by_account(self.account.as_deref())
            .map_err(pimdir_error)
            .context("List pimdir collections")?
            .into_iter()
            .filter(|held| collection::media_type(&held.kind) == MAIL_KIND)
            .collect())
    }

    /// How the store serves a unified write per its sources' declarations
    /// (pimdir STORAGE §15.6); `None` where the static row stands.
    ///
    /// An intent is served when a source performs it. An item write runs
    /// the gate in each mail collection: refused in all is `none`, in some
    /// or in part is `partial`.
    pub fn store_support(&self, capability: PimCapability) -> Result<Option<StoreSupport>> {
        let Some(name) = annex_b_name(capability) else {
            return Ok(None);
        };

        let collections = self.mail_collections()?;
        let mut declared = false;
        let mut refusals = Vec::new();
        let mut partials = BTreeSet::new();

        for collection in &collections {
            let sources = self
                .store
                .capabilities(&collection.id)
                .map_err(pimdir_error)
                .with_context(|| format!("Read the capabilities of `{}`", collection.id))?;
            declared |= sources.iter().any(|source| source.declared.is_some());

            match capability::check(&[name.to_string()], &sources) {
                Ok(passed) => partials.extend(passed.into_iter().map(|partial| {
                    let detail = partial.detail.unwrap_or_else(|| String::from("in part"));
                    format!("{}: {detail}", partial.source)
                })),
                Err(refusal) => refusals.push(refusal.to_string()),
            }
        }

        if !declared {
            return Ok(None);
        }

        if name.starts_with("collection.") || name.starts_with("mail.submit") {
            let (candidates, _) = self.performers(name)?;
            let support = if candidates.is_empty() {
                StoreSupport {
                    level: CapabilityLevel::None,
                    detail: Some(format!("no source of the store performs `{name}`")),
                }
            } else {
                StoreSupport {
                    level: CapabilityLevel::Full,
                    detail: None,
                }
            };
            return Ok(Some(support));
        }

        let support = match refusals.first() {
            Some(refusal) if refusals.len() == collections.len() => StoreSupport {
                level: CapabilityLevel::None,
                detail: Some(refusal.clone()),
            },
            Some(refusal) => StoreSupport {
                level: CapabilityLevel::Partial,
                detail: Some(format!(
                    "refused in {} of {} mailboxes: {refusal}",
                    refusals.len(),
                    collections.len()
                )),
            },
            None if !partials.is_empty() => StoreSupport {
                level: CapabilityLevel::Partial,
                detail: Some(partials.into_iter().collect::<Vec<_>>().join("; ")),
            },
            None => StoreSupport {
                level: CapabilityLevel::Full,
                detail: None,
            },
        };

        Ok(Some(support))
    }

    /// Lists the account's mail collections by id, `with_counts` filling
    /// the live `total` and `unread` as [`Self::list_covered_mailboxes`].
    pub fn list_mailboxes(&mut self, with_counts: bool) -> Result<Vec<Mailbox>> {
        let collections = self.mail_collections()?;

        let unread = if with_counts {
            self.count_unread(&collections)?
        } else {
            Default::default()
        };

        let mut mailboxes = Vec::new();
        for collection in collections {
            let total = if with_counts {
                Some(
                    self.store
                        .count_items(&collection.id)
                        .map_err(pimdir_error)
                        .with_context(|| format!("Count items in `{}`", collection.id))?,
                )
            } else {
                None
            };
            let unread = with_counts.then(|| unread.get(&collection.id).copied().unwrap_or(0));
            mailboxes.push(Mailbox {
                id: collection.id,
                name: collection.name,
                role: collection.role.as_deref().map(MailboxRole::parse),
                total,
                unread,
            });
        }
        mailboxes.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(mailboxes)
    }

    /// Lists the mailboxes with counts, each with its coverage and the
    /// round a source has under way.
    ///
    /// The coverage is the narrowest of the sources' (pimdir STORAGE
    /// §14.1), `None` while one never closed a round; a search below it is
    /// not exhaustive.
    pub fn list_covered_mailboxes(&mut self) -> Result<Vec<PimdirCoveredMailbox>> {
        let collections = self.mail_collections()?;
        let unread = self.count_unread(&collections)?;

        let mut mailboxes = Vec::new();
        for collection in collections {
            let total = self
                .store
                .count_items(&collection.id)
                .map_err(pimdir_error)
                .with_context(|| format!("Count items in `{}`", collection.id))?;
            let round = self
                .store
                .list_coverage(&collection.id)
                .map_err(pimdir_error)
                .with_context(|| format!("Read the coverage of `{}`", collection.id))?
                .into_iter()
                .find_map(|source| source.round);
            mailboxes.push(PimdirCoveredMailbox {
                mailbox: Mailbox {
                    unread: Some(unread.get(&collection.id).copied().unwrap_or(0)),
                    id: collection.id,
                    name: collection.name,
                    role: collection.role.as_deref().map(MailboxRole::parse),
                    total: Some(total),
                },
                coverage: collection.coverage,
                round,
            });
        }
        mailboxes.sort_by(|a, b| a.mailbox.id.cmp(&b.mailbox.id));
        Ok(mailboxes)
    }

    /// The unread mail of each collection as the overlay shows it.
    ///
    /// The store's count reads committed rows only, so it serves only where
    /// `PimdirReader::overlay_quiet`; elsewhere the items are walked.
    fn count_unread(&self, collections: &[PimdirCollection]) -> Result<BTreeMap<String, u64>> {
        let ids: Vec<&str> = collections.iter().map(|c| c.id.as_str()).collect();
        let mut unread = self
            .store
            .count_unread(&ids, None, None)
            .map_err(pimdir_error)
            .context("Count unread pimdir mail")?;

        for id in ids {
            let quiet = self
                .store
                .overlay_quiet(id)
                .map_err(pimdir_error)
                .with_context(|| format!("Read the queue of `{id}`"))?;
            if quiet {
                continue;
            }

            let mut count = 0;
            self.walk(id, None, false, SCAN_BATCH, |item| {
                if !item.flags.contains("\\Seen") {
                    count += 1;
                }
                ControlFlow::Continue(SCAN_BATCH)
            })?;
            unread.insert(id.to_owned(), count);
        }

        Ok(unread)
    }

    /// Lists envelopes from `mailbox`, built from the stored summaries (no
    /// body reads), in the store's newest-first order then paginated.
    ///
    /// Beside them, the collection's live item count (a query, not a walk)
    /// says whether a page follows. Page N of size S reads the store by
    /// keyset pages up to its end, never past it: N × S items.
    pub fn list_envelopes_counted(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        with_attachment: bool,
    ) -> Result<(EnvelopePage, Option<u64>)> {
        let collection = self.hub_id(mailbox)?;
        let total = self
            .store
            .count_items(&collection)
            .map_err(pimdir_error)
            .with_context(|| format!("Count items in `{collection}`"))?;
        let envelopes =
            self.list_collection_envelopes(&collection, page, page_size, with_attachment)?;
        let more = page_follows(total, page, page_size);

        Ok((EnvelopePage { envelopes, more }, Some(total)))
    }

    /// The envelopes of `collection`, as [`Self::list_envelopes_counted`]
    /// lists them.
    fn list_collection_envelopes(
        &mut self,
        collection: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<Vec<Envelope>> {
        let Some(wanted) = page_end(page, page_size) else {
            let envelopes = self
                .scan_items(collection)?
                .iter()
                .map(envelope_from_item)
                .collect();
            return Ok(envelopes);
        };
        if wanted == 0 {
            return Ok(Vec::new());
        }

        let mut envelopes: Vec<Envelope> = Vec::new();
        self.walk(collection, None, false, wanted.min(SCAN_BATCH), |item| {
            envelopes.push(envelope_from_item(&item));
            match wanted - envelopes.len() {
                0 => ControlFlow::Break(()),
                left => ControlFlow::Continue(left.min(SCAN_BATCH)),
            }
        })?;
        Ok(paginate(envelopes, page, page_size))
    }

    /// Searches envelopes in `mailbox`, built from the summaries; only a
    /// body clause reads bodies, and a non-local body matches none.
    ///
    /// The read is narrowed by date bounds and the unread chip and stops
    /// one hit past the page in the store's order (`PimdirPushdown`); every
    /// clause is still matched in memory.
    pub fn search_envelopes(
        &mut self,
        mailbox: &str,
        query: Option<&SearchEmailsQuery>,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<Searched> {
        let collection = self.hub_id(mailbox)?;
        let filter = query.and_then(|q| q.filter.as_ref());
        let sort = query.and_then(|q| q.sort.as_ref());

        match self.search_pushed(&collection, query, filter, sort, page, page_size)? {
            Some(hits) => Ok(hits),
            None => self.search_scanned(&collection, query, sort, page, page_size),
        }
    }

    /// [`Self::search_envelopes`] over the reachable rows, `None` when a
    /// sort key is not its summary date, breaking what the bounds rest on.
    fn search_pushed(
        &self,
        collection: &str,
        query: Option<&SearchEmailsQuery>,
        filter: Option<&PimSearchFilter>,
        sort: Option<&PimSearchSort>,
        page: Option<u32>,
        page_size: Option<u32>,
    ) -> Result<Option<Searched>> {
        if page_size == Some(0) {
            return Ok(Some((Vec::new(), false)));
        }

        let pushdown = filter.map(PimdirPushdown::of).unwrap_or_default();
        let unread = pushdown.unread
            && self
                .store
                .overlay_quiet(collection)
                .map_err(pimdir_error)
                .with_context(|| format!("Read the queue of `{collection}`"))?;
        let wanted = match is_store_order(sort) {
            true => page_end(page, page_size).map(|end| end.saturating_add(1)),
            false => None,
        };
        let batch =
            |left: Option<usize>| left.map_or(SCAN_BATCH, |left| left.clamp(WALK_MIN, SCAN_BATCH));

        let start = pushdown.before.as_deref().map(|key| (key, 0));
        let mut hits = Vec::new();
        let mut ordered = true;
        let mut failed = None;
        self.walk(collection, start, unread, batch(wanted), |item| {
            if !in_store_order(&item) {
                ordered = false;
                return ControlFlow::Break(());
            }
            if let Some(from) = &pushdown.from
                && item.sort_key.as_str() < from.as_str()
            {
                return ControlFlow::Break(());
            }
            let envelope = pim_envelope(envelope_from_item(&item));
            match self.matches(&item, query) {
                Ok(true) => hits.push(envelope),
                Ok(false) => {}
                Err(err) => {
                    failed = Some(err);
                    return ControlFlow::Break(());
                }
            }
            let left = wanted.map(|wanted| wanted.saturating_sub(hits.len()));
            match left {
                Some(0) => ControlFlow::Break(()),
                left => ControlFlow::Continue(batch(left)),
            }
        })?;

        if let Some(err) = failed {
            return Err(err);
        }
        if !ordered {
            warn!("a row of `{collection}` is not filed under its date, searching it whole");
            return Ok(None);
        }
        pim_envelopes_sort(&mut hits, sort);

        let more = page_follows(hits.len() as u64, page, page_size);
        Ok(Some((paginate(hits, page, page_size), more)))
    }

    /// [`Self::search_envelopes`] over every item of the mailbox, matched,
    /// sorted then paginated in memory.
    fn search_scanned(
        &self,
        collection: &str,
        query: Option<&SearchEmailsQuery>,
        sort: Option<&PimSearchSort>,
        page: Option<u32>,
        page_size: Option<u32>,
    ) -> Result<Searched> {
        let mut hits = Vec::new();
        for item in self.scan_items(collection)? {
            let envelope = pim_envelope(envelope_from_item(&item));
            if self.matches(&item, query)? {
                hits.push(envelope);
            }
        }
        pim_envelopes_sort(&mut hits, sort);

        let more = page_follows(hits.len() as u64, page, page_size);
        Ok((paginate(hits, page, page_size), more))
    }

    /// Whether `item` is a hit of `query`, read from its body when a term
    /// reads one, else from its summary.
    fn matches(&self, item: &PimdirItem, query: Option<&SearchEmailsQuery>) -> Result<bool> {
        let Some(searched) = query.and_then(|query| query.query.as_ref()) else {
            return Ok(true);
        };
        let flags: Vec<String> = item.flags.known().into_iter().flatten().cloned().collect();
        let body = match (&item.object, query.and_then(|q| q.filter.as_ref())) {
            (Some(hash), Some(filter)) if reads_body(filter) => self.blobs.get(hash)?,
            _ => None,
        };
        let mail = match body {
            Some(body) => PimdirMail::read(&body, flags),
            None => {
                let summary = mail_summary(item.summary.as_ref())
                    .cloned()
                    .unwrap_or_default();
                PimdirMail::from_summary(summary, item.sort_key.clone(), flags)
            }
        };
        let query = query.expect("a query when a parsed one stands");
        Ok(searched
            .match_mails(&[mail], query.now, &query.zone)
            .is_ok_and(|hits| hits == [true]))
    }

    /// The mailbox's pending rows, every action kind, in append order, as
    /// `pimdir queue list` prints them.
    ///
    /// A queued action carries no summary, so the subject is derived from
    /// the pinned body as the owner will. An undecodable payload makes the
    /// mailbox the one item error.
    pub fn queued_rows(&self, mailbox: &str) -> Result<Outcome<Vec<PimdirQueueRow>>> {
        let collection = self.hub_id(mailbox)?;
        let queued = match self.store.pending_actions(&collection) {
            Ok(queued) => queued,
            Err(err @ PimdirError::Action(_)) => {
                let err = pimdir_error(err)
                    .context(format!("Cannot decode a queued row of `{collection}`"));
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
        let identity = self.store_identity()?;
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

                let addressed = self.addressed(&queued.collection, &queued.action);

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
    pub fn refused_rows(&self, mailbox: &str) -> Result<Vec<PimdirQueueRefused>> {
        let collection = self.hub_id(mailbox)?;
        self.collection_refusals(collection)
    }

    /// The refusals standing in `collection`, an id the store lists, read
    /// without resolving it again.
    fn collection_refusals(&self, collection: String) -> Result<Vec<PimdirQueueRefused>> {
        let refusals = self
            .store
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
    pub fn parked_rows(&self, mailbox: &str) -> Result<Vec<PimdirQueueRow>> {
        let parked = self.parked_actions(mailbox)?;
        let identity = self.store_identity()?;

        Ok(parked
            .into_iter()
            .map(|parked| {
                let addressed = action_from_payload(&parked.action, &parked.payload)
                    .map(|action| self.addressed(&parked.collection, &action))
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
    fn committed_item(&self, collection: &str, seq: i64) -> Option<PimdirItem> {
        let reader = PimdirReader::open(&self.root).ok()?;
        reader.get_item(collection, seq).ok().flatten()
    }

    /// What a row holding `action` addresses: a creation's link id or the
    /// target's public id, and a subject from the pinned body or target.
    ///
    /// A parked `submit` names no body, its payload's subject standing in.
    fn addressed(&self, collection: &str, action: &PimdirAction) -> Addressed {
        let pinned = |hash: &PimdirHash| {
            let body = self.blobs.get(hash).ok().flatten()?;
            let summary = mail::derive(&body).summary;
            mail_summary(summary.as_ref()).map(|mail| mail.subject.clone())
        };

        let stored = |seq: i64| {
            let item = self
                .store
                .get_item(collection, seq)
                .ok()
                .flatten()
                .or_else(|| self.committed_item(collection, seq));
            let subject = item.and_then(|item| {
                mail_summary(item.summary.as_ref()).map(|mail| mail.subject.clone())
            });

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
            PimdirAction::SetPerformer { .. } | PimdirAction::Unknown { .. } => {
                Addressed::default()
            }
        }
    }

    /// Reads one message's raw bytes from its content-addressed blob, and
    /// its flags.
    ///
    /// A missing local body or blob file (a purge, pimdir GUIDE §14) fails
    /// as not fetched rather than as a data loss, the cue to sync.
    pub fn get_message(
        &mut self,
        mailbox: &str,
        id: &str,
        seen: bool,
    ) -> Result<(Vec<u8>, BTreeSet<Flag>)> {
        let collection = self.hub_id(mailbox)?;
        let Some(item) = self.get(&collection, id)? else {
            return Err(message_not_found(format!(
                "Message `{id}` not found in `{mailbox}`"
            )));
        };
        let bytes = match &item.object {
            Some(hash) => self.blobs.get(hash)?,
            None => None,
        };
        let Some(bytes) = bytes else {
            return Err(CodedError::new(
                ErrorCode::BodyPending,
                format!(
                    "Message `{id}` in `{mailbox}` is not downloaded yet (body not fetched); \
                     run a sync to hydrate it"
                ),
            )
            .into());
        };
        let mut flags = known_flags(&item.flags);

        if seen {
            let seen_flag = Flag::from_iana(IanaFlag::Seen);
            flags.insert(seen_flag.clone());
            self.store_flags(mailbox, &[id], &[seen_flag], FlagOp::Add)
                .with_context(|| format!("Cannot stage \\Seen on `{id}` in `{mailbox}`"))?;
        }

        Ok((bytes, flags))
    }

    /// Adds, sets, or removes `flags` on an id set, staged as `SetFlags`.
    ///
    /// An add or remove also states the set it read (pimdir STORAGE §15.3),
    /// so the owner applies only the change and a flag a sync moved while
    /// the row waited survives; a set replaces whatever the message holds.
    pub fn store_flags(
        &mut self,
        mailbox: &str,
        ids: &[&str],
        flags: &[Flag],
        op: FlagOp,
    ) -> Result<Outcome<usize>> {
        Ok(self
            .stage_flag_op(mailbox, ids, flags, op)?
            .map(|staged| staged.len()))
    }

    /// Stages a flag op as `Self::stage_flag_op` does, an id the mailbox
    /// does not hold skipped with a warning.
    pub fn stage_flags(
        &mut self,
        mailbox: &str,
        ids: &[&str],
        flags: &[Flag],
        op: FlagOp,
    ) -> Result<Vec<PimdirFlagged>> {
        let staged = self.stage_flag_op(mailbox, ids, flags, op)?;

        for error in staged.errors {
            let id = error.id.unwrap_or_default();
            warn!("Message `{id}` not found in `{mailbox}`, skipped");
        }

        Ok(staged.value)
    }

    /// Stages a flag op on `ids`, returning each message's `SetFlags` row,
    /// `None` where the op changes nothing; an unknown id is an item error.
    ///
    /// One batch (pimdir STORAGE §15.1), gated once each (§15.6): any
    /// refusal or store failure stages nothing; partial support warns.
    fn stage_flag_op(
        &mut self,
        mailbox: &str,
        ids: &[&str],
        flags: &[Flag],
        op: FlagOp,
    ) -> Result<Outcome<Vec<PimdirFlagged>>> {
        let collection = self.hub_id(mailbox)?;

        let mut staged = Vec::with_capacity(ids.len());
        let mut changes = Vec::with_capacity(ids.len());
        let mut errors = Vec::new();
        for id in ids {
            let Some(item) = self.get(&collection, id)? else {
                errors.push(missing_message(id));
                continue;
            };
            let replacement = apply_flag_op(&item.flags, flags, op)
                .with_context(|| format!("Stage flags on `{id}` in `{mailbox}`"))?;
            let changed = replacement != item.flags;
            if changed {
                let base = match op {
                    FlagOp::Set => None,
                    FlagOp::Add | FlagOp::Remove => Some(item.flags),
                };
                let action = PimdirAction::SetFlags {
                    seq: item.seq,
                    flags: replacement,
                    base,
                };
                changes.push((*id, action));
            }
            staged.push((*id, changed));
        }

        let rows = self.enqueue_all(&collection, &changes, |id| match id {
            Some(id) => format!("Stage flags on `{id}` in `{mailbox}`"),
            None => format!("Stage flags in `{mailbox}`"),
        })?;
        let mut rows = rows.into_iter();

        let staged = staged
            .into_iter()
            .map(|(id, changed)| {
                let row = changed.then(|| rows.next()).flatten();
                let partial: Vec<String> = row
                    .iter()
                    .flat_map(|row| &row.partial)
                    .map(ToString::to_string)
                    .collect();
                for partial in &partial {
                    warn!("{partial}");
                }
                PimdirFlagged {
                    id: id.to_owned(),
                    queue_id: row.map(|row| row.handle),
                    partial,
                }
            })
            .collect();

        Ok(Outcome {
            value: staged,
            errors,
        })
    }

    /// The flags a message carries as the store shows it, staged changes
    /// folded in, or `None` when the store never read them.
    pub fn read_flags(&self, mailbox: &str, id: &str) -> Result<Option<Vec<String>>> {
        let collection = self.hub_id(mailbox)?;
        let Some(item) = self.get(&collection, id)? else {
            bail!("Message `{id}` not found in `{collection}`");
        };
        Ok(item.flags.known().map(|set| set.iter().cloned().collect()))
    }

    /// Stages a locally-authored message for the next sync to upload,
    /// returning its queue row and the link id it is stored under.
    ///
    /// Body and pinning row land in one step under the staging lock. The
    /// link id is the bare `Message-ID`; one held or queued already is
    /// `item-duplicate`, since the owner would park it, not deduplicate.
    pub fn add_message(
        &mut self,
        mailbox: &str,
        flags: &[Flag],
        raw: Vec<u8>,
    ) -> Result<PimdirStaged> {
        let collection = self.hub_id(mailbox)?;
        let link_id = mail::derive(&raw).link_id;

        let flags: PimdirFlags = flags.iter().map(Flag::raw).collect();
        let enqueued = self
            .producer()?
            .enqueue_with_body(&collection, &raw, |hash| PimdirAction::Add {
                link_id: Some(link_id.clone()),
                flags,
                object: Some(hash),
                supersedes: None,
            })
            .map_err(pimdir_error)
            .with_context(|| format!("Stage add in `{mailbox}`"))?;
        for partial in &enqueued.partial {
            warn!("{partial}");
        }

        Ok(PimdirStaged {
            queue_id: enqueued.handle,
            link_id: link_id.0,
        })
    }

    /// Queues a message for the store's owner to send.
    ///
    /// Returns the row, link id and whether the intent carries the copy.
    /// `mailbox` must exist, an enqueue creating what it names; `copy` is
    /// filed after sending (Annex B.2), else left to the caller's `add`.
    pub fn send_message(
        &mut self,
        mailbox: Option<&str>,
        raw: Vec<u8>,
        copy: bool,
    ) -> Result<PimdirSubmitted> {
        let Some(mailbox) = mailbox else {
            bail!(
                "A pimdir account queues a sent message under a mailbox: \
                 set `mailbox.alias.sent`, or pass one with `--save`"
            );
        };
        let collection = self.hub_id(mailbox)?;
        let envelope = SubmissionEnvelope::parse(&raw)?;

        let mut producer = self.producer()?;
        let (source, declared) =
            match self.performer(&producer, &collection, capability::MAIL_SUBMIT)? {
                Some(source) => (source, true),
                None => (
                    self.undeclared_performer(&producer, &collection, capability::MAIL_SUBMIT)?,
                    false,
                ),
            };
        let carried = copy && declared;

        let submit = PimdirSubmit {
            source,
            from: envelope.from,
            rcpts: envelope.rcpts,
            subject: envelope.subject,
            copy: carried.then(|| PimdirCollectionId(collection.clone())),
        };
        let action = submit
            .to_action(producer.hash(&raw))
            .map_err(|err| pimdir_error(PimdirError::Action(err)))
            .with_context(|| format!("Queue send in `{mailbox}`"))?;

        let enqueued = producer
            .enqueue_with_body(&collection, &raw, |_| action)
            .map_err(pimdir_error)
            .with_context(|| format!("Queue send in `{mailbox}`"))?;
        for partial in &enqueued.partial {
            warn!("{partial}");
        }
        let handle = enqueued.handle;
        info!("message queued for sending as action {handle}, see `himalaya pimdir queue list`");
        Ok(PimdirSubmitted {
            staged: PimdirStaged {
                queue_id: handle,
                link_id: mail::derive(&raw).link_id.0,
            },
            carried,
        })
    }

    /// Where the row `handle` names stands (pimdir STORAGE §15.4), reset
    /// when of another store.
    ///
    /// A row of another account's or app's collection reads as unknown,
    /// one applied on a collection gone since as applied.
    pub fn queue_row(&self, handle: &PimdirActionHandle) -> Result<PimdirActionStatus> {
        let status = self
            .store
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

        let ours = self
            .mail_collections()?
            .iter()
            .any(|ours| &ours.id == collection);
        Ok(if ours {
            status
        } else {
            PimdirActionStatus::Unknown
        })
    }

    /// The row `handle` names as `pimdir queue list` prints it, while
    /// `status` holds it queued; `None` once applied or gone.
    pub fn listed_row(
        &self,
        handle: &PimdirActionHandle,
        status: &PimdirActionStatus,
    ) -> Result<Option<PimdirQueueRow>> {
        let rows = match status {
            PimdirActionStatus::Pending { collection, .. } => self.queued_rows(collection)?.value,
            PimdirActionStatus::Parked { collection, .. }
            | PimdirActionStatus::Unconfirmed { collection, .. } => self.parked_rows(collection)?,
            _ => return Ok(None),
        };

        Ok(rows.into_iter().find(|row| row.row == handle.id))
    }

    /// Copies each id from `from` to `to`, staged as `Copy` (a server-side copy
    /// on the next sync, no body re-upload).
    pub fn copy_messages(&mut self, from: &str, to: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        self.refile(from, to, ids, |seq, target| PimdirAction::Copy {
            seq,
            to: target,
        })
    }

    /// Moves each id between two mailboxes, staged as one server-side move
    /// for the next sync.
    ///
    /// A move resolves no conflict (pimdir SYNC §7): the owner parks it on
    /// a conflicted message, left listed where it was (STORAGE §15.4). A
    /// move onto its own mailbox stages nothing.
    pub fn move_messages(&mut self, from: &str, to: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        let source = self.hub_id(from)?;
        if source == self.hub_id(to)? {
            return Ok(self.found(&source, ids)?.map(|found| found.len()));
        }

        self.refile(from, to, ids, |seq, target| PimdirAction::Move {
            seq,
            to: target,
        })
    }

    /// Queues creating mailbox `name` under `parent`, returning the row and
    /// its performer.
    ///
    /// Anchored on `parent`, else the first mailbox, as an enqueue would
    /// create a made-up id. Refused on an undeclaring store (an owner that
    /// never performs it) and as `mailbox-duplicate` if held or queued.
    pub fn create_mailbox(
        &mut self,
        name: &str,
        parent: Option<&str>,
    ) -> Result<PimdirQueuedIntent> {
        let parent = parent.map(|parent| self.hub_id(parent)).transpose()?;
        let anchor = match &parent {
            Some(parent) => parent.clone(),
            None => {
                let mut ids: Vec<String> =
                    self.mail_collections()?.into_iter().map(|c| c.id).collect();
                ids.sort();
                ids.into_iter()
                    .next()
                    .ok_or_else(|| anyhow!("The account holds no mailbox yet: run a sync first"))?
            }
        };

        let mut producer = self.producer()?;
        let Some(source) = self.performer(&producer, &anchor, capability::COLLECTION_CREATE)?
        else {
            return Err(missing(
                "The sources of this store declare no capabilities, so its sync engine \
                 cannot create a mailbox",
            ));
        };

        if let Some(held) = self.held_mailbox(&source, name, parent.as_deref())? {
            let cause = anyhow!("The pimdir store lists it as `{held}`");
            return Err(existing_mailbox(name, cause));
        }
        if self.creation_queued(&anchor, &source, name, parent.as_deref())? {
            let cause = anyhow!("The pimdir store has its creation queued");
            return Err(existing_mailbox(name, cause));
        }

        let enqueued = producer
            .enqueue_collection_create(&anchor, name, parent.as_deref(), Some(&source))
            .map_err(pimdir_error)
            .with_context(|| format!("Queue the creation of `{name}`"))?;
        Ok(PimdirQueuedIntent::new(enqueued, source, None))
    }

    /// The listed collection of `source` that creating `name` under
    /// `parent` would make, names compared exactly.
    ///
    /// Under a parent it is the parent's name, `/` or `.` (the store records
    /// no delimiter), then `name`.
    fn held_mailbox(
        &self,
        source: &str,
        name: &str,
        parent: Option<&str>,
    ) -> Result<Option<String>> {
        let collections = self.mail_collections()?;
        let names: Vec<String> = match parent {
            None => vec![name.to_owned()],
            Some(parent) => {
                let parent = collections
                    .iter()
                    .find(|collection| collection.id == parent)
                    .map_or(parent, |collection| collection.name.as_str());
                ['/', '.']
                    .iter()
                    .map(|delimiter| format!("{parent}{delimiter}{name}"))
                    .collect()
            }
        };

        for collection in collections {
            if !names.contains(&collection.name) {
                continue;
            }
            let sources = self
                .store
                .collection_sources(&collection.id)
                .map_err(pimdir_error)
                .with_context(|| format!("Read the sources of `{}`", collection.id))?;
            if sources.iter().any(|synced| synced == source) {
                return Ok(Some(collection.id));
            }
        }

        Ok(None)
    }

    /// Whether a creation of `name` under `parent` by `source` is pending
    /// on `anchor`, where every such creation is queued.
    fn creation_queued(
        &self,
        anchor: &str,
        source: &str,
        name: &str,
        parent: Option<&str>,
    ) -> Result<bool> {
        let pending = self
            .store
            .pending_actions(anchor)
            .map_err(pimdir_error)
            .with_context(|| format!("Read the queue of `{anchor}`"))?;

        Ok(pending.iter().any(|row| match &row.action {
            PimdirAction::Unknown { kind, payload, .. } if kind == "collection-create" => {
                intent::PimdirCollectionCreate::from_payload(payload).is_ok_and(|create| {
                    create.source == source
                        && create.name == name
                        && create.parent.as_ref().map(|parent| parent.as_str()) == parent
                })
            }
            _ => false,
        }))
    }

    /// Queues renaming `mailbox` to `name`, returning the row and its
    /// performer.
    ///
    /// The mailbox keeps its parent, `name` being one level. An undeclaring
    /// store is refused as for a creation.
    pub fn rename_mailbox(&mut self, mailbox: &str, name: &str) -> Result<PimdirQueuedIntent> {
        let collection = self.hub_id(mailbox)?;
        let mut producer = self.producer()?;
        let Some(source) = self.performer(&producer, &collection, capability::COLLECTION_RENAME)?
        else {
            return Err(missing(
                "The sources of this store declare no capabilities, so its sync engine \
                 cannot rename a mailbox",
            ));
        };

        let enqueued = producer
            .enqueue_collection_rename(&collection, name, Some(&source))
            .map_err(pimdir_error)
            .with_context(|| format!("Queue the renaming of `{collection}` to `{name}`"))?;
        Ok(PimdirQueuedIntent::new(enqueued, source, Some(collection)))
    }

    /// Queues deleting `mailbox` and its messages, returning the row and
    /// its performer.
    ///
    /// Anchored on the mailbox itself; an undeclaring store is refused as
    /// for a creation.
    pub fn delete_mailbox(&mut self, mailbox: &str) -> Result<PimdirQueuedIntent> {
        let collection = self.hub_id(mailbox)?;
        let mut producer = self.producer()?;
        let Some(source) = self.performer(&producer, &collection, capability::COLLECTION_DELETE)?
        else {
            return Err(missing(
                "The sources of this store declare no capabilities, so its sync engine \
                 cannot delete a mailbox",
            ));
        };

        let enqueued = producer
            .enqueue_collection_delete(&collection, Some(&source))
            .map_err(pimdir_error)
            .with_context(|| format!("Queue the deletion of `{collection}`"))?;
        Ok(PimdirQueuedIntent::new(enqueued, source, Some(collection)))
    }

    /// Deletes each id `mailbox` holds, staged as `Remove` (the next sync
    /// pushes it as the backend's own disposal), returning how many it found.
    ///
    /// Unknown ids are skipped; one batch (pimdir STORAGE §15.1) stages
    /// nothing on a refusal. The remove resolves no conflict (§15.3): the
    /// owner parks it on a conflicted message, Himalaya deciding none.
    pub fn delete_messages(&mut self, mailbox: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        let collection = self.hub_id(mailbox)?;
        let Outcome {
            value: found,
            errors,
        } = self.found(&collection, ids)?;
        let actions: Vec<_> = found
            .iter()
            .map(|(id, seq)| {
                let action = PimdirAction::Remove {
                    seq: *seq,
                    if_match: None,
                    resolves: None,
                };
                (*id, action)
            })
            .collect();

        let rows = self.enqueue_all(&collection, &actions, |id| match id {
            Some(id) => format!("Stage delete of `{id}` in `{mailbox}`"),
            None => format!("Stage deletes in `{mailbox}`"),
        })?;
        warn_partials(&rows);
        Ok(Outcome {
            value: found.len(),
            errors,
        })
    }

    /// Stages one refiling action per id `from` holds, `build` deciding
    /// whether the source copy stays, returning how many it found.
    ///
    /// An unknown id is an item error; one batch (pimdir STORAGE §15.1)
    /// stages nothing on a refusal.
    fn refile(
        &mut self,
        from: &str,
        to: &str,
        ids: &[&str],
        build: fn(i64, PimdirCollectionId) -> PimdirAction,
    ) -> Result<Outcome<usize>> {
        let source = self.hub_id(from)?;
        let target = PimdirCollectionId(self.hub_id(to)?);
        let Outcome {
            value: found,
            errors,
        } = self.found(&source, ids)?;
        let actions: Vec<_> = found
            .iter()
            .map(|(id, seq)| (*id, build(*seq, target.clone())))
            .collect();

        let rows = self.enqueue_all(&source, &actions, |id| match id {
            Some(id) => format!("Stage refile of `{id}` from `{from}` to `{to}`"),
            None => format!("Stage refiles from `{from}` to `{to}`"),
        })?;
        warn_partials(&rows);
        Ok(Outcome {
            value: found.len(),
            errors,
        })
    }

    /// The item behind a public id, or `None` when the collection holds none.
    fn get(&self, collection: &str, id: &str) -> Result<Option<PimdirItem>> {
        self.store
            .get_item(collection, parse_id(id)?)
            .map_err(pimdir_error)
            .with_context(|| format!("Read `{id}` in `{collection}`"))
    }

    /// The public ids of `ids` the collection holds, so a stale id is an
    /// item error, not parked much later; a malformed one fails.
    fn found<'a>(&self, collection: &str, ids: &[&'a str]) -> Result<Outcome<Vec<(&'a str, i64)>>> {
        let mut found = Outcome::from(Vec::with_capacity(ids.len()));
        for id in ids {
            match self.get(collection, id)? {
                Some(item) => found.value.push((*id, item.seq)),
                None => found.errors.push(missing_message(id)),
            }
        }
        Ok(found)
    }

    /// Walks a mailbox newest first by keyset pages from below `start`,
    /// `visit` stopping the walk or sizing the next page.
    ///
    /// `unread` reads committed rows only: the caller checks
    /// `PimdirReader::overlay_quiet`.
    fn walk(
        &self,
        collection: &str,
        start: Option<(&str, i64)>,
        unread: bool,
        first: usize,
        mut visit: impl FnMut(PimdirItem) -> ControlFlow<(), usize>,
    ) -> Result<()> {
        let mut after = start.map(|(key, seq)| (key.to_owned(), seq));
        let mut limit = first.max(1);
        loop {
            let asked = limit;
            let cursor = after.as_ref().map(|(key, seq)| (key.as_str(), *seq));
            let page = self.page(collection, cursor, unread, asked)?;
            let read = page.len();
            for item in page {
                after = Some((item.sort_key.clone(), item.seq));
                match visit(item) {
                    ControlFlow::Break(()) => return Ok(()),
                    ControlFlow::Continue(next) => limit = next.max(1),
                }
            }
            if read < asked {
                return Ok(());
            }
        }
    }

    /// One keyset page of [`Self::walk`], newest first below `after`.
    fn page(
        &self,
        collection: &str,
        after: Option<(&str, i64)>,
        unread: bool,
        limit: usize,
    ) -> Result<Vec<PimdirItem>> {
        if !unread {
            return self
                .store
                .list_summaries(collection, after, limit)
                .map_err(pimdir_error)
                .with_context(|| format!("List items in `{collection}`"));
        }

        let filter = PimdirMailFilter {
            seen: Some(false),
            attachment: None,
        };
        let cursor = after.map(|(key, seq)| PimdirMailCursor {
            sort_key: key.to_owned(),
            seq,
            collection: collection.to_owned(),
        });
        let entries = self
            .store
            .list_mail_page_filtered(&[collection], filter, None, cursor.as_ref(), limit)
            .map_err(pimdir_error)
            .with_context(|| format!("List unread items in `{collection}`"))?;
        Ok(entries.into_iter().map(|entry| entry.item).collect())
    }

    /// Pulls every live item of a collection with its summary, newest
    /// first, for the unified commands to paginate in memory.
    fn scan_items(&self, collection: &str) -> Result<Vec<PimdirItem>> {
        let mut all: Vec<PimdirItem> = Vec::new();
        loop {
            let after = all.last().map(|item| (item.sort_key.as_str(), item.seq));
            let page = self
                .store
                .list_summaries(collection, after, SCAN_BATCH)
                .map_err(pimdir_error)
                .with_context(|| format!("List items in `{collection}`"))?;
            let n = page.len();
            all.extend(page);
            if n < SCAN_BATCH {
                break;
            }
        }
        Ok(all)
    }

    /// The mailbox's parked rows in append order, left to an operator
    /// (pimdir STORAGE §15.3) and shown by no other listing.
    pub fn parked_actions(&self, mailbox: &str) -> Result<Vec<PimdirParkedAction>> {
        let collection = self.hub_id(mailbox)?;
        let parked = self
            .store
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
    /// The store's bodiless count reads committed rows only, so it serves
    /// only where `PimdirReader::overlay_quiet`; elsewhere the items are
    /// walked.
    fn count_bodies(&self, collection: &str, total: u64) -> Result<u64> {
        let quiet = self
            .store
            .overlay_quiet(collection)
            .map_err(pimdir_error)
            .with_context(|| format!("Read the queue of `{collection}`"))?;

        if quiet {
            let coverage = self
                .store
                .search_coverage(&[collection], None, None)
                .map_err(pimdir_error)
                .with_context(|| format!("Count the bodies of `{collection}`"))?;
            let bodiless: u64 = coverage.local.kinds.values().map(|k| k.bodiless).sum();
            return Ok(total.saturating_sub(bodiless));
        }

        let mut hydrated = 0;
        self.walk(collection, None, false, SCAN_BATCH, |item| {
            hydrated += u64::from(item.object.is_some());
            ControlFlow::Continue(SCAN_BATCH)
        })?;
        Ok(hydrated)
    }

    /// What the store holds of the account, as `pimdir status` reports it,
    /// local bodies counted off the summaries, no body opened.
    pub fn status(&self) -> Result<PimdirStatusOutput> {
        let accounts = self
            .store
            .list_accounts()
            .map_err(pimdir_error)
            .context("List the pimdir store accounts")?;
        let mut collections = self.mail_collections()?;
        collections.sort_by(|a, b| a.id.cmp(&b.id));

        let mut mailboxes = Vec::new();
        let mut refused = Vec::new();

        for collection in &collections {
            let id = collection.id.as_str();
            refused.extend(
                self.collection_refusals(collection.id.clone())?
                    .into_iter()
                    .map(|row| PimdirRefusedStatus {
                        mailbox_id: row.collection,
                        item_id: row.item_id,
                        source: row.source,
                        reason: row.reason,
                        refused_at: row.refused_at,
                    }),
            );

            let total = self
                .store
                .count_items(id)
                .map_err(pimdir_error)
                .with_context(|| format!("Count items in `{id}`"))?;
            let hydrated = self.count_bodies(id, total)?;
            let queued = self
                .store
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

        let identity = self.store_identity()?;
        let parked = self
            .store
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
            account: self.account.clone(),
            accounts,
            mailboxes,
            parked,
            refused,
        })
    }
}

/// The pimdir STORAGE Annex B name of a write, as a store's sources
/// declare it (`mailbox.` read as `collection.`, the trash a move).
///
/// `None` for a read, answered locally, and an account feature, not held.
fn annex_b_name(capability: PimCapability) -> Option<&'static str> {
    let name = match capability {
        PimCapability::MailboxCreate => "collection.create",
        PimCapability::MailboxRename => "collection.rename",
        PimCapability::MailboxDelete => "collection.delete",
        PimCapability::MessageAdd => "mail.message.add",
        PimCapability::MessageCopy => "mail.message.copy",
        PimCapability::MessageMove | PimCapability::MessageTrash => "mail.message.move",
        PimCapability::MessageRemove => "mail.message.remove",
        PimCapability::FlagsSeen => "mail.flags.seen",
        PimCapability::FlagsAnswered => "mail.flags.answered",
        PimCapability::FlagsFlagged => "mail.flags.flagged",
        PimCapability::FlagsDraft => "mail.flags.draft",
        PimCapability::FlagsImportant => "mail.flags.important",
        PimCapability::FlagsJunk => "mail.flags.junk",
        PimCapability::Submit => "mail.submit",
        PimCapability::SubmitCopy => "mail.submit.copy",
        PimCapability::MailboxList
        | PimCapability::EnvelopeList
        | PimCapability::EnvelopeSearch
        | PimCapability::Search(_)
        | PimCapability::MessageRead
        | PimCapability::AttachmentList
        | PimCapability::Vacation => return None,
    };

    Some(name)
}

/// Logs each partial support the gate (pimdir STORAGE §15.6) passed `rows`
/// with.
fn warn_partials(rows: &[PimdirEnqueued]) {
    for partial in rows.iter().flat_map(|row| &row.partial) {
        warn!("{partial}");
    }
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

/// Builds a unified [`Envelope`] from a stored item (no body read): the
/// flags from the item, the display fields from its mail summary.
///
/// Its id is the item's short store-global sequence number, not its long
/// link id.
pub(crate) fn envelope_from_item(item: &PimdirItem) -> Envelope {
    envelope(
        item.seq.to_string(),
        &item.flags,
        mail_summary(item.summary.as_ref()),
    )
}

/// The mail summary a read carries, none for an unfetched or non-mail item.
fn mail_summary(summary: Option<&PimdirSummary>) -> Option<&PimdirMailSummary> {
    match summary {
        Some(PimdirSummary::Mail(mail)) => Some(mail),
        _ => None,
    }
}

/// Builds an envelope from a flag set and a mail summary, `id` being the
/// public `seq`.
pub(crate) fn envelope(
    id: String,
    flags: &PimdirFlags,
    summary: Option<&PimdirMailSummary>,
) -> Envelope {
    let mail = summary.cloned().unwrap_or_default();

    Envelope {
        id,
        message_id: mail.message_id,
        in_reply_to: mail.in_reply_to,
        flags: known_flags(flags),
        subject: Some(mail.subject).filter(|subject| !subject.is_empty()),
        from: mail.from.into_iter().map(address).collect(),
        to: mail.to.into_iter().map(address).collect(),
        date: mail
            .date
            .as_deref()
            .and_then(|date| DateTime::parse_from_rfc3339(date).ok()),
        size: mail.size,
        has_attachment: mail.attachment,
    }
}

/// The flags of a set as unified ones, none when the set is unknown.
fn known_flags(flags: &PimdirFlags) -> BTreeSet<Flag> {
    flags
        .known()
        .map(|flags| {
            flags
                .iter()
                .map(|raw| Flag::from_raw(raw.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// A summary's canonical address as the unified one.
fn address(address: PimdirAddress) -> Address {
    Address {
        name: address.name,
        email: address.address,
    }
}

/// A mailbox with what the store says it holds of its server.
#[derive(Clone, Debug)]
pub struct PimdirCoveredMailbox {
    /// The mailbox, with both counts.
    pub mailbox: Mailbox,
    /// The scope its sources' last closed rounds covered and when, `None`
    /// before every source closed one.
    pub coverage: Option<PimdirCoverage>,
    /// The round a source has under way, if any.
    pub round: Option<PimdirRoundState>,
}

/// A message staged for the owner: the queue row it waits in, and the link
/// id it is filed under once applied.
#[derive(Clone, Debug)]
pub struct PimdirStaged {
    /// The queue row id, which `pimdir queue show` and `cancel` take.
    pub queue_id: PimdirActionHandle,
    /// The link id the message is stored under, the id its write's
    /// receipt prints.
    pub link_id: String,
}

/// A message queued for sending.
#[derive(Clone, Debug)]
pub struct PimdirSubmitted {
    /// The `submit` row and the message's link id.
    pub staged: PimdirStaged,
    /// Whether the intent carries the copy, filed by the owner once sent.
    pub carried: bool,
}

/// A mailbox creation, renaming or deletion queued for the owner.
#[derive(Clone, Debug)]
pub struct PimdirQueuedIntent {
    /// The `collection-create`, `collection-rename` or `collection-delete`
    /// row.
    pub queue_id: PimdirActionHandle,
    /// The source that performs it on its server.
    pub source: String,
    /// The mailbox it renames or deletes, `None` for a creation, the new
    /// mailbox's id arriving with the sync.
    pub mailbox: Option<String>,
}

impl PimdirQueuedIntent {
    /// The intent `enqueued` queued for `source` on `mailbox`, warning of
    /// each partial support (pimdir STORAGE §15.6).
    fn new(enqueued: PimdirEnqueued, source: String, mailbox: Option<String>) -> Self {
        for partial in &enqueued.partial {
            warn!("{partial}");
        }
        Self {
            queue_id: enqueued.handle,
            source,
            mailbox,
        }
    }
}

/// A flag change staged on one message for the owner.
#[derive(Clone, Debug)]
pub struct PimdirFlagged {
    /// The message's public id.
    pub id: String,
    /// The `set-flags` row it waits in, `None` when the change left the
    /// message as it shows and nothing was staged.
    pub queue_id: Option<PimdirActionHandle>,
    /// Each partial support the source declares, as worded: the row is
    /// queued, but the server may keep less than it asks.
    pub partial: Vec<String>,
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

/// Applies a flag op to a base set, producing the set `SetFlags` stores.
///
/// An add or remove on an unknown base is refused, as it would erase the
/// server's set. Flags match as [`Flag`]s, so `\seen` or Thunderbird's
/// `Junk` is the marker an add of `\Seen` or `$Junk` keeps.
fn apply_flag_op(current: &PimdirFlags, flags: &[Flag], op: FlagOp) -> Result<PimdirFlags> {
    if matches!(op, FlagOp::Set) {
        return apply_flag_op(&PimdirFlags::Known(Default::default()), flags, FlagOp::Add);
    }
    let Some(current) = current.known() else {
        bail!("its flags were never synced: sync first, or replace them with `flag set`");
    };
    match op {
        FlagOp::Set => unreachable!("handled above"),
        FlagOp::Add => {
            let mut set = current.clone();
            for flag in flags {
                if !set.iter().any(|raw| Flag::from_raw(raw.as_str()) == *flag) {
                    set.insert(flag.raw().to_string());
                }
            }
            Ok(PimdirFlags::Known(set))
        }
        FlagOp::Remove => {
            let mut set = current.clone();
            set.retain(|raw| !flags.contains(&Flag::from_raw(raw.as_str())));
            Ok(PimdirFlags::Known(set))
        }
    }
}

/// Parses a message id, the public `seq`, off the command line, with a clear
/// error for a non-numeric one.
fn parse_id(id: &str) -> Result<i64> {
    id.parse::<i64>()
        .map_err(|_| message_not_found(format!("Invalid message id `{id}` (expected a number)")))
}

/// The top-level `and` clauses the store's reads express, every clause
/// still matched in memory, so a bound only skips unmatchable rows.
///
/// Bounds are UTC days compared with the sort key, the summary date as
/// `YYYY-MM-DDTHH:MM:SSZ` (pimdir STORAGE §9.3, Annex A.1), which sorts
/// at or above its day's key and below the next.
#[derive(Debug, Default, PartialEq)]
struct PimdirPushdown {
    /// The lowest sort key a match can have, inclusive: an undated row
    /// sorts below any.
    from: Option<String>,
    /// The sort key every match sorts below.
    before: Option<String>,
    /// Whether only unread mail matches: `not flag seen`.
    unread: bool,
}

impl PimdirPushdown {
    fn of(filter: &PimSearchFilter) -> Self {
        let mut pushdown = Self::default();
        pushdown.add(filter);
        pushdown
    }

    /// Narrows the bounds by `clause`, never past what it matches: the
    /// filter still runs on every row the walk reads.
    fn add(&mut self, clause: &PimSearchFilter) {
        use PimSearchFilter as Q;

        match clause {
            Q::And(left, right) => {
                self.add(left);
                self.add(right);
            }
            Q::Date(day) => {
                self.raise(day_key(*day));
                self.lower(next_day_key(*day));
            }
            Q::AfterDate(day) => self.raise(next_day_key(*day)),
            Q::BeforeDate(day) => self.lower(day_key(*day)),
            Q::Not(inner) => match inner.as_ref() {
                Q::AfterDate(day) => self.lower(next_day_key(*day)),
                Q::Flag(flag) if flag.iana == Some(PimFlagIana::Seen) => self.unread = true,
                _ => {}
            },
            _ => {}
        }
    }

    fn raise(&mut self, key: Option<String>) {
        if let Some(key) = key
            && self.from.as_ref().is_none_or(|from| key > *from)
        {
            self.from = Some(key);
        }
    }

    fn lower(&mut self, key: Option<String>) {
        if let Some(key) = key
            && self.before.as_ref().is_none_or(|before| key < *before)
        {
            self.before = Some(key);
        }
    }
}

/// Whether a filter holds a body clause anywhere, which only a body read
/// answers.
fn reads_body(filter: &PimSearchFilter) -> bool {
    use PimSearchFilter as Q;

    match filter {
        Q::And(left, right) | Q::Or(left, right) => reads_body(left) || reads_body(right),
        Q::Not(inner) => reads_body(inner),
        Q::Body(_) | Q::Text(_) => true,
        _ => false,
    }
}

/// A day as the sort key it bounds, `None` for a year the key's four
/// digits cannot spell.
fn day_key(day: NaiveDate) -> Option<String> {
    (0..=9999)
        .contains(&day.year())
        .then(|| day.format("%Y-%m-%d").to_string())
}

/// The day after `day` as a sort key.
fn next_day_key(day: NaiveDate) -> Option<String> {
    day.succ_opt().and_then(day_key)
}

/// Whether a search order is the store's own (none, or `date desc`), the
/// undated last and ties in the order read.
fn is_store_order(sort: Option<&PimSearchSort>) -> bool {
    sort.is_none_or(|sort| sort.key == PimSearchSortKey::Date && sort.descending)
}

/// A page of search hits, and whether a page follows.
type Searched = (Vec<PimEnvelope>, bool);

/// Whether a row's sort key is its summary date as `YYYY-MM-DDTHH:MM:SSZ`
/// (empty when undated), which the search bounds and early stop rest on.
fn in_store_order(item: &PimdirItem) -> bool {
    let date = mail_summary(item.summary.as_ref())
        .and_then(|mail| mail.date.as_deref())
        .filter(|date| DateTime::parse_from_rfc3339(date).is_ok());
    match date {
        None => item.sort_key.is_empty(),
        Some(date) => {
            date == item.sort_key
                && NaiveDateTime::parse_from_str(date, KEY_FORMAT)
                    .is_ok_and(|at| at.format(KEY_FORMAT).to_string() == date)
        }
    }
}

/// Where a 1-indexed page ends in the full listing, `None` with no page
/// size, which asks for everything.
fn page_end(page: Option<u32>, page_size: Option<u32>) -> Option<usize> {
    let size = page_size? as usize;
    let page = page.unwrap_or(1).max(1) as usize;
    Some((page - 1).saturating_mul(size).saturating_add(size))
}

/// 1-indexed in-memory pagination; `page_size = None` returns the full slice.
fn paginate<T>(items: Vec<T>, page: Option<u32>, page_size: Option<u32>) -> Vec<T> {
    let Some(size) = page_size else {
        return items;
    };
    if size == 0 {
        return Vec::new();
    }
    let page = page.unwrap_or(1).max(1);
    let skip = ((page - 1) as usize).saturating_mul(size as usize);
    if skip >= items.len() {
        return Vec::new();
    }
    items.into_iter().skip(skip).take(size as usize).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use io_pimdir::{
        object::PimdirHash,
        placement::{PimdirLevel, PimdirLinkId},
    };
    use rusqlite::params;
    use serde_json::json;

    use super::*;
    use crate::config::pimdir::PimdirConfig;

    /// The envelopes of a listing page, its count left out.
    trait ListEnvelopes {
        fn list_envelopes(
            &mut self,
            mailbox: &str,
            page: Option<u32>,
            page_size: Option<u32>,
            with_attachment: bool,
        ) -> Result<Vec<Envelope>>;
    }

    impl ListEnvelopes for PimdirPimBackend {
        fn list_envelopes(
            &mut self,
            mailbox: &str,
            page: Option<u32>,
            page_size: Option<u32>,
            with_attachment: bool,
        ) -> Result<Vec<Envelope>> {
            self.list_envelopes_counted(mailbox, page, page_size, with_attachment)
                .map(|(page, _)| page.envelopes)
        }
    }

    /// The ids of search hits, in their order.
    fn ids(envelopes: &[PimEnvelope]) -> Vec<&str> {
        Vec::from_iter(envelopes.iter().map(|envelope| envelope.id.as_str()))
    }

    /// Reads `text` as pimdir SEARCH §8, then an optional ` sort:<order>`,
    /// at 2026-11-21T12:00:00Z in UTC.
    fn search_query(text: &str) -> SearchEmailsQuery {
        use clap::ValueEnum;
        use io_pimdir::search::query::PimdirQuery;
        use jiff::tz::TimeZone;

        use crate::unified::email::search::query::SearchEmailsOrder;

        let (text, order) = match text
            .rsplit_once(" sort:")
            .or(text.strip_prefix("sort:").map(|o| ("", o)))
        {
            Some((text, order)) => (
                text,
                Some(SearchEmailsOrder::from_str(order, false).unwrap()),
            ),
            None => (text, None),
        };
        let query = match text.trim().is_empty() {
            true => None,
            false => Some(PimdirQuery::parse(text).unwrap()),
        };
        SearchEmailsQuery::new(query, order, 1_795_262_400, TimeZone::UTC).unwrap()
    }

    /// A mailbox carries the role its server stated, which the sync engine
    /// recorded in the store (pimdir STORAGE §14), and none otherwise.
    #[test]
    fn a_mailbox_lists_the_role_its_store_records() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = io_pimdir::client::PimdirStore::open(dir.path())
                .unwrap()
                .for_account("work");
            for id in ["imap/INBOX", "imap/Sent Items", "imap/Work"] {
                store.ensure_collection(id, MAIL_KIND).unwrap();
            }
            store
                .set_collection_role("imap/INBOX", Some("inbox"))
                .unwrap();
            store
                .set_collection_role("imap/Sent Items", Some("sent"))
                .unwrap();
        }

        let mut client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();
        let roles: Vec<(String, Option<MailboxRole>)> = client
            .list_mailboxes(false)
            .unwrap()
            .into_iter()
            .map(|mailbox| (mailbox.id, mailbox.role))
            .collect();
        assert_eq!(
            roles,
            [
                ("imap/INBOX".into(), Some(MailboxRole::Inbox)),
                ("imap/Sent Items".into(), Some(MailboxRole::Sent)),
                ("imap/Work".into(), None),
            ]
        );
    }

    /// A role name addresses the mailbox the store records it on, after the
    /// collection ids; a name does not.
    #[test]
    fn a_role_name_addresses_its_mailbox() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
            for id in ["imap/INBOX", "imap/Trash", "imap/Bin", "imap/Junk"] {
                store.ensure_collection(id, MAIL_KIND).unwrap();
            }
            store
                .set_collection_role("imap/INBOX", Some("inbox"))
                .unwrap();
            for id in ["imap/Trash", "imap/Bin"] {
                store.set_collection_role(id, Some("trash")).unwrap();
            }
        }
        let mut client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();

        assert_eq!(client.hub_id("inbox").unwrap(), "imap/INBOX");
        assert_eq!(client.hub_id("INBOX").unwrap(), "imap/INBOX");
        assert!(client.list_envelopes("inbox", None, None, false).is_ok());
        assert_eq!(client.hub_id("imap/Junk").unwrap(), "imap/Junk");
        let err = client.hub_id("junk").unwrap_err().to_string();
        assert!(err.contains("not found"), "{err}");
        assert_eq!(client.hub_id("trash").unwrap(), "imap/Bin");
        assert_eq!(
            client.role_mailbox_id(&MailboxRole::Inbox).unwrap(),
            Some("imap/INBOX".into())
        );
        assert_eq!(client.role_mailbox_id(&MailboxRole::Sent).unwrap(), None);
    }

    /// A mailbox carries the coverage its sources' closed rounds left and
    /// the round one has under way; one no round closed on carries none.
    #[test]
    fn a_mailbox_lists_its_coverage_and_round() {
        use io_pimdir::{
            change::PimdirWriteOp,
            collection::{PimdirCollectionId, PimdirScope},
        };

        let dir = tempfile::tempdir().unwrap();
        {
            let mut store = io_pimdir::client::PimdirStore::open(dir.path())
                .unwrap()
                .for_source("imap")
                .unwrap();
            for id in ["imap/INBOX", "imap/Work"] {
                store.ensure_collection(id, MAIL_KIND).unwrap();
            }
            let inbox = PimdirCollectionId("imap/INBOX".into());
            let work = PimdirCollectionId("imap/Work".into());
            store
                .write(vec![
                    PimdirWriteOp::OpenRound {
                        collection: inbox.clone(),
                        scope: PimdirScope::since("2026-09-07T00:00:00Z"),
                        band: false,
                    },
                    PimdirWriteOp::CloseRound {
                        collection: inbox.clone(),
                        coverage: PimdirScope::since("2026-09-07T00:00:00Z"),
                        checkpoint: None,
                    },
                ])
                .unwrap();
            store
                .write(vec![PimdirWriteOp::OpenRound {
                    collection: inbox,
                    scope: PimdirScope::unbounded(),
                    band: false,
                }])
                .unwrap();
            store
                .write(vec![PimdirWriteOp::OpenRound {
                    collection: work,
                    scope: PimdirScope::since("2026-09-07T00:00:00Z"),
                    band: false,
                }])
                .unwrap();
        }

        let mut client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();
        let mailboxes = client.list_covered_mailboxes().unwrap();
        assert_eq!(mailboxes.len(), 2);

        let inbox = &mailboxes[0];
        assert_eq!(inbox.mailbox.id, "imap/INBOX");
        assert_eq!(
            (inbox.mailbox.total, inbox.mailbox.unread),
            (Some(0), Some(0))
        );
        let coverage = inbox.coverage.as_ref().expect("a closed round covers");
        assert_eq!(
            coverage.scope.since.as_deref(),
            Some("2026-09-07T00:00:00Z")
        );
        assert_eq!(coverage.scope.until, None);
        assert!(!coverage.at.is_empty());
        let round = inbox.round.as_ref().expect("a round is under way");
        assert_eq!(round.scope, PimdirScope::unbounded());

        let work = &mailboxes[1];
        assert_eq!(work.mailbox.id, "imap/Work");
        assert_eq!(work.coverage, None);
        assert_eq!(
            work.round
                .as_ref()
                .map(|round| round.scope.since.as_deref()),
            Some(Some("2026-09-07T00:00:00Z"))
        );
    }

    /// The attachment mark reads as stored: set, cleared, or not known.
    #[test]
    fn the_attachment_mark_reads_as_stored() {
        for (mark, json) in [
            (Some(true), json!(true)),
            (Some(false), json!(false)),
            (None, serde_json::Value::Null),
        ] {
            let envelope = envelope_from_item(&item(
                1,
                "x@y",
                known(&[]),
                PimdirMailSummary {
                    attachment: mark,
                    ..Default::default()
                },
            ));
            assert_eq!(envelope.has_attachment, mark);
            assert_eq!(
                serde_json::to_value(&envelope).unwrap()["hasAttachment"],
                json
            );
        }
    }

    /// A stored item at the `Meta` tier: a mail summary and no body.
    fn item(seq: i64, link_id: &str, flags: PimdirFlags, mail: PimdirMailSummary) -> PimdirItem {
        PimdirItem {
            seq,
            link_id: PimdirLinkId(link_id.into()),
            flags,
            sort_key: String::new(),
            object: None,
            level: PimdirLevel::Meta,
            summary: Some(PimdirSummary::Mail(mail)),
            retention: None,
        }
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

    #[test]
    fn envelope_is_built_from_the_summary_without_a_body() {
        let item = item(
            42,
            "x@y",
            known(&["\\Seen"]),
            PimdirMailSummary {
                message_id: Some("x@y".into()),
                in_reply_to: vec!["parent@y".into()],
                subject: "Hi".into(),
                date: Some("2026-08-01T10:00:00Z".into()),
                size: Some(99),
                attachment: Some(true),
                from: vec![person("a@x.org", Some("Alice"))],
                to: vec![person("b@x.org", None)],
                ..Default::default()
            },
        );
        let envelope = envelope_from_item(&item);
        assert_eq!(envelope.id, "42");
        assert_eq!(envelope.message_id.as_deref(), Some("x@y"));
        assert_eq!(envelope.in_reply_to, ["parent@y"]);
        assert_eq!(envelope.subject.as_deref(), Some("Hi"));
        assert_eq!(envelope.from[0].email, "a@x.org");
        assert_eq!(envelope.from[0].name.as_deref(), Some("Alice"));
        assert_eq!(envelope.to[0].email, "b@x.org");
        assert_eq!(envelope.to[0].name, None);
        assert_eq!(
            envelope.date.map(|date| date.to_rfc3339()).as_deref(),
            Some("2026-08-01T10:00:00+00:00")
        );
        assert_eq!(envelope.size, Some(99));
        assert_eq!(envelope.has_attachment, Some(true));
        assert!(envelope.flags.iter().any(|f| f.raw() == "\\Seen"));
    }

    /// A `Message-ID` held twice is keyed apart under a minted one, and
    /// both list as envelopes under distinct `seq`s, the minted key hidden.
    #[test]
    fn two_items_sharing_a_message_id_project_two_public_ids() {
        let twice = || PimdirMailSummary {
            message_id: Some("twice@host".into()),
            subject: "Twice".into(),
            ..Default::default()
        };

        let bare = envelope_from_item(&item(11, "twice@host", known(&[]), twice()));
        let minted = envelope_from_item(&item(12, "dup:twice@host#1174", known(&[]), twice()));

        assert_eq!(bare.message_id.as_deref(), Some("twice@host"));
        assert_eq!(bare.message_id, minted.message_id);
        assert_eq!(bare.id, "11");
        assert_eq!(minted.id, "12");
        assert!(!minted.id.contains("dup:"), "got {}", minted.id);
    }

    /// Markers nobody has read are not markers nobody holds: an item enumerated
    /// but never fetched must not render as a message with no flags at all.
    #[test]
    fn an_unread_flag_set_renders_as_no_flags_rather_than_panicking() {
        let item = PimdirItem {
            seq: 1,
            link_id: PimdirLinkId("x@y".into()),
            flags: PimdirFlags::Unknown,
            sort_key: String::new(),
            object: None,
            level: PimdirLevel::Meta,
            summary: None,
            retention: None,
        };
        let envelope = envelope_from_item(&item);
        assert!(envelope.flags.is_empty());
        assert_eq!(envelope.id, "1");
        assert_eq!(envelope.subject, None);
    }

    #[test]
    fn flag_ops_add_set_and_remove() {
        let base = known(&["\\Seen"]);
        let flagged = [Flag::from_raw("\\Flagged")];
        let added = apply_flag_op(&base, &flagged, FlagOp::Add).unwrap();
        assert!(added.contains("\\Seen") && added.contains("\\Flagged"));
        let set = apply_flag_op(&base, &flagged, FlagOp::Set).unwrap();
        assert!(!set.contains("\\Seen") && set.contains("\\Flagged"));
        let seen = [Flag::from_raw("\\Seen")];
        let removed = apply_flag_op(&base, &seen, FlagOp::Remove).unwrap();
        assert!(!removed.contains("\\Seen"));
    }

    /// An add or remove onto an unknown set is refused, as it would erase
    /// the server's set; a set replaces it anyway, so it stages.
    #[test]
    fn a_flag_op_on_an_unknown_set_is_refused_but_a_set() {
        let seen = [Flag::from_raw("\\Seen")];
        for op in [FlagOp::Add, FlagOp::Remove] {
            let err = apply_flag_op(&PimdirFlags::Unknown, &seen, op)
                .unwrap_err()
                .to_string();
            assert!(err.contains("never synced"), "{err}");
        }

        let staged = apply_flag_op(&PimdirFlags::Unknown, &seen, FlagOp::Set).unwrap();
        assert_eq!(staged.known().map(BTreeSet::len), Some(1));
        assert!(staged.contains("\\Seen"));
    }

    /// A queued add's row takes its subject from the pinned body and names
    /// the receipt's link id, with no placeholder for the missing id.
    #[test]
    fn a_queued_creation_names_its_link_id_and_its_subject() {
        let (_dir, mut client) = sent_store();
        let body = b"Message-ID: <draft@x.org>\r\nSubject: Re: lunch\r\n\r\nbody";
        let staged = client.add_message("imap/Sent", &[], body.to_vec()).unwrap();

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
        let (dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
        let other = b"Message-ID: <d2@x.org>\r\nSubject: other\r\n\r\nhello";
        client
            .add_message("imap/Sent", &[], other.to_vec())
            .unwrap();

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

        use crate::{account::context::Account, pimdir::queue::list::PimdirQueueListCommand};

        let (dir, mut client) = sent_store();
        let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        store.ensure_collection("imap/INBOX", MAIL_KIND).unwrap();
        drop(store);
        syncs(dir.path());
        client
            .send_message(Some("imap/Sent"), RAW.to_vec(), false)
            .unwrap();

        let list = |client: &mut PimdirPimBackend, args: &[&str]| {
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
    fn sent_store() -> (tempfile::TempDir, PimdirPimBackend) {
        let dir = tempfile::tempdir().unwrap();
        let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        store.ensure_collection("imap/Sent", MAIL_KIND).unwrap();
        drop(store);

        let config = crate::config::pimdir::PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        };
        (dir, PimdirPimBackend::new(config).unwrap())
    }

    const RAW: &[u8] = b"From: a@x.org\r\nTo: b@y.org\r\nBcc: c@y.org\r\nSubject: hi\r\n\r\nhello";

    #[test]
    fn a_sent_message_is_one_submit_row_with_its_envelope() {
        let (dir, mut client) = sent_store();
        syncs(dir.path());

        client
            .send_message(Some("imap/Sent"), RAW.to_vec(), false)
            .unwrap();

        let pending = client.store.pending_actions("imap/Sent").unwrap();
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

    #[test]
    fn a_send_asking_for_a_copy_leaves_it_to_the_caller_on_an_undeclared_owner() {
        let (dir, mut client) = sent_store();
        syncs(dir.path());

        let carried = client
            .send_message(Some("imap/Sent"), RAW.to_vec(), true)
            .unwrap();

        assert!(!carried.carried);
        let pending = client.store.pending_actions("imap/Sent").unwrap();
        let PimdirAction::Unknown { payload, .. } = &pending[0].action else {
            panic!("expected a submit intent, got {:?}", pending[0].action);
        };
        let payload: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert!(payload.get("copy").is_none());
    }

    #[test]
    fn a_send_asking_for_a_copy_carries_it_in_the_intent() {
        let (dir, mut client) = sent_store();
        declare(
            dir.path(),
            &[capability::MAIL_SUBMIT, capability::MAIL_SUBMIT_COPY],
        );

        let carried = client
            .send_message(Some("imap/Sent"), RAW.to_vec(), true)
            .unwrap();
        assert!(carried.carried);

        let pending = client.store.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 1, "the copy rides on the submit, not an add");
        let PimdirAction::Unknown {
            payload,
            object_hash,
            ..
        } = &pending[0].action
        else {
            panic!("expected a submit intent, got {:?}", pending[0].action);
        };
        assert_eq!(object_hash.as_ref(), Some(&client.blobs.hash(RAW)));
        let json: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(
            json,
            json!({
                "v": 1,
                "source": "imap",
                "from": "a@x.org",
                "rcpts": ["b@y.org", "c@y.org"],
                "subject": "hi",
                "copy": "imap/Sent",
            })
        );
        assert_eq!(
            PimdirSubmit::from_payload(payload).unwrap(),
            PimdirSubmit {
                source: "imap".into(),
                from: "a@x.org".into(),
                rcpts: vec!["b@y.org".into(), "c@y.org".into()],
                subject: Some("hi".into()),
                copy: Some(PimdirCollectionId("imap/Sent".into())),
            }
        );
    }

    #[test]
    fn a_send_with_no_mailbox_stages_nothing() {
        let (_dir, mut client) = sent_store();

        let err = client.send_message(None, RAW.to_vec(), false).unwrap_err();

        assert!(err.to_string().contains("mailbox.alias.sent"));
        assert!(
            client
                .store
                .pending_actions("imap/Sent")
                .unwrap()
                .is_empty()
        );
    }

    /// A `submit` names its performer, by default the mailbox's syncing
    /// source; with none the send is refused, not queued for nobody.
    #[test]
    fn a_send_no_source_performs_stages_nothing() {
        let (_dir, mut client) = sent_store();

        let err = client
            .send_message(Some("imap/Sent"), RAW.to_vec(), false)
            .unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::NoPerformer),
            "{err:#}"
        );
        assert!(
            client
                .store
                .pending_actions("imap/Sent")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_send_with_no_recipient_stages_nothing() {
        let (dir, mut client) = sent_store();
        syncs(dir.path());
        let raw = b"From: a@x.org\r\nSubject: hi\r\n\r\nhello".to_vec();

        assert!(client.send_message(Some("imap/Sent"), raw, false).is_err());
        assert!(
            client
                .store
                .pending_actions("imap/Sent")
                .unwrap()
                .is_empty()
        );
    }

    const DRAFT: &[u8] =
        b"Message-ID: <d1@x.org>\r\nFrom: a@x.org\r\nTo: b@y.org\r\nSubject: hi\r\n\r\nhello";

    #[test]
    fn an_added_message_names_its_queue_row_and_message_id() {
        let (_dir, mut client) = sent_store();

        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();

        assert_eq!(staged.link_id, "d1@x.org");
        let pending = client.store.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, staged.queue_id.id);
    }

    #[test]
    fn an_add_already_queued_is_refused_and_stages_nothing() {
        let (_dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();

        let err = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::ItemDuplicate),
            "{err:#}"
        );
        let pending = client.store.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, staged.queue_id.id);
    }

    #[test]
    fn an_add_the_mailbox_holds_is_refused_and_stages_nothing() {
        let (dir, mut client) = sent_store();
        let held = PimdirMailSummary {
            message_id: Some("d1@x.org".into()),
            ..Default::default()
        };
        seed(
            dir.path(),
            "imap/Sent",
            &[Seeded {
                handle: "1".into(),
                flags: known(&[]),
                summary: Some(held),
            }],
        );

        let err = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::ItemDuplicate),
            "{err:#}"
        );
        assert!(
            client
                .store
                .pending_actions("imap/Sent")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_refused_add_leaves_no_body_behind() {
        let (dir, mut client) = sent_store();
        let held = PimdirMailSummary {
            message_id: Some("d1@x.org".into()),
            ..Default::default()
        };
        seed(
            dir.path(),
            "imap/Sent",
            &[Seeded {
                handle: "1".into(),
                flags: known(&[]),
                summary: Some(held),
            }],
        );

        client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap_err();

        let body = client.blobs.path(&client.blobs.hash(DRAFT)).unwrap();
        assert!(!body.exists(), "a refused add left its body behind");
    }

    #[test]
    fn a_refused_send_leaves_no_body_behind() {
        let (dir, mut client) = sent_store();
        declare(dir.path(), &[capability::MAIL_SUBMIT]);

        let err = client
            .send_message(Some("imap/Sent"), RAW.to_vec(), true)
            .unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::Unsupported),
            "{err:#}"
        );
        let body = client.blobs.path(&client.blobs.hash(RAW)).unwrap();
        assert!(!body.exists(), "a refused send left its body behind");
    }

    #[test]
    fn a_sent_message_names_its_queue_row_and_message_id() {
        let (dir, mut client) = sent_store();
        syncs(dir.path());

        let sent = client
            .send_message(Some("imap/Sent"), DRAFT.to_vec(), false)
            .unwrap();

        assert_eq!(sent.staged.link_id, "d1@x.org");
        let pending = client.store.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending[0].id, sent.staged.queue_id.id);
    }

    /// Runs `stage` under a collector's exclusive staging lock (pimdir
    /// STORAGE §8), checking nothing lands before its release, the row after.
    fn assert_stages_after_the_collector(
        stage: impl FnOnce(&mut PimdirPimBackend) -> Result<i64> + Send + 'static,
    ) {
        let (dir, mut client) = sent_store();
        syncs(dir.path());
        let body = client.blobs.path(&client.blobs.hash(DRAFT)).unwrap();

        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.path().join("objects.lock"))
            .unwrap();
        lock.lock().unwrap();

        let staging = std::thread::spawn(move || {
            let id = stage(&mut client);
            (client, id)
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(
            !body.exists(),
            "a body was written while the collector held the lock"
        );

        lock.unlock().unwrap();
        let (client, id) = staging.join().unwrap();
        let id = id.unwrap();
        assert!(body.exists());
        let pending = client.store.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, id);
    }

    #[test]
    fn an_added_body_waits_for_the_collector() {
        assert_stages_after_the_collector(|client| {
            Ok(client
                .add_message("imap/Sent", &[], DRAFT.to_vec())?
                .queue_id
                .id)
        });
    }

    #[test]
    fn a_sent_body_waits_for_the_collector() {
        assert_stages_after_the_collector(|client| {
            Ok(client
                .send_message(Some("imap/Sent"), DRAFT.to_vec(), false)?
                .staged
                .queue_id
                .id)
        });
    }

    #[test]
    fn a_queue_row_is_pending_then_unknown_once_cancelled() {
        let (_dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();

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
        let (dir, mut client) = sent_store();
        let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
        store.ensure_collection("imap/Trash", MAIL_KIND).unwrap();
        drop(store);
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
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
            account::context::Account,
            pimdir::queue::{
                cancel::PimdirQueueCancelCommand, list::PimdirQueueListCommand,
                show::PimdirQueueShowCommand,
            },
        };

        let (dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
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
        let mut run = |args: &[&str], client: &mut PimdirPimBackend| {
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
        let (_dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();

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

        let (_dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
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
        let (dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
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
                .producer()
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
        let (dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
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
        let (dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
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

            let err = PimdirPimBackend::new(PimdirConfig {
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

        let client = PimdirPimBackend::new(PimdirConfig {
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

        let err = PimdirPimBackend::new(PimdirConfig {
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

        let err = PimdirPimBackend::new(PimdirConfig {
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

        let err = PimdirPimBackend::new(PimdirConfig {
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
    fn shared_store() -> (tempfile::TempDir, PimdirPimBackend, PimdirPimBackend) {
        let dir = tempfile::tempdir().unwrap();
        for account in ["work", "home"] {
            io_pimdir::client::PimdirStore::open(dir.path())
                .unwrap()
                .for_account(account)
                .ensure_collection(format!("{account}/INBOX"), MAIL_KIND)
                .unwrap();
        }

        let client = |account: &str| {
            PimdirPimBackend::new(PimdirConfig {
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
        let (_dir, mut work, mut home) = shared_store();
        let staged = home.add_message("home/INBOX", &[], DRAFT.to_vec()).unwrap();

        let err = work.cancel_queued(&staged.queue_id).unwrap_err();

        assert!(err.to_string().contains("account"), "{err}");
        assert_eq!(home.store.pending_actions("home/INBOX").unwrap().len(), 1);
        let ours = work.add_message("work/INBOX", &[], DRAFT.to_vec()).unwrap();
        assert_eq!(work.cancel_queued(&ours.queue_id).unwrap(), "add");
    }

    #[test]
    fn a_store_two_accounts_share_is_refused_without_an_account() {
        let (dir, _work, _home) = shared_store();

        let err = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .err()
        .unwrap()
        .to_string();

        assert!(err.contains("home, work"), "{err}");
        assert!(err.contains("pimdir.account"), "{err}");
    }

    #[test]
    fn a_sent_message_reads_applied_once_its_sender_acknowledges_it() {
        let (dir, mut client) = sent_store();
        syncs(dir.path());
        let sent = client
            .send_message(Some("imap/Sent"), DRAFT.to_vec(), false)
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
        let (dir, mut client) = sent_store();
        let staged = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();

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
        let item = client.get("imap/Sent", &seq.to_string()).unwrap().unwrap();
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

    #[test]
    fn a_mailbox_creation_is_one_intent_naming_its_performer() {
        let (dir, mut client) = sent_store();
        declare(dir.path(), &[capability::COLLECTION_CREATE]);

        let created = client.create_mailbox("Projets", Some("imap/Sent")).unwrap();

        assert_eq!(created.source, "imap");
        let pending = client.store.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, created.queue_id.id);
        let PimdirAction::Unknown { kind, payload, .. } = &pending[0].action else {
            panic!("expected an intent, got {:?}", pending[0].action);
        };
        assert_eq!(kind, "collection-create");
        let payload: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(
            payload,
            json!({
                "v": 1,
                "source": "imap",
                "name": "Projets",
                "parent": "imap/Sent",
            })
        );
    }

    #[test]
    fn a_mailbox_creation_at_the_top_has_no_parent() {
        let (dir, mut client) = sent_store();
        declare(dir.path(), &[capability::COLLECTION_CREATE]);

        client.create_mailbox("Projets", None).unwrap();

        let pending = client.store.pending_actions("imap/Sent").unwrap();
        let PimdirAction::Unknown { payload, .. } = &pending[0].action else {
            panic!("expected an intent, got {:?}", pending[0].action);
        };
        let payload: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert!(payload.get("parent").is_none());
    }

    #[test]
    fn a_mailbox_creation_no_source_performs_stages_nothing() {
        let (dir, mut client) = sent_store();

        assert!(client.create_mailbox("Projets", None).is_err());

        declare(dir.path(), &[capability::MAIL_SUBMIT]);
        assert!(client.create_mailbox("Projets", None).is_err());
        assert!(client.create_mailbox("", None).is_err());
        assert!(
            client
                .store
                .pending_actions("imap/Sent")
                .unwrap()
                .is_empty()
        );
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

        let pending = client.store.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 2, "{pending:?}");
    }

    /// A name the performer's source holds or has queued is refused
    /// `mailbox-duplicate`; another source's mailbox of that name is not.
    #[test]
    fn a_mailbox_the_store_lists_is_not_created_again() {
        let (dir, mut client) = sent_store();
        declare(dir.path(), &[capability::COLLECTION_CREATE]);
        for (id, name, source) in [
            ("imap/Sent", "Sent", "imap"),
            ("imap/Projets", "Projets", "imap"),
            ("imap/Sent/2025", "Sent/2025", "imap"),
            ("msgraph/AQMk", "Archives", "msgraph"),
        ] {
            let store = io_pimdir::client::PimdirStore::open(dir.path()).unwrap();
            store.ensure_collection(id, MAIL_KIND).unwrap();
            store.set_collection_name(id, name).unwrap();
            store
                .for_source(source)
                .unwrap()
                .write(vec![io_pimdir::change::PimdirWriteOp::SetCheckpoint {
                    collection: PimdirCollectionId(id.into()),
                    checkpoint: io_pimdir::collection::PimdirCheckpoint(Vec::new()),
                }])
                .unwrap();
        }

        for (name, parent, held) in [
            ("Projets", None, "imap/Projets"),
            ("2025", Some("imap/Sent"), "imap/Sent/2025"),
        ] {
            let err = client.create_mailbox(name, parent).unwrap_err();
            assert_eq!(
                pimalaya_cli::error::code_of::<ErrorCode>(&err),
                Some(ErrorCode::MailboxDuplicate),
                "{err:#}"
            );
            let sentence = format!("Cannot create mailbox `{name}`: it exists already");
            assert_eq!(err.to_string(), sentence);
            assert!(format!("{err:#}").contains(held), "{err:#}");
        }
        assert!(
            client
                .store
                .pending_actions("msgraph/AQMk")
                .unwrap()
                .is_empty()
        );
        for id in ["imap/Projets", "imap/Sent"] {
            assert!(client.store.pending_actions(id).unwrap().is_empty(), "{id}");
        }

        client.create_mailbox("Archives", None).unwrap();
        let err = client.create_mailbox("Archives", None).unwrap_err();
        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::MailboxDuplicate),
            "{err:#}"
        );
        client.create_mailbox("2026", Some("imap/Sent")).unwrap();
    }

    /// The one pending intent of `imap/Sent`: its row id, kind and payload.
    fn intent(client: &PimdirPimBackend) -> (i64, String, serde_json::Value) {
        let pending = client.store.pending_actions("imap/Sent").unwrap();
        assert_eq!(pending.len(), 1);
        let PimdirAction::Unknown { kind, payload, .. } = &pending[0].action else {
            panic!("expected an intent, got {:?}", pending[0].action);
        };
        let payload = serde_json::from_str(payload).unwrap();
        (pending[0].id, kind.clone(), payload)
    }

    #[test]
    fn the_store_says_which_writes_its_sources_serve() {
        let (dir, client) = sent_store();

        assert_eq!(
            client.store_support(PimCapability::FlagsSeen).unwrap(),
            None
        );

        declare(
            dir.path(),
            &[capability::MAIL_FLAGS_SEEN, capability::COLLECTION_RENAME],
        );

        let full = |capability| client.store_support(capability).unwrap().unwrap().level;
        assert_eq!(full(PimCapability::FlagsSeen), CapabilityLevel::Full);
        assert_eq!(full(PimCapability::MailboxRename), CapabilityLevel::Full);
        assert_eq!(full(PimCapability::FlagsAnswered), CapabilityLevel::None);
        assert_eq!(full(PimCapability::MailboxDelete), CapabilityLevel::None);

        assert_eq!(
            client.store_support(PimCapability::MessageRead).unwrap(),
            None
        );
    }

    /// A Graph source as neverest declares it, `msgraph/Drafts` and
    /// `msgraph/Archive`, `mail.message.add` `full` on drafts alone.
    fn drafts_only_store() -> (tempfile::TempDir, PimdirPimBackend) {
        use io_pimdir::capability::{PimdirCapability, PimdirSupport};

        let dir = tempfile::tempdir().unwrap();
        let mut store = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("msgraph")
            .unwrap();
        for id in ["msgraph/Drafts", "msgraph/Archive"] {
            store.ensure_collection(id, MAIL_KIND).unwrap();
            store
                .write(vec![io_pimdir::change::PimdirWriteOp::SetCheckpoint {
                    collection: PimdirCollectionId(id.into()),
                    checkpoint: io_pimdir::collection::PimdirCheckpoint(Vec::new()),
                }])
                .unwrap();
        }
        let add = |collection: Option<&str>, support, detail: Option<&str>| PimdirCapability {
            collection: collection.map(String::from),
            name: capability::MAIL_MESSAGE_ADD.into(),
            support,
            detail: detail.map(String::from),
        };
        let detail = "Drafts only: Graph creates every MIME message as a draft";
        store
            .declare(
                "msgraph",
                &[
                    add(None, PimdirSupport::None, Some(detail)),
                    add(Some("msgraph/Drafts"), PimdirSupport::Full, None),
                ],
            )
            .unwrap();
        drop(store);

        let config = crate::config::pimdir::PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        };
        (dir, PimdirPimBackend::new(config).unwrap())
    }

    /// A collection's own `mail.message.add` row wins over its source's:
    /// an add elsewhere is refused naming the mailbox, drafts take it.
    #[test]
    fn an_add_where_the_source_adds_nothing_is_refused_up_front() {
        let (_dir, mut client) = drafts_only_store();

        let err = client
            .add_message("msgraph/Archive", &[], DRAFT.to_vec())
            .unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::Unsupported),
            "{err:#}"
        );
        let message = format!("{err:#}");
        assert!(message.contains("msgraph/Archive"), "{message}");
        assert!(message.contains("Drafts only"), "{message}");
        let pending = client.store.pending_actions("msgraph/Archive").unwrap();
        assert!(pending.is_empty());
        let body = client.blobs.path(&client.blobs.hash(DRAFT)).unwrap();
        assert!(!body.exists(), "a refused add left its body behind");

        let staged = client
            .add_message("msgraph/Drafts", &[], DRAFT.to_vec())
            .unwrap();
        let pending = client.store.pending_actions("msgraph/Drafts").unwrap();
        assert_eq!(pending[0].id, staged.queue_id.id);
    }

    #[test]
    fn the_annex_b_names_are_pimdirs() {
        assert_eq!(
            annex_b_name(PimCapability::MailboxCreate),
            Some(capability::COLLECTION_CREATE)
        );
        assert_eq!(
            annex_b_name(PimCapability::MessageTrash),
            Some(capability::MAIL_MESSAGE_MOVE)
        );
        assert_eq!(
            annex_b_name(PimCapability::FlagsJunk),
            Some(capability::MAIL_FLAGS_JUNK)
        );
        assert_eq!(
            annex_b_name(PimCapability::SubmitCopy),
            Some(capability::MAIL_SUBMIT_COPY)
        );
    }

    #[test]
    fn a_mailbox_renaming_is_one_intent_on_the_mailbox() {
        let (dir, mut client) = sent_store();
        declare(dir.path(), &[capability::COLLECTION_RENAME]);

        let renamed = client.rename_mailbox("imap/Sent", "Envoyés").unwrap();

        assert_eq!(renamed.source, "imap");
        let (id, kind, payload) = intent(&client);
        assert_eq!(id, renamed.queue_id.id);
        assert_eq!(kind, "collection-rename");
        assert_eq!(
            payload,
            json!({ "v": 1, "source": "imap", "name": "Envoyés" })
        );
    }

    #[test]
    fn a_mailbox_deletion_is_one_intent_on_the_mailbox() {
        let (dir, mut client) = sent_store();
        declare(dir.path(), &[capability::COLLECTION_DELETE]);

        let deleted = client.delete_mailbox("imap/Sent").unwrap();

        assert_eq!(deleted.source, "imap");
        let (id, kind, payload) = intent(&client);
        assert_eq!(id, deleted.queue_id.id);
        assert_eq!(kind, "collection-delete");
        assert_eq!(payload, json!({ "v": 1, "source": "imap" }));
    }

    /// Once the server renamed the mailbox, the receipt follows the
    /// collection to its new id (pimdir STORAGE Annex B.2).
    #[test]
    fn a_performed_renaming_reads_applied_under_the_new_id() {
        let (dir, mut client) = sent_store();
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
        let (dir, mut client) = sent_store();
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

    #[test]
    fn a_mailbox_renaming_or_deletion_no_source_performs_stages_nothing() {
        let (dir, mut client) = sent_store();

        assert!(client.rename_mailbox("imap/Sent", "Envoyés").is_err());
        assert!(client.delete_mailbox("imap/Sent").is_err());

        declare(dir.path(), &[capability::COLLECTION_CREATE]);
        assert!(client.rename_mailbox("imap/Sent", "Envoyés").is_err());
        assert!(client.delete_mailbox("imap/Sent").is_err());

        declare(dir.path(), &[capability::COLLECTION_RENAME]);
        assert!(client.rename_mailbox("imap/Sent", "").is_err());
        assert!(client.rename_mailbox("imap/Sent", "a\tb").is_err());
        assert!(client.rename_mailbox("imap/Nowhere", "Envoyés").is_err());
        assert!(client.delete_mailbox("imap/Nowhere").is_err());
        assert!(
            client
                .store
                .pending_actions("imap/Sent")
                .unwrap()
                .is_empty()
        );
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

    /// A store holding `imap/INBOX` (300 mails) and `imap/Archive` (20), and
    /// the client reading it.
    fn seeded_store() -> (tempfile::TempDir, PimdirPimBackend) {
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path(), "imap/INBOX", &mails("in", 300));
        seed(dir.path(), "imap/Archive", &mails("ar", 20));
        let client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();
        (dir, client)
    }

    const QUERIES: &[&str] = &[
        "",
        "is:read",
        "not is:read",
        "not tag:\\Seen",
        "is:flagged",
        "not is:flagged",
        "date:2026-05-13..",
        "date:2026-05-13",
        "not date:2026-05-13..",
        "date:2026-05-12.. not date:2026-05-14..",
        "date:2026-05-13 not is:read",
        "not is:read date:2026-05-15..",
        "date:2026-05-10 date:2026-05-11",
        "date:2026-05-31..",
        "date:1999-01-02..",
        "not date:1999-01-02..",
        "not date:2026-05-13",
        "not (date:2026-05-13.. is:read)",
        "from:user1",
        "from:SECOND",
        "from:alice not is:read",
        "subject:release",
        "subject:MÃTÃO",
        "to:team",
        "body:hello",
        "from:user1 or is:read",
        " sort:newest-first",
        " sort:oldest-first",
        " sort:sender",
        "date:2026-05-13 sort:oldest-first",
        "not is:read sort:title",
        "date:2026-05-13.. sort:newest-first",
    ];

    const PAGES: &[(Option<u32>, Option<u32>)] = &[
        (None, None),
        (Some(1), None),
        (Some(1), Some(10)),
        (Some(2), Some(10)),
        (Some(3), Some(7)),
        (Some(3), Some(100)),
        (Some(1), Some(300)),
        (Some(1), Some(1)),
        (None, Some(64)),
        (Some(2), Some(65)),
        (Some(5), Some(60)),
        (Some(50), Some(10)),
        (Some(1), Some(0)),
        (Some(1), Some(1000)),
        (Some(u32::MAX), Some(u32::MAX)),
    ];

    /// Every page of every query the paged reads answer as the whole-mailbox
    /// read did, byte for byte, through the pushed-down path.
    fn assert_paged_reads_agree(client: &mut PimdirPimBackend, mailbox: &str) {
        for (page, size) in PAGES {
            let scanned: Vec<Envelope> = client
                .scan_items(mailbox)
                .unwrap()
                .iter()
                .map(envelope_from_item)
                .collect();
            let (listed, _) = client
                .list_envelopes_counted(mailbox, *page, *size, false)
                .unwrap();
            assert_eq!(
                listed.more,
                page_follows(scanned.len() as u64, *page, *size),
                "list page {page:?} size {size:?}",
            );
            assert_eq!(
                serde_json::to_string(&listed.envelopes).unwrap(),
                serde_json::to_string(&paginate(scanned, *page, *size)).unwrap(),
                "list page {page:?} size {size:?}",
            );

            for query in QUERIES {
                let parsed = (!query.is_empty()).then(|| search_query(query));
                let filter = parsed.as_ref().and_then(|q| q.filter.as_ref());
                let sort = parsed.as_ref().and_then(|q| q.sort.as_ref());
                let scanned = client
                    .search_scanned(mailbox, parsed.as_ref(), sort, *page, *size)
                    .unwrap();
                let pushed = client
                    .search_pushed(mailbox, parsed.as_ref(), filter, sort, *page, *size)
                    .unwrap()
                    .expect("the seeded rows are filed under their dates");
                let searched = client
                    .search_envelopes(mailbox, parsed.as_ref(), *page, *size, false)
                    .unwrap();
                assert_eq!(
                    (pushed.1, searched.1),
                    (scanned.1, scanned.1),
                    "search `{query}` page {page:?} size {size:?}",
                );
                assert_eq!(
                    ids(&pushed.0),
                    ids(&scanned.0),
                    "search `{query}` page {page:?} size {size:?}",
                );
                assert_eq!(ids(&searched.0), ids(&scanned.0));
            }
        }
    }

    #[test]
    fn paged_reads_agree_with_the_whole_mailbox_read() {
        let (_dir, mut client) = seeded_store();
        assert!(client.store.overlay_quiet("imap/INBOX").unwrap());
        assert_paged_reads_agree(&mut client, "imap/INBOX");

        let unread = search_query("not is:read");
        let (hits, _) = client
            .search_envelopes("imap/INBOX", Some(&unread), None, None, false)
            .unwrap();
        assert!(hits.len() > 50 && hits.len() < 250, "{}", hits.len());
        let undated = client
            .list_envelopes("imap/INBOX", None, None, false)
            .unwrap()
            .into_iter()
            .filter(|envelope| envelope.date.is_none())
            .count();
        assert!(undated > 10, "{undated}");
    }

    #[test]
    fn paged_reads_agree_with_the_whole_mailbox_read_over_a_busy_queue() {
        let (_dir, mut client) = seeded_store();
        let inbox: Vec<String> = client
            .list_envelopes("imap/INBOX", None, None, false)
            .unwrap()
            .into_iter()
            .map(|envelope| envelope.id)
            .collect();
        let archive: Vec<String> = client
            .list_envelopes("imap/Archive", None, None, false)
            .unwrap()
            .into_iter()
            .map(|envelope| envelope.id)
            .collect();
        let ids = |ids: &[String], step: usize, skip: usize| -> Vec<String> {
            ids.iter().skip(skip).step_by(step).cloned().collect()
        };
        fn refs(ids: &[String]) -> Vec<&str> {
            ids.iter().map(String::as_str).collect()
        }

        let synced = |client: &PimdirPimBackend, ids: Vec<String>| -> Vec<String> {
            ids.into_iter()
                .filter(|id| client.read_flags("imap/INBOX", id).unwrap().is_some())
                .collect()
        };

        let seen = [Flag::from_iana(IanaFlag::Seen)];
        let read = synced(&client, ids(&inbox, 4, 1));
        client
            .store_flags("imap/INBOX", &refs(&read), &seen, FlagOp::Add)
            .unwrap();
        let unread = synced(&client, ids(&inbox, 6, 0));
        client
            .store_flags("imap/INBOX", &refs(&unread), &seen, FlagOp::Remove)
            .unwrap();
        let gone = ids(&inbox, 10, 3);
        client.delete_messages("imap/INBOX", &refs(&gone)).unwrap();
        let moved = ids(&inbox, 15, 2);
        client
            .move_messages("imap/INBOX", "imap/Archive", &refs(&moved))
            .unwrap();
        let arrived = ids(&archive, 2, 0);
        client
            .move_messages("imap/Archive", "imap/INBOX", &refs(&arrived))
            .unwrap();
        client.add_message("imap/INBOX", &[], RAW.to_vec()).unwrap();

        assert!(!client.store.overlay_quiet("imap/INBOX").unwrap());
        assert!(!client.store.overlay_quiet("imap/Archive").unwrap());
        assert_paged_reads_agree(&mut client, "imap/INBOX");
        assert_paged_reads_agree(&mut client, "imap/Archive");
    }

    #[test]
    fn a_queue_touching_another_mailbox_leaves_one_quiet() {
        let (dir, mut client) = seeded_store();
        seed(dir.path(), "imap/Work", &mails("wo", 5));
        let id = client
            .list_envelopes("imap/Archive", None, None, false)
            .unwrap()
            .into_iter()
            .map(|envelope| envelope.id)
            .find(|id| client.read_flags("imap/Archive", id).unwrap().is_some())
            .unwrap();
        client
            .store_flags(
                "imap/Archive",
                &[id.as_str()],
                &[Flag::from_raw("act")],
                FlagOp::Add,
            )
            .unwrap();
        client.add_message("imap/INBOX", &[], RAW.to_vec()).unwrap();
        assert!(client.store.overlay_quiet("imap/INBOX").unwrap());
        assert!(!client.store.overlay_quiet("imap/Archive").unwrap());

        client
            .copy_messages("imap/Archive", "imap/Work", &[id.as_str()])
            .unwrap();
        assert!(!client.store.overlay_quiet("imap/Work").unwrap());
        assert!(client.store.overlay_quiet("imap/INBOX").unwrap());
    }

    /// The counts of a store spelling `\Seen` one way only, the store's
    /// unread count reading that spelling alone.
    #[test]
    fn mailbox_counts_read_the_queue_as_the_listing_does() {
        let dir = tempfile::tempdir().unwrap();
        let canonical = |prefix: &str, n: usize| -> Vec<Seeded> {
            mails(prefix, n)
                .into_iter()
                .filter(|mail| !mail.flags.contains("\\seen"))
                .collect()
        };
        seed(dir.path(), "imap/INBOX", &canonical("in", 60));
        seed(dir.path(), "imap/Archive", &canonical("ar", 20));
        seed(dir.path(), "imap/Work", &canonical("wo", 5));
        let mut client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();

        let unread: Vec<String> = client
            .list_envelopes("imap/INBOX", None, None, false)
            .unwrap()
            .into_iter()
            .filter(|envelope| envelope.flags.is_empty())
            .map(|envelope| envelope.id)
            .filter(|id| client.read_flags("imap/INBOX", id).unwrap().is_some())
            .take(4)
            .collect();
        let unread: Vec<&str> = unread.iter().map(String::as_str).collect();
        let seen = [Flag::from_iana(IanaFlag::Seen)];
        client
            .store_flags("imap/INBOX", &unread[..2], &seen, FlagOp::Add)
            .unwrap();
        client
            .move_messages("imap/INBOX", "imap/Archive", &unread[2..])
            .unwrap();

        let listed = |client: &mut PimdirPimBackend, mailbox: &str| {
            let envelopes = client.list_envelopes(mailbox, None, None, false).unwrap();
            let unread = envelopes
                .iter()
                .filter(|envelope| {
                    !envelope
                        .flags
                        .iter()
                        .any(|f| f.iana() == Some(IanaFlag::Seen))
                })
                .count() as u64;
            (Some(envelopes.len() as u64), Some(unread))
        };
        let expected: Vec<_> = ["imap/Archive", "imap/INBOX", "imap/Work"]
            .into_iter()
            .map(|mailbox| (mailbox.to_owned(), listed(&mut client, mailbox)))
            .collect();

        let counted: Vec<_> = client
            .list_mailboxes(true)
            .unwrap()
            .into_iter()
            .map(|mailbox| (mailbox.id, (mailbox.total, mailbox.unread)))
            .collect();
        assert_eq!(counted, expected);

        let covered: Vec<_> = client
            .list_covered_mailboxes()
            .unwrap()
            .into_iter()
            .map(|covered| covered.mailbox)
            .map(|mailbox| (mailbox.id, (mailbox.total, mailbox.unread)))
            .collect();
        assert_eq!(covered, expected);
    }

    /// A row filed under another key than its date, as a foreign writer
    /// could, sends the search back to the whole-mailbox read.
    #[test]
    fn a_row_out_of_date_order_searches_the_whole_mailbox() {
        let dir = tempfile::tempdir().unwrap();
        let seeded = mails("in", 40);
        seed(dir.path(), "imap/INBOX", &seeded);
        let db = rusqlite::Connection::open(dir.path().join("pimdir.db")).unwrap();
        let moved = db
            .execute(
                "UPDATE items SET sort_key = '2026-05-12T10:00:00+02:00' WHERE link_id = 'in1@x.test'",
                [],
            )
            .unwrap();
        assert_eq!(moved, 1);
        drop(db);
        let mut client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();

        for query in ["", "date:2026-05-12..", "not is:read sort:sender"] {
            let parsed = (!query.is_empty()).then(|| search_query(query));
            let filter = parsed.as_ref().and_then(|q| q.filter.as_ref());
            let sort = parsed.as_ref().and_then(|q| q.sort.as_ref());
            assert!(
                client
                    .search_pushed("imap/INBOX", parsed.as_ref(), filter, sort, None, None)
                    .unwrap()
                    .is_none(),
                "`{query}`",
            );
            let scanned = client
                .search_scanned("imap/INBOX", parsed.as_ref(), sort, Some(1), Some(10))
                .unwrap();
            let searched = client
                .search_envelopes("imap/INBOX", parsed.as_ref(), Some(1), Some(10), false)
                .unwrap();
            assert_eq!(searched.1, scanned.1);
            assert_eq!(ids(&searched.0), ids(&scanned.0));
        }
    }

    #[test]
    fn date_clauses_bound_the_walk_on_the_sort_key() {
        let pushdown = |query: &str| {
            let query = search_query(query);
            PimdirPushdown::of(query.filter.as_ref().unwrap())
        };
        let day = |day: &str| Some(day.to_string());

        assert_eq!(
            pushdown("date:2026-05-13 not is:read"),
            PimdirPushdown {
                from: day("2026-05-13"),
                before: day("2026-05-14"),
                unread: true,
            }
        );
        assert_eq!(
            pushdown("date:2026-05-12.. not date:2026-05-14.. date:2026-05-11.."),
            PimdirPushdown {
                from: day("2026-05-12"),
                before: day("2026-05-14"),
                unread: false,
            }
        );
        assert_eq!(pushdown("date:2027-01-01..").from, day("2027-01-01"));
        assert_eq!(
            pushdown("date:2026-05-12.. or is:read"),
            PimdirPushdown::default()
        );
        assert_eq!(
            pushdown("not (date:2026-05-12.. not is:read)"),
            PimdirPushdown::default()
        );
        assert_eq!(pushdown("is:read from:x"), PimdirPushdown::default());
        assert_eq!(pushdown("date:9999-12-31..").from, day("9999-12-31"));
    }

    /// A body clause matches against the local body, on both search paths;
    /// a message whose body is not local matches none.
    #[test]
    fn a_body_clause_reads_the_local_body() {
        let (dir, mut client) = sent_store();
        for (id, text) in [("a", "See attached."), ("b", "Nothing here.")] {
            let raw = format!(
                "Message-ID: <{id}@x.org>\r\nFrom: a@x.org\r\nDate: Thu, 14 May 2026 \
                 10:00:00 +0000\r\nSubject: {id}\r\n\r\n{text}\r\n"
            );
            client
                .add_message("imap/Sent", &[], raw.into_bytes())
                .unwrap();
        }
        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 2);
        drop(owner);
        seed(
            dir.path(),
            "imap/Sent",
            &[Seeded {
                handle: "c".into(),
                flags: known(&[]),
                summary: Some(PimdirMailSummary {
                    message_id: Some("c@x.org".into()),
                    subject: "attached".into(),
                    date: Some("2026-05-14T10:00:00Z".into()),
                    ..Default::default()
                }),
            }],
        );

        let subjects = |client: &mut PimdirPimBackend, query: &str| {
            let query = search_query(query);
            let scanned = client
                .search_scanned("imap/Sent", Some(&query), None, None, None)
                .unwrap();
            let mut subjects: Vec<String> = client
                .search_envelopes("imap/Sent", Some(&query), None, None, false)
                .unwrap()
                .0
                .into_iter()
                .map(|envelope| envelope.subject.unwrap_or_default())
                .collect();
            let mut other: Vec<String> = scanned
                .0
                .into_iter()
                .map(|e| e.subject.unwrap_or_default())
                .collect();
            subjects.sort();
            other.sort();
            assert_eq!(subjects, other, "the two search paths disagree");
            subjects
        };

        assert_eq!(subjects(&mut client, "body:attached"), ["a"]);
        assert_eq!(
            subjects(&mut client, "not body:attached"),
            ["attached", "b"]
        );
        assert_eq!(subjects(&mut client, "subject:attached"), ["attached"]);
    }

    #[test]
    fn a_page_ends_where_its_last_row_sits() {
        assert_eq!(page_end(None, None), None);
        assert_eq!(page_end(Some(3), None), None);
        assert_eq!(page_end(None, Some(50)), Some(50));
        assert_eq!(page_end(Some(0), Some(50)), Some(50));
        assert_eq!(page_end(Some(3), Some(50)), Some(150));
        assert_eq!(
            page_end(Some(u32::MAX), Some(u32::MAX)),
            Some((u32::MAX as usize).saturating_mul(u32::MAX as usize))
        );
    }

    /// `envelope list -s 50` and a few searches on a mailbox of 50,000
    /// mails, read whole then paged; prints the timings.
    ///
    /// `cargo test --release --no-default-features --features pimdir,rustls-ring
    /// -- --ignored --nocapture fifty_thousand`
    #[test]
    #[ignore = "seeds 50,000 mails"]
    fn fifty_thousand_mails_list_one_page() {
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        let seeded = Instant::now();
        let mut many = mails("in", 50_000);
        for (i, mail) in many.iter_mut().enumerate() {
            if let Some(summary) = mail.summary.as_mut()
                && summary.date.is_some()
            {
                let at = 1_767_225_600 + (i as i64) * 600;
                let at = DateTime::from_timestamp(at, 0).unwrap();
                summary.date = Some(at.format(KEY_FORMAT).to_string());
            }
        }
        seed(dir.path(), "imap/INBOX", &many);
        eprintln!("seeded 50,000 mails in {:?}", seeded.elapsed());
        let mut client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();

        fn median(mut run: impl FnMut() -> usize) -> Duration {
            let mut times: Vec<Duration> = (0..5)
                .map(|_| {
                    let at = Instant::now();
                    std::hint::black_box(run());
                    at.elapsed()
                })
                .collect();
            times.sort();
            times[2]
        }

        let whole = median(|| {
            let all: Vec<Envelope> = client
                .scan_items("imap/INBOX")
                .unwrap()
                .iter()
                .map(envelope_from_item)
                .collect();
            paginate(all, Some(1), Some(50)).len()
        });
        eprintln!("envelope list -s 50, whole mailbox read: {whole:?}");
        for page in [1, 10, 100] {
            let paged = median(|| {
                client
                    .list_envelopes("imap/INBOX", Some(page), Some(50), false)
                    .unwrap()
                    .len()
            });
            eprintln!("envelope list -s 50 -p {page}, paged read: {paged:?}");
        }
        for query in [
            "not is:read",
            "date:2026-08-02..",
            "from:user1",
            "subject:release sort:sender",
        ] {
            let parsed = search_query(query);
            let sort = parsed.sort.as_ref();
            let scanned = median(|| {
                client
                    .search_scanned("imap/INBOX", Some(&parsed), sort, Some(1), Some(50))
                    .unwrap()
                    .0
                    .len()
            });
            let pushed = median(|| {
                client
                    .search_envelopes("imap/INBOX", Some(&parsed), Some(1), Some(50), false)
                    .unwrap()
                    .0
                    .len()
            });
            eprintln!("envelope search -s 50 `{query}`: whole {scanned:?}, paged {pushed:?}");
        }

        let indexed = Instant::now();
        io_pimdir::client::search::PimdirIndex::open(dir.path())
            .unwrap()
            .refresh(&Default::default())
            .unwrap();
        eprintln!("indexed 50,000 mails in {:?}", indexed.elapsed());
        let options = io_pimdir::client::search::PimdirSearchOptions::default();
        for query in [
            "is:unread",
            "date:2026-08-01..",
            "from:user1",
            "subject:release",
        ] {
            let parsed = crate::pimdir::index::parse_query(&[query.to_string()], true).unwrap();
            let searched = median(|| {
                client
                    .search_mail(parsed.clone(), &options)
                    .unwrap()
                    .hits
                    .len()
            });
            let counted =
                median(|| client.count_mail(parsed.clone(), &options.clock).unwrap().0 as usize);
            eprintln!("pimdir search `{query}`: page {searched:?}, count {counted:?}");
        }
    }

    /// `imap/INBOX` with `k0` unflagged, `k1` `act`, `k2` `\Seen`, `k3`
    /// flags unknown, `k4` `\seen` and `Junk`; `declared` the source's gate.
    fn flag_store(
        declared: Option<&[(&str, io_pimdir::capability::PimdirSupport)]>,
    ) -> (tempfile::TempDir, PimdirPimBackend) {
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

        let client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();
        (dir, client)
    }

    /// The public id of the mail `k<n>` in `imap/INBOX`.
    fn id_of(client: &mut PimdirPimBackend, n: usize) -> String {
        let message_id = format!("k{n}@x.test");
        client
            .list_envelopes("imap/INBOX", None, None, false)
            .unwrap()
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
        let staged = client
            .stage_flags(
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

    #[test]
    fn a_keyword_is_staged_and_read_back() {
        use io_pimdir::capability::{MAIL_FLAGS_KEYWORDS, PimdirSupport};

        let (_dir, mut client) = flag_store(Some(&[(MAIL_FLAGS_KEYWORDS, PimdirSupport::Full)]));
        let id = id_of(&mut client, 0);

        let staged = client
            .stage_flags(
                "imap/INBOX",
                &[id.as_str()],
                &[keyword("todo")],
                FlagOp::Add,
            )
            .unwrap();

        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].id, id);
        let pending = client.store.pending_actions("imap/INBOX").unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(
            Some(pending[0].id),
            staged[0].queue_id.as_ref().map(|row| row.id)
        );
        assert_eq!(
            client.read_flags("imap/INBOX", &id).unwrap(),
            Some(vec!["todo".to_string()])
        );
    }

    /// A flag the store cannot hold, past the commands' check, is refused
    /// by the enqueue as `flag-invalid`, nothing queued.
    #[test]
    fn a_flag_the_store_cannot_hold_is_refused_and_stages_nothing() {
        let (_dir, mut client) = flag_store(None);
        let id = id_of(&mut client, 0);

        for raw in ["to do", "été"] {
            let err = client
                .stage_flags("imap/INBOX", &[id.as_str()], &[keyword(raw)], FlagOp::Add)
                .unwrap_err();

            assert_eq!(
                pimalaya_cli::error::code_of::<ErrorCode>(&err),
                Some(ErrorCode::FlagInvalid),
                "{err:#}"
            );
        }
        assert!(
            client
                .store
                .pending_actions("imap/INBOX")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_keyword_is_removed_alone_and_dropped_by_a_set() {
        let (_dir, mut client) = flag_store(None);
        let act = id_of(&mut client, 1);

        client
            .stage_flags(
                "imap/INBOX",
                &[act.as_str()],
                &[keyword("todo")],
                FlagOp::Add,
            )
            .unwrap();
        client
            .stage_flags(
                "imap/INBOX",
                &[act.as_str()],
                &[keyword("act")],
                FlagOp::Remove,
            )
            .unwrap();
        assert_eq!(
            client.read_flags("imap/INBOX", &act).unwrap(),
            Some(vec!["todo".to_string()])
        );

        client
            .stage_flags(
                "imap/INBOX",
                &[act.as_str()],
                &[Flag::from_iana(IanaFlag::Seen)],
                FlagOp::Set,
            )
            .unwrap();
        assert_eq!(
            client.read_flags("imap/INBOX", &act).unwrap(),
            Some(vec!["\\Seen".to_string()])
        );
    }

    /// A keyword a source keeps only in part is queued, and the receipt
    /// says so with the source's own words rather than the log alone.
    #[test]
    fn a_keyword_kept_in_part_is_queued_with_its_warning() {
        use io_pimdir::capability::{MAIL_FLAGS_KEYWORDS, PimdirSupport};

        use crate::pimdir::flag::PimdirFlagStageOutput;

        let (_dir, mut client) = flag_store(Some(&[(MAIL_FLAGS_KEYWORDS, PimdirSupport::Partial)]));
        let ids = [id_of(&mut client, 0), id_of(&mut client, 1)];
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();

        let staged = client
            .stage_flags("imap/INBOX", &ids, &[keyword("todo")], FlagOp::Add)
            .unwrap();

        let warning = "Source imap supports mail.flags.keywords in part: \
                       mail.flags.keywords as declared";
        assert_eq!(staged[0].partial, [warning]);
        let output = PimdirFlagStageOutput::from(staged);
        let json = serde_json::to_value(&output).unwrap();
        assert_eq!(json["warnings"], json!([warning]));
        let text = output.to_string();
        assert!(text.contains(&format!("\nWarning: {warning}\n")), "{text}");
    }

    /// A read marking the message seen fails, as on Maildir and mbox, when
    /// the flag cannot stage, rather than exit 0 unseen.
    #[test]
    fn a_read_whose_seen_flag_is_refused_fails() {
        use io_pimdir::capability::{MAIL_FLAGS_SEEN, PimdirSupport};

        let (dir, mut client) = sent_store();
        client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 1);
        let seen = io_pimdir::capability::PimdirCapability {
            collection: None,
            name: MAIL_FLAGS_SEEN.to_string(),
            support: PimdirSupport::None,
            detail: None,
        };
        owner.declare("imap", &[seen]).unwrap();
        drop(owner);
        syncs(dir.path());
        let envelopes = client.list_envelopes("imap/Sent", None, None, false);
        let id = envelopes.unwrap()[0].id.clone();

        let err = client.get_message("imap/Sent", &id, true).unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::Unsupported),
            "{err:#}"
        );
        assert!(client.get_message("imap/Sent", &id, false).is_ok());
    }

    #[test]
    fn a_source_without_keywords_refuses_one_and_stages_nothing() {
        use io_pimdir::capability::{MAIL_FLAGS_KEYWORDS, MAIL_FLAGS_SEEN, PimdirSupport};

        let (_dir, mut client) = flag_store(Some(&[
            (MAIL_FLAGS_SEEN, PimdirSupport::Full),
            (MAIL_FLAGS_KEYWORDS, PimdirSupport::None),
        ]));
        let id = id_of(&mut client, 0);

        let err = client
            .stage_flags(
                "imap/INBOX",
                &[id.as_str()],
                &[keyword("todo")],
                FlagOp::Add,
            )
            .unwrap_err();
        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::Unsupported),
            "{err:#}"
        );
        let err = format!("{err:#}");

        assert!(
            err.contains(
                "Source imap does not support mail.flags.keywords: mail.flags.keywords as declared"
            ),
            "{err}"
        );
        assert!(
            client
                .store
                .pending_actions("imap/INBOX")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_flag_held_in_another_spelling_is_matched_as_that_flag() {
        let (_dir, mut client) = flag_store(None);
        let id = id_of(&mut client, 4);

        client
            .stage_flags(
                "imap/INBOX",
                &[id.as_str()],
                &[Flag::from_iana(IanaFlag::Seen)],
                FlagOp::Add,
            )
            .unwrap();
        assert_eq!(
            client.read_flags("imap/INBOX", &id).unwrap(),
            Some(vec!["Junk".to_string(), "\\seen".to_string()])
        );

        client
            .stage_flags(
                "imap/INBOX",
                &[id.as_str()],
                &[
                    Flag::from_iana(IanaFlag::Seen),
                    Flag::from_iana(IanaFlag::Junk),
                ],
                FlagOp::Remove,
            )
            .unwrap();
        assert_eq!(client.read_flags("imap/INBOX", &id).unwrap(), Some(vec![]));
    }

    #[test]
    fn an_add_or_remove_on_flags_never_synced_is_refused_and_a_set_staged() {
        let (_dir, mut client) = flag_store(None);
        let unread = id_of(&mut client, 3);
        let other = id_of(&mut client, 0);

        for op in [FlagOp::Add, FlagOp::Remove] {
            let err = client
                .store_flags(
                    "imap/INBOX",
                    &[other.as_str(), unread.as_str()],
                    &[Flag::from_iana(IanaFlag::Flagged)],
                    op,
                )
                .unwrap_err();
            let err = format!("{err:#}");
            assert!(err.contains("never synced"), "{err}");
            assert!(err.contains(&format!("`{unread}`")), "{err}");
        }
        assert!(
            client
                .store
                .pending_actions("imap/INBOX")
                .unwrap()
                .is_empty()
        );

        client
            .stage_flags(
                "imap/INBOX",
                &[unread.as_str()],
                &[Flag::from_iana(IanaFlag::Flagged)],
                FlagOp::Set,
            )
            .unwrap();
        assert_eq!(
            client.read_flags("imap/INBOX", &unread).unwrap(),
            Some(vec!["\\Flagged".to_string()])
        );
    }

    #[test]
    fn flags_never_read_list_as_none() {
        let (_dir, mut client) = flag_store(None);
        let id = id_of(&mut client, 3);

        assert_eq!(client.read_flags("imap/INBOX", &id).unwrap(), None);
    }

    #[test]
    fn a_source_with_keywords_in_part_stages_one() {
        use io_pimdir::capability::{MAIL_FLAGS_KEYWORDS, PimdirSupport};

        let (_dir, mut client) = flag_store(Some(&[(MAIL_FLAGS_KEYWORDS, PimdirSupport::Partial)]));
        let id = id_of(&mut client, 0);

        let staged = client
            .stage_flags(
                "imap/INBOX",
                &[id.as_str()],
                &[keyword("todo")],
                FlagOp::Add,
            )
            .unwrap();

        assert_eq!(staged.len(), 1);
        assert_eq!(client.store.pending_actions("imap/INBOX").unwrap().len(), 1);
    }

    /// A source stating `mail.flags.junk` gates `$Junk` by that row, not by
    /// `mail.flags.keywords` (pimdir STORAGE Annex B.1).
    #[test]
    fn a_junk_mark_is_gated_by_its_own_row() {
        use io_pimdir::capability::{MAIL_FLAGS_JUNK, MAIL_FLAGS_KEYWORDS, PimdirSupport};

        let (_dir, mut client) = flag_store(Some(&[
            (MAIL_FLAGS_KEYWORDS, PimdirSupport::None),
            (MAIL_FLAGS_JUNK, PimdirSupport::Full),
        ]));
        let id = id_of(&mut client, 0);
        let junk = Flag::from_iana(IanaFlag::Junk);

        let staged = client
            .stage_flags("imap/INBOX", &[id.as_str()], &[junk], FlagOp::Add)
            .unwrap();
        assert_eq!(staged.len(), 1);

        let (_dir, mut client) = flag_store(Some(&[
            (MAIL_FLAGS_KEYWORDS, PimdirSupport::Full),
            (MAIL_FLAGS_JUNK, PimdirSupport::None),
        ]));
        let id = id_of(&mut client, 0);
        let junk = Flag::from_iana(IanaFlag::Junk);

        let err = client
            .stage_flags("imap/INBOX", &[id.as_str()], &[junk], FlagOp::Add)
            .unwrap_err();
        assert!(format!("{err:#}").contains(MAIL_FLAGS_JUNK), "{err:#}");
        assert!(
            client
                .store
                .pending_actions("imap/INBOX")
                .unwrap()
                .is_empty()
        );
    }

    /// The unified `flag set -f seen` on three mails, which drops `act` from
    /// `k1` only: the one refusal stages nothing for the other two either.
    #[test]
    fn a_refusal_part_way_stages_nothing() {
        use io_pimdir::capability::{MAIL_FLAGS_KEYWORDS, MAIL_FLAGS_SEEN, PimdirSupport};

        let (_dir, mut client) = flag_store(Some(&[
            (MAIL_FLAGS_SEEN, PimdirSupport::Full),
            (MAIL_FLAGS_KEYWORDS, PimdirSupport::None),
        ]));
        let ids: Vec<String> = (0..3).map(|n| id_of(&mut client, n)).collect();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();

        let err = client
            .store_flags(
                "imap/INBOX",
                &ids,
                &[Flag::from_iana(IanaFlag::Seen)],
                FlagOp::Set,
            )
            .unwrap_err();
        let err = format!("{err:#}");

        assert!(err.contains(MAIL_FLAGS_KEYWORDS), "{err}");
        assert!(err.contains(&format!("`{}`", ids[1])), "{err}");
        assert!(
            client
                .store
                .pending_actions("imap/INBOX")
                .unwrap()
                .is_empty()
        );
    }

    /// A flag a sync lands while an add or remove waits survives the drain
    /// (pimdir STORAGE §15.3); a set replaces whatever the message holds.
    #[test]
    fn a_flag_synced_while_a_change_waits_survives_all_but_a_set() {
        let cases = [
            (
                0,
                FlagOp::Add,
                "act",
                &["\\Seen"][..],
                &["\\Seen", "act"][..],
            ),
            (2, FlagOp::Remove, "\\Seen", &["\\Seen", "act"], &["act"]),
            (0, FlagOp::Set, "act", &["\\Seen"], &["act"]),
        ];

        for (n, op, flag, synced, expected) in cases {
            let (dir, mut client) = flag_store(None);
            let id = id_of(&mut client, n);
            client
                .store_flags("imap/INBOX", &[id.as_str()], &[keyword(flag)], op)
                .unwrap();

            let landed = Seeded {
                handle: format!("k{n}"),
                flags: known(synced),
                summary: Some(PimdirMailSummary {
                    message_id: Some(format!("k{n}@x.test")),
                    subject: format!("keyword {n}"),
                    date: Some(format!("2026-05-1{n}T10:00:00Z")),
                    ..Default::default()
                }),
            };
            seed(dir.path(), "imap/INBOX", &[landed]);

            let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
                .unwrap()
                .for_source("imap")
                .unwrap();
            let report = owner.drain().unwrap();
            assert_eq!((report.applied, report.parked), (1, 0), "{op:?}");
            drop(owner);

            let mut held = client.read_flags("imap/INBOX", &id).unwrap().unwrap();
            held.sort();
            assert_eq!(held, expected, "{op:?}");
        }
    }

    /// An id the mailbox does not hold is an item error and counted out, as
    /// the unified commands report how many of the given ids they found.
    #[test]
    fn an_unknown_id_is_an_item_error_and_counted_out() {
        let (_dir, mut client) = flag_store(None);
        let id = id_of(&mut client, 0);
        let seen = [Flag::from_iana(IanaFlag::Seen)];

        let stored = client
            .store_flags("imap/INBOX", &[id.as_str(), "999"], &seen, FlagOp::Add)
            .unwrap();
        assert_eq!(stored.value, 1);
        assert_eq!(stored.errors[0].id.as_deref(), Some("999"));
        assert_eq!(stored.errors[0].code, Some(ErrorCode::MessageNotFound));
        assert_eq!(client.store.pending_actions("imap/INBOX").unwrap().len(), 1);

        let staged = client
            .stage_flags("imap/INBOX", &["998", "999"], &seen, FlagOp::Add)
            .unwrap();
        assert!(staged.is_empty());
        assert_eq!(client.store.pending_actions("imap/INBOX").unwrap().len(), 1);
    }

    /// A refile or delete stages and counts the known ids, an unknown one
    /// an item error; a move onto its own mailbox stages nothing.
    #[test]
    fn a_refile_or_delete_stages_the_ids_it_found() {
        let (dir, mut client) = flag_store(None);
        seed(dir.path(), "imap/Archive", &[]);
        let ids: Vec<String> = (0..3).map(|n| id_of(&mut client, n)).collect();
        let queued = |client: &PimdirPimBackend| client.store.list_pending_actions().unwrap().len();

        let copied = client.copy_messages("imap/INBOX", "imap/Archive", &[&ids[0], "999"]);
        let copied = copied.unwrap();
        assert_eq!(copied.value, 1);
        assert_eq!(copied.errors[0].id.as_deref(), Some("999"));
        assert_eq!(queued(&client), 1);
        let moved = client.move_messages("imap/INBOX", "imap/Archive", &[&ids[1], "999"]);
        assert_eq!(moved.unwrap().value, 1);
        assert_eq!(queued(&client), 2);
        let stayed = client.move_messages("imap/INBOX", "imap/INBOX", &[&ids[2], "999"]);
        let stayed = stayed.unwrap();
        assert_eq!(stayed.value, 1);
        assert_eq!(stayed.errors[0].id.as_deref(), Some("999"));
        assert_eq!(queued(&client), 2);
        let deleted = client.delete_messages("imap/INBOX", &[&ids[2], "999"]);
        assert_eq!(deleted.unwrap().value, 1);
        assert_eq!(queued(&client), 3);

        let none = client.copy_messages("imap/INBOX", "imap/Archive", &["998", "999"]);
        let none = none.unwrap();
        assert_eq!(none.value, 0);
        assert_eq!(none.errors.len(), 2);
        assert!(
            client
                .delete_messages("imap/INBOX", &[&ids[0], "x"])
                .is_err()
        );
        assert_eq!(queued(&client), 3);
    }

    /// A copy of several ids is one transaction: a refused second id leaves
    /// the first unstaged too, so a rerun stages it once.
    #[test]
    fn a_refile_refused_on_one_id_stages_none() {
        use io_pimdir::capability::{
            MAIL_FLAGS_KEYWORDS, MAIL_FLAGS_SEEN, MAIL_MESSAGE_COPY, PimdirSupport,
        };

        let (dir, mut client) = flag_store(Some(&[
            (MAIL_FLAGS_SEEN, PimdirSupport::Full),
            (MAIL_MESSAGE_COPY, PimdirSupport::Full),
            (MAIL_FLAGS_KEYWORDS, PimdirSupport::None),
        ]));
        seed(dir.path(), "imap/Archive", &[]);
        let ids: Vec<String> = (0..3).map(|n| id_of(&mut client, n)).collect();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let queued = |client: &PimdirPimBackend| client.store.list_pending_actions().unwrap().len();

        let copied = client.copy_messages("imap/INBOX", "imap/Archive", &ids);
        let err = format!("{:#}", copied.unwrap_err());
        assert!(err.contains(&format!("`{}`", ids[1])), "{err}");
        assert_eq!(queued(&client), 0);

        let copied = client.copy_messages("imap/INBOX", "imap/Archive", &[ids[0], ids[2]]);
        assert_eq!(copied.unwrap().value, 2);
        assert_eq!(queued(&client), 2);
    }

    /// A held item whose blob file is gone reads as not local yet, the
    /// cue to sync, and not as a loss (pimdir GUIDE §14).
    #[test]
    fn a_body_gone_from_the_blob_tree_reads_as_pending() {
        let (dir, mut client) = sent_store();
        client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 1);
        drop(owner);
        let id = client
            .list_envelopes("imap/Sent", None, None, false)
            .unwrap()[0]
            .id
            .clone();
        let item = client.get("imap/Sent", &id).unwrap().unwrap();
        std::fs::remove_file(client.blobs.path(item.object.as_ref().unwrap()).unwrap()).unwrap();

        let err = client.get_message("imap/Sent", &id, false).unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::BodyPending),
            "{err}"
        );
    }

    /// A read of an id the mailbox does not hold is `message-not-found`.
    #[test]
    fn a_read_of_an_unknown_id_is_not_found() {
        let (_dir, mut client) = sent_store();

        let err = client.get_message("imap/Sent", "999", false).unwrap_err();

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::MessageNotFound),
            "{err}"
        );
    }

    /// A flag change leaving a message as it shows stages nothing for it,
    /// and still counts it found.
    #[test]
    fn a_flag_change_the_message_shows_already_stages_nothing() {
        let (_dir, mut client) = flag_store(None);
        let seen = [Flag::from_iana(IanaFlag::Seen)];
        let ids = [id_of(&mut client, 2), id_of(&mut client, 4)];
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();

        let count = client
            .store_flags("imap/INBOX", &ids, &seen, FlagOp::Add)
            .unwrap();

        assert_eq!(count.value, 2);
        assert!(
            client
                .store
                .pending_actions("imap/INBOX")
                .unwrap()
                .is_empty()
        );
    }

    /// A row the owner parked shows in the mailbox it was queued in, with
    /// why, and is cancelled as a pending one is.
    #[test]
    fn a_parked_row_is_listed_and_cancelled() {
        let (dir, mut client) = sent_store();
        let twin = client
            .add_message("imap/Sent", &[], DRAFT.to_vec())
            .unwrap();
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
    fn conflicted_store() -> (tempfile::TempDir, PimdirPimBackend, PimdirHash) {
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

        let config = crate::config::pimdir::PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        };
        (dir, PimdirPimBackend::new(config).unwrap(), theirs)
    }

    /// A move on a conflicted message is parked (pimdir SYNC §7, STORAGE
    /// §15.3): it stays listed where it was, its row parked naming the body.
    #[test]
    fn a_move_over_a_conflicted_message_stays_listed_and_parks() {
        use crate::pimdir::queue::show::{PimdirQueueShowOutput, PimdirQueueState};

        let (dir, mut client, theirs) = conflicted_store();
        let listed = |client: &mut PimdirPimBackend, mailbox: &str| -> Vec<String> {
            client
                .list_envelopes(mailbox, None, None, false)
                .unwrap()
                .into_iter()
                .map(|envelope| envelope.id)
                .collect()
        };
        let drafts = listed(&mut client, "imap/Drafts");
        assert_eq!(drafts.len(), 1);

        let moved = client
            .move_messages("imap/Drafts", "imap/Trash", &[drafts[0].as_str()])
            .unwrap();
        assert_eq!(moved.value, 1, "the move is queued");
        let row = client.store.pending_actions("imap/Drafts").unwrap()[0].id;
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
        let mut client = PimdirPimBackend::new(PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        })
        .unwrap();
        client
            .add_message("imap/INBOX", &[], DRAFT.to_vec())
            .unwrap();
        let mut owner = io_pimdir::client::PimdirStore::open(dir.path())
            .unwrap()
            .for_source("imap")
            .unwrap();
        assert_eq!(owner.drain().unwrap().applied, 1);
        drop(owner);

        let counts = |client: &PimdirPimBackend| {
            let status = client.status().unwrap();
            let inbox = status.mailboxes.iter().find(|m| m.id == "imap/INBOX");
            let inbox = inbox.unwrap();
            (inbox.hydrated, inbox.total)
        };
        let walked = |client: &PimdirPimBackend| {
            let items = client.scan_items("imap/INBOX").unwrap();
            let hydrated = items.iter().filter(|item| item.object.is_some()).count();
            (hydrated as u64, items.len() as u64)
        };

        assert!(client.store.overlay_quiet("imap/INBOX").unwrap());
        assert_eq!(counts(&client), (1, 4));
        assert_eq!(counts(&client), walked(&client));

        let bodiless = client
            .scan_items("imap/INBOX")
            .unwrap()
            .into_iter()
            .find(|item| item.object.is_none())
            .unwrap()
            .seq
            .to_string();
        client
            .move_messages("imap/INBOX", "imap/Archive", &[bodiless.as_str()])
            .unwrap();

        assert!(!client.store.overlay_quiet("imap/INBOX").unwrap());
        assert_eq!(counts(&client), (1, 3));
        assert_eq!(counts(&client), walked(&client));
    }
}
