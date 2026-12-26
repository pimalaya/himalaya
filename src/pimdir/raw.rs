//! # pimdir raw
//!
//! What only the raw `pimdir` commands do with the binding's store:
//! cancelling a queued row, naming a handle under the store's identity,
//! recording the performer of a capability, and the refusals of a row.

use anyhow::{Context, Result, anyhow};
use io_pim::capability::PimDomain;
use io_pimdir::{
    client::{PimdirError, PimdirStore, pim::PimdirPimSession, producer::PimdirActionStatus},
    codec::{PimdirAction, PimdirActionHandle},
};
use pimalaya_cli::error::CodedError;

use crate::{
    error::{
        code::ErrorCode,
        pimdir::{pimdir_error, pimdir_failure},
    },
    pimdir::store::queue_row,
};

/// The handle `given` names: as given when it names a store, else the bare
/// id under the store's identity, as `pimdir queue list` prints.
pub(crate) fn named(
    pim: &PimdirPimSession,
    given: &PimdirActionHandle,
) -> Result<PimdirActionHandle> {
    if given.store.is_some() {
        return Ok(given.clone());
    }

    Ok(PimdirActionHandle {
        id: given.id,
        store: Some(pim.store_identity().map_err(pimdir_failure)?),
    })
}

/// Cancels one pending or parked row of the account's queue, returning
/// its action kind.
///
/// The owner role is held inside this call alone. Another account's row,
/// another version's or a damaged store and a sync in flight are refused
/// at once; an unconfirmed row (§15.2) may have taken effect.
pub fn cancel_queued(pim: &PimdirPimSession, handle: &PimdirActionHandle) -> Result<String> {
    let kind = match queue_row(pim, handle)? {
        PimdirActionStatus::Pending { kind, .. }
        | PimdirActionStatus::Parked { kind, .. }
        | PimdirActionStatus::Unconfirmed { kind, .. } => kind,
        status => return Err(uncancellable(handle, &status)),
    };

    let mut owner = PimdirStore::open_current(&pim.root).map_err(|err| match err {
        PimdirError::Owned(_) => CodedError::new(
            ErrorCode::StoreOwned,
            format!(
                "A sync is running on `{}`, so the queue cannot be edited; \
                 the action may have been applied already",
                pim.root.display(),
            ),
        )
        .into(),
        err => pimdir_error(err).context(format!("Cancel queued action {handle}")),
    })?;

    if !owner
        .drop_action(handle)
        .map_err(pimdir_error)
        .with_context(|| format!("Cancel queued action {handle}"))?
    {
        return Err(row_not_found(handle));
    }
    Ok(kind)
}

/// Records `source` as the performer of `capability` for the account, or
/// withdraws the choice when `None`, applied on the owner's next run.
///
/// A source not performing `capability` is refused `no-performer`. The row
/// anchors on the account's first mailbox, so `pimdir queue` reads it.
pub fn set_performer(pim: &PimdirPimSession, capability: &str, source: Option<&str>) -> Result<()> {
    if let Some(source) = source {
        let (candidates, _) = pim
            .performers(PimDomain::Mail, capability)
            .map_err(pimdir_failure)?;
        if !candidates.iter().any(|candidate| candidate == source) {
            let message = match candidates.is_empty() {
                true => format!("No source of this account performs {capability}"),
                false => format!(
                    "{source} does not perform {capability} for this account: \
                     choose among {}",
                    candidates.join(", ")
                ),
            };
            return Err(CodedError::new(ErrorCode::NoPerformer, message).into());
        }
    }

    let anchor = pim
        .mail_collection_ids()
        .map_err(pimdir_failure)?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("The account holds no mailbox yet: run a sync first"))?;
    let action = PimdirAction::SetPerformer {
        capability: capability.to_owned(),
        source: source.map(String::from),
    };

    pim.producer(PimDomain::Mail)
        .map_err(pimdir_failure)?
        .enqueue(&anchor, &action, None)
        .map_err(pimdir_error)
        .context("Queue the choice of performer")?;
    Ok(())
}

/// Why the row `handle` names, at `status`, cannot be cancelled: applied,
/// of another store (`store-reset`), or not queued (`row-not-found`).
pub fn uncancellable(handle: &PimdirActionHandle, status: &PimdirActionStatus) -> anyhow::Error {
    match status {
        PimdirActionStatus::Applied { .. } => anyhow!("Row {handle} was applied already"),
        PimdirActionStatus::Reset => store_reset(handle),
        _ => row_not_found(handle),
    }
}

/// The refusal of a handle another store answered, a copy restored since,
/// whose row id may name another row of this one.
pub(crate) fn store_reset(handle: &PimdirActionHandle) -> anyhow::Error {
    let message = format!(
        "Row {handle} was queued in another pimdir store than this one, a copy \
         restored since: nothing was done with the row"
    );
    CodedError::new(ErrorCode::StoreReset, message).into()
}

/// The refusal of a queue row the account's queue does not hold.
pub(crate) fn row_not_found(handle: &PimdirActionHandle) -> anyhow::Error {
    let message = format!(
        "No queued action with row {handle} in this account's queue; it may have been synced already"
    );
    CodedError::new(ErrorCode::RowNotFound, message).into()
}
