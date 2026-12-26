//! # Pimdir errors
//!
//! A pimdir store failure takes the code io-pimdir gives it
//! (`PimdirError::code`), spelled the same, so a caller reading every
//! pimdir app reads one vocabulary.

use anyhow::Error;
use io_pimdir::{
    client::{PimdirError, pim::PimdirPimError},
    version::PimdirFormatRefusal,
};
use pimalaya_cli::error::CodedError;

use crate::error::code::{ErrorCode, mailbox_not_found, message_not_found};

/// The pimdir codes Himalaya relays, by io-pimdir's spelling, which
/// serialises each.
const PIMDIR_CODES: &[(&str, ErrorCode)] = &[
    ("store-version", ErrorCode::StoreVersion),
    ("store-uncreated", ErrorCode::StoreUncreated),
    ("store-foreign", ErrorCode::StoreForeign),
    ("store-corrupt", ErrorCode::StoreCorrupt),
    ("store-not-current", ErrorCode::StoreNotCurrent),
    ("store-hash-algo", ErrorCode::StoreHashAlgo),
    ("sync-version", ErrorCode::SyncVersion),
    ("store-busy", ErrorCode::StoreBusy),
    ("store-owned", ErrorCode::StoreOwned),
    ("store-staging", ErrorCode::StoreStaging),
    ("store-in-flight", ErrorCode::StoreInFlight),
    ("store-exposed", ErrorCode::StoreExposed),
    ("store-reset", ErrorCode::StoreReset),
    ("source-empty", ErrorCode::SourceEmpty),
    ("lock-replaced", ErrorCode::LockReplaced),
    ("item-duplicate", ErrorCode::ItemDuplicate),
    ("flag-invalid", ErrorCode::FlagInvalid),
    ("action-malformed", ErrorCode::ActionMalformed),
    ("conflict-unread", ErrorCode::ConflictUnread),
    ("unsupported", ErrorCode::Unsupported),
    ("no-performer", ErrorCode::NoPerformer),
    ("ambiguous-performer", ErrorCode::AmbiguousPerformer),
    ("index-missing", ErrorCode::IndexMissing),
    ("index-outdated", ErrorCode::IndexOutdated),
    ("index-version", ErrorCode::IndexVersion),
    ("index-zone-unknown", ErrorCode::IndexZoneUnknown),
    ("index-fts5-missing", ErrorCode::IndexFts5Missing),
    ("query-refused", ErrorCode::QueryRefused),
    ("query-unanswerable", ErrorCode::QueryUnanswerable),
    ("tag-refused", ErrorCode::TagRefused),
];

impl ErrorCode {
    /// The code of a pimdir failure, `None` for one the caller cannot act
    /// on (an SQL, I/O or JSON failure).
    pub fn of_pimdir(err: &PimdirError) -> Option<Self> {
        let code = err.code();
        PIMDIR_CODES
            .iter()
            .find(|(pimdir, _)| *pimdir == code)
            .map(|(_, ours)| *ours)
    }
}

/// A pimdir failure as an error carrying its code, when it has one.
///
/// The message stays io-pimdir's, the caller adding its own context. A
/// store of another format version is refused in the wording every
/// pimdir program shows, [`PimdirFormatRefusal`], naming himalaya.
pub fn pimdir_error(err: PimdirError) -> anyhow::Error {
    let message = match &err {
        PimdirError::Version { found } => PimdirFormatRefusal {
            found: found.as_deref(),
            own: io_pimdir::sql::FORMAT_VERSION,
            program: "himalaya",
        }
        .to_string(),
        err => err.to_string(),
    };

    match ErrorCode::of_pimdir(&err) {
        Some(code) => CodedError::new(code, message).into(),
        None => err.into(),
    }
}

/// A failure of the pimdir backend as Himalaya reports it.
///
/// A store failure is worded by [`pimdir_error`], what names Himalaya's
/// configuration or commands here, each step kept as a context. One of
/// contacts or calendars, met by no mail operation, stays io-pimdir's.
pub fn pimdir_failure(err: PimdirPimError) -> anyhow::Error {
    let coded =
        |code, err: &PimdirPimError| -> Error { CodedError::new(code, err.to_string()).into() };

    match err {
        PimdirPimError::Context { text, cause } => pimdir_failure(*cause).context(text),
        PimdirPimError::Store(err) => pimdir_error(err),
        PimdirPimError::Blob(err) => err.into(),
        PimdirPimError::Uncreated(root) => {
            let message = format!(
                "No pimdir store at `{}`; check `pimdir.root`, and run a sync to create one",
                root.display(),
            );
            CodedError::new(ErrorCode::StoreUncreated, message).into()
        }
        PimdirPimError::AccountUnknown { account, .. } => {
            let message = format!(
                "The pimdir store holds no account `{account}`; check `pimdir.account`, \
                 or run a sync of that account"
            );
            CodedError::new(ErrorCode::StoreAccountUnknown, message).into()
        }
        PimdirPimError::AccountAmbiguous { accounts, .. } => {
            let names: Vec<&str> = accounts
                .iter()
                .map(|account| account.as_deref().unwrap_or("<ungrouped>"))
                .collect();
            let message = format!(
                "The pimdir store holds several accounts of mail ({}); name one with \
                 `pimdir.account`",
                names.join(", "),
            );
            CodedError::new(ErrorCode::StoreAccountAmbiguous, message).into()
        }
        PimdirPimError::RoleAmbiguous { role, ids } => {
            let (first, others) = ids.split_first().map_or(("", &[][..]), |(f, o)| (f, o));
            anyhow::anyhow!(
                "Several mailboxes carry the `{role}` role ({first}, {}): pass the mailbox id, or set `mailbox.alias.{role}` in your configuration",
                others.join(", ")
            )
        }
        PimdirPimError::FlagsUnsynced => anyhow::anyhow!(
            "its flags were never synced: sync first, or replace them with `flag set`"
        ),
        PimdirPimError::OutboxMissing => anyhow::anyhow!(
            "A pimdir account queues a sent message under a mailbox: set `mailbox.alias.sent`, \
             or pass one with `--save`"
        ),
        PimdirPimError::PerformerAmbiguous {
            capability,
            candidates,
        } => {
            let message = format!(
                "Several sources can perform {capability} for this account ({}): choose one \
                 with `himalaya pimdir performer {capability} <SOURCE>`",
                candidates.join(", "),
            );
            CodedError::new(ErrorCode::AmbiguousPerformer, message).into()
        }
        err @ PimdirPimError::PerformerMissing { .. } => coded(ErrorCode::NoPerformer, &err),
        err @ PimdirPimError::PerformerUndeclared { .. } => {
            coded(ErrorCode::AmbiguousPerformer, &err)
        }
        err @ PimdirPimError::MailboxNotFound { .. } => mailbox_not_found(err.to_string()),
        PimdirPimError::MessageNotFound(message) => message_not_found(message),
        err @ PimdirPimError::BodyPending { .. } => coded(ErrorCode::BodyPending, &err),
        err @ PimdirPimError::MailboxDuplicate(_) => coded(ErrorCode::MailboxDuplicate, &err),
        err @ PimdirPimError::Unserved(_) => coded(ErrorCode::CapabilityMissing, &err),
        PimdirPimError::Refused(message) => anyhow::anyhow!(message),
        err => err.into(),
    }
}

#[cfg(test)]
mod tests {
    use io_pimdir::client::PimdirError;

    use crate::error::{code::ErrorCode, pimdir::*};

    #[test]
    fn a_relayed_pimdir_code_keeps_io_pimdirs_spelling() {
        for (pimdir, ours) in PIMDIR_CODES {
            assert_eq!(serde_json::to_value(ours).unwrap(), *pimdir);
        }
    }

    #[test]
    fn an_empty_source_is_coded_source_empty() {
        assert_eq!(
            ErrorCode::of_pimdir(&PimdirError::SourceEmpty),
            Some(ErrorCode::SourceEmpty)
        );
    }

    #[test]
    fn a_pimdir_failure_carries_its_code_under_context() {
        let err = pimdir_error(PimdirError::Busy).context("Stage add in `INBOX`");

        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::StoreBusy)
        );
        assert!(format!("{err:#}").contains("write lock"), "{err:#}");
    }
}
