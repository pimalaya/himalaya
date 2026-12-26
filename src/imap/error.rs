//! # IMAP error
//!
//! Codes what an IMAP server refused, when it names its reason (RFC 5530).

use io_imap::{client::error::ImapClientError, types::response::Code};

use crate::error::code::ErrorCode;

/// The code of an IMAP refusal in an error chain: `NOPERM` is
/// `permission-denied`, `OVERQUOTA` is `quota-exceeded` (RFC 5530 §3).
pub(crate) fn refusal_code(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorCode> {
    let status = cause.downcast_ref::<ImapClientError>()?.status()?;

    match status.code.as_ref()? {
        Code::OverQuota => Some(ErrorCode::QuotaExceeded),
        Code::Other(code) if code.inner().eq_ignore_ascii_case(b"NOPERM") => {
            Some(ErrorCode::PermissionDenied)
        }
        Code::Other(code) if code.inner().eq_ignore_ascii_case(b"OVERQUOTA") => {
            Some(ErrorCode::QuotaExceeded)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Error;
    use io_imap::{
        client::error::ImapClientError,
        send::{ImapCommandError, ImapCommandFailure, ImapStatusError},
        types::response::{Code, CodeOther, StatusKind},
    };

    use crate::error::{code::ErrorCode, report};

    /// The NO `command` was refused with, under `code`.
    fn refused(command: &'static str, code: Code<'static>) -> ImapClientError {
        let status = ImapStatusError {
            kind: StatusKind::No,
            code: Some(code),
            text: String::from("refused"),
        };

        ImapClientError::Command(ImapCommandError {
            command,
            failure: ImapCommandFailure::No(Box::new(status)),
        })
    }

    /// A `NOPERM` or `OVERQUOTA` refusal codes the whole command through
    /// its context; any other stays uncoded.
    #[test]
    fn a_refusal_naming_its_reason_is_coded() {
        let noperm = Code::Other(CodeOther::unvalidated(b"NOPERM".as_slice()));
        let err = Error::from(refused("CREATE", noperm)).context("Create IMAP mailbox `X`");
        assert_eq!(report::code(&err), Some(ErrorCode::PermissionDenied));

        let err = Error::from(refused("COPY", Code::OverQuota));
        assert_eq!(report::code(&err), Some(ErrorCode::QuotaExceeded));

        let err = Error::from(refused("COPY", Code::TryCreate));
        assert_eq!(report::code(&err), None);
    }
}
