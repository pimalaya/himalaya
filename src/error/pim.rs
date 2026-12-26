//! # PIM errors
//!
//! The failures of io-pim's capabilities as Himalaya reports them: an
//! error under Himalaya's code ([`report`]), and the item errors of a
//! command acting on several messages.

use std::iter;

use anyhow::anyhow;
use io_pim::error::{PimError, PimErrorCode};
use pimalaya_cli::error::with_code;

use crate::error::code::ErrorCode;
#[cfg(unified)]
use crate::{error::item::ItemError, unified::email::outcome::Outcome};

/// Himalaya's item errors of the contract's, under its codes.
#[cfg(unified)]
pub fn item_errors(errors: Vec<(Option<String>, PimError)>) -> Vec<ItemError> {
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
#[cfg(unified)]
pub fn sorted_errors(errors: Vec<(Option<String>, PimError)>, ids: &[&str]) -> Vec<ItemError> {
    let errors = item_errors(errors);
    Outcome { value: (), errors }.sorted_by(ids).errors
}

/// Himalaya's code of a contract code, `None` for those it prints as
/// `null`.
///
/// The codes of contacts and calendars are among these, unnamed: no mail
/// capability fails with one.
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
        PimErrorCode::ItemDuplicate => Some(ErrorCode::ItemDuplicate),
        PimErrorCode::BodyPending => Some(ErrorCode::BodyPending),
        PimErrorCode::Secret
        | PimErrorCode::Session
        | PimErrorCode::Disconnected
        | PimErrorCode::Backend
        | PimErrorCode::MessageInvalid => None,
        _ => None,
    }
}

/// A failure as Himalaya reports it: the text, then each source, under
/// its code; a failure of Himalaya's own pimdir store given back whole.
pub fn report(err: PimError) -> anyhow::Error {
    #[cfg(feature = "pimdir")]
    let mut err = err;
    #[cfg(feature = "pimdir")]
    if let Some(origin) = err.origin.take() {
        use io_pimdir::client::pim::PimdirPimError;

        if let Ok(failure) = origin.downcast::<PimdirPimError>() {
            return crate::error::pimdir::pimdir_failure(*failure);
        }
    }

    let code = code(err.code);
    let mut chain = iter::once(err.text).chain(err.sources).rev();
    let innermost = anyhow!(chain.next().unwrap_or_default());
    let err = chain.fold(innermost, |err, text| err.context(text));
    with_code(err, move |_| code)
}

#[cfg(test)]
mod tests {
    use io_pim::error::{PimError, PimErrorCode};
    use pimalaya_cli::error::code_of;

    use crate::error::{code::ErrorCode, pim::report};

    /// A contract failure reads as its text over its sources, under
    /// Himalaya's code of the contract's.
    #[test]
    fn a_failure_reads_as_its_text_then_its_sources() {
        let mut err = PimError::new(PimErrorCode::MessageNotFound, "Cannot read message 4");
        err.sources = vec![String::from("gone"), String::from("expunged")];

        let err = report(err);
        let chain = Vec::from_iter(err.chain().map(ToString::to_string));
        assert_eq!(chain, ["Cannot read message 4", "gone", "expunged"]);
        assert_eq!(code_of::<ErrorCode>(&err), Some(ErrorCode::MessageNotFound));
    }

    /// A failure of the pimdir store crosses the contract whole: its code
    /// and its chain come back as Himalaya raised them.
    #[cfg(feature = "pimdir")]
    #[test]
    fn a_pimdir_failure_comes_back_whole() {
        use io_pimdir::client::pim::PimdirPimError;

        let raised = PimdirPimError::PerformerMissing {
            collection: String::from("INBOX"),
            capability: String::from("mail.submit"),
        };
        let err = PimError::from(raised.context("Queue the send"));

        let err = report(err);
        let chain = Vec::from_iter(err.chain().map(ToString::to_string));
        let missing = "No source syncs `INBOX` yet, so none performs mail.submit there: run a \
                       sync first";
        assert_eq!(chain, ["Queue the send", missing]);
        assert_eq!(code_of::<ErrorCode>(&err), Some(ErrorCode::NoPerformer));
    }
}
