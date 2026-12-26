//! # Microsoft Graph error
//!
//! Codes what Graph refused, and reads a refusal into the result an
//! `msgraph` command prints.

use io_msgraph::v1::send::MsgraphSendError;

use crate::error::{code::ErrorCode, refusal::Refusal};

/// The code of a Graph refusal in an error chain, as [`refusal_of`] reads
/// it.
pub(crate) fn refusal_code(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorCode> {
    let err = cause.downcast_ref::<MsgraphSendError>()?;
    let err = err.api()?;

    refusal_of(err.status, &err.code)
}

/// The code of what Graph refused, by status and `error.code`, a quota
/// code winning over the status.
pub(crate) fn refusal_of(status: u16, code: &str) -> Option<ErrorCode> {
    match (status, code) {
        (_, "ErrorQuotaExceeded") | (507, _) => Some(ErrorCode::QuotaExceeded),
        (429, _) => Some(ErrorCode::RateLimited),
        (403, _) => Some(ErrorCode::PermissionDenied),
        _ => None,
    }
}

/// The refusal of a Graph error in a chain, for the `msgraph` commands:
/// the status, `error.code` and `error.message` of what Graph answered.
pub(crate) fn refusal(cause: &(dyn std::error::Error + 'static)) -> Option<Refusal> {
    let err = cause.downcast_ref::<MsgraphSendError>()?;
    let err = err.api()?;

    Some(Refusal {
        status: Some(err.status),
        reason: Some(err.code.clone()).filter(|code| !code.is_empty()),
        message: err.message.clone(),
        code: None,
        retry_after: err.retry_after.map(|delay| delay.as_secs()),
    })
}

#[cfg(test)]
mod tests {
    use anyhow::Error;
    use io_msgraph::v1::send::{MsgraphApiError, MsgraphSendError};

    use crate::{
        error::{code::ErrorCode, report},
        msgraph::error::{refusal, refusal_code},
    };

    fn refused(status: u16, code: &str) -> MsgraphSendError {
        MsgraphApiError {
            status,
            code: code.into(),
            ..Default::default()
        }
        .into()
    }

    /// A whole refusal is coded through the context a command adds, a
    /// throttling 429 being `rate-limited`.
    #[test]
    fn a_whole_refusal_is_coded() {
        let code = |status, code| {
            let err = refused(status, code);
            report::code(&Error::from(err).context("Cannot list Graph messages"))
        };

        assert_eq!(
            code(429, "MailboxConcurrency"),
            Some(ErrorCode::RateLimited)
        );
        assert_eq!(
            code(403, "ErrorAccessDenied"),
            Some(ErrorCode::PermissionDenied)
        );
        assert_eq!(
            code(403, "ErrorQuotaExceeded"),
            Some(ErrorCode::QuotaExceeded)
        );
        assert_eq!(
            code(507, "ErrorInternalServerError"),
            Some(ErrorCode::QuotaExceeded)
        );
        assert_eq!(code(500, "ErrorInternalServerError"), None);
    }

    /// A request Graph refuses reads as its refusal, status, `error.code`
    /// and `error.message`, coded as a failure would be.
    #[test]
    fn a_refused_request_reads_as_its_refusal() {
        let err = MsgraphSendError::from(MsgraphApiError {
            status: 403,
            code: "ErrorAccessDenied".into(),
            message: "Access is denied.".into(),
            ..Default::default()
        });

        let read = refusal(&err).expect("refusal read");
        assert_eq!(read.status, Some(403));
        assert_eq!(read.reason.as_deref(), Some("ErrorAccessDenied"));
        assert_eq!(read.message, "Access is denied.");
        assert_eq!(refusal_code(&err), Some(ErrorCode::PermissionDenied));
    }
}
