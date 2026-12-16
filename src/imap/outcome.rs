//! # IMAP outcome
//!
//! What an `imap` command prints: the tagged completion of its exchange,
//! `status: "OK"` beside the data, or `"NO"`/`"BAD"` with the server's text
//! and exit 3, the server having answered. No completion at all (network,
//! TLS, unparsable stream) fails with the failure object.
//!
//! A refusal naming its reason (RFC 5530) gives that failure its code.

use std::fmt;

use anyhow::{Error, Result};
use io_imap::{
    client::error::ImapClientError,
    rfc3501::fetch::ImapMessageFetchError,
    rfc5256::{sort::ImapMessageSortError, thread::ImapMessageThreadError},
    send::ImapCommandFailure,
    types::response::Code,
};
use pimalaya_cli::{error::PartialOutcome, printer::Printer};
use schemars::JsonSchema;
use serde::Serialize;

use crate::error::ErrorCode;

/// The status of a tagged completion, in its protocol spelling.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum ImapStatus {
    /// The command completed.
    Ok,
    /// The server refused the command.
    No,
    /// The server rejected the command as malformed or out of place.
    Bad,
}

/// The completion an `imap` command prints.
///
/// The two alternatives are told apart by `text`, which only a refusal
/// carries.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ImapOutcome<T> {
    /// The server accepted the command.
    Done {
        /// Always `OK`.
        status: ImapStatus,
        /// What the command understood of the server's answer.
        #[serde(flatten)]
        data: T,
    },
    /// The server refused the command.
    Refused {
        /// `NO` or `BAD`.
        status: ImapStatus,
        /// The text of the completion.
        text: String,
    },
}

impl<T: fmt::Display> fmt::Display for ImapOutcome<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Done { data, .. } => data.fmt(f),
            Self::Refused { status, text } => {
                let status = match status {
                    ImapStatus::Bad => "BAD",
                    _ => "NO",
                };
                writeln!(f, "IMAP server answered {status}: {text}")
            }
        }
    }
}

/// Prints the data the server accepted, or its refusal with the
/// partial-outcome status; any other error is returned as is.
pub fn print<T>(printer: &mut impl Printer, result: Result<T>) -> Result<()>
where
    T: fmt::Display + Serialize,
{
    let err = match result {
        Ok(data) => {
            return printer.out(ImapOutcome::Done {
                status: ImapStatus::Ok,
                data,
            });
        }
        Err(err) => err,
    };

    let Some((status, text)) = refusal_of(&err) else {
        return Err(err);
    };

    printer.out(ImapOutcome::<T>::Refused { status, text })?;
    Err(PartialOutcome::default().into())
}

/// The status and text of the tagged `NO` or `BAD` an IMAP call failed
/// on, if that is how it failed.
///
/// Any command with no failure of its own counts: the `imap` subcommands
/// run none whose refusal is not their result. The SEARCH and the FETCH
/// of a sort done on the client are steps of it, and stay failures.
fn refusal_of(err: &Error) -> Option<(ImapStatus, String)> {
    let err = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<ImapClientError>())?;

    let command = match err {
        ImapClientError::Command(err) => err,
        ImapClientError::MessageSort(ImapMessageSortError::Command(err)) => err,
        ImapClientError::MessageThread(ImapMessageThreadError::Command(err)) => err,
        ImapClientError::MessageFetch(ImapMessageFetchError::Command(err)) => err,
        _ => return None,
    };

    match &command.failure {
        ImapCommandFailure::No(status) => Some((ImapStatus::No, status.text.clone())),
        ImapCommandFailure::Bad(status) => Some((ImapStatus::Bad, status.text.clone())),
        ImapCommandFailure::Bye(_)
        | ImapCommandFailure::MissingTagged
        | ImapCommandFailure::Send(_) => None,
    }
}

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

/// What an `imap` command acting on one mailbox understood: the mailbox.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ImapMailboxOutput {
    /// The mailbox acted on, as it is after the command.
    pub mailbox: String,
    /// What the text form says was done, as in `Mailbox created`.
    #[serde(skip)]
    pub done: &'static str,
}

impl fmt::Display for ImapMailboxOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}: {}", self.done, self.mailbox)
    }
}

/// What an `imap` command acting on the selected mailbox understood:
/// nothing beyond the completion.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ImapDoneOutput {
    /// What the text form says was done, as in `Mailbox closed`.
    #[serde(skip)]
    pub done: &'static str,
}

impl fmt::Display for ImapDoneOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", self.done)
    }
}

#[cfg(test)]
mod tests {
    use anyhow::{Error, anyhow};
    use io_imap::{
        client::error::ImapClientError,
        rfc5256::sort::ImapMessageSortError,
        send::{ImapCommandError, ImapCommandFailure, ImapStatusError},
        types::response::{Code, CodeOther, StatusKind},
    };
    use pimalaya_cli::{error::partial_outcome_of, printer::CapturePrinter};
    use serde_json::json;

    use crate::{
        error::{self, ErrorCode},
        imap::outcome::{ImapDoneOutput, ImapOutcome, ImapStatus, print, refusal_of},
    };

    fn status(kind: StatusKind, text: &str) -> ImapStatusError {
        ImapStatusError {
            kind,
            code: None,
            text: text.into(),
        }
    }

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
        assert_eq!(error::code(&err), Some(ErrorCode::PermissionDenied));

        let err = Error::from(refused("COPY", Code::OverQuota));
        assert_eq!(error::code(&err), Some(ErrorCode::QuotaExceeded));

        let err = Error::from(refused("COPY", Code::TryCreate));
        assert_eq!(error::code(&err), None);
    }

    #[test]
    fn a_tagged_no_reads_as_a_refusal() {
        let status = status(StatusKind::No, "Mailbox does not exist");
        let err = Error::from(ImapClientError::Command(ImapCommandError {
            command: "SELECT",
            failure: ImapCommandFailure::No(Box::new(status)),
        }))
        .context("Select mailbox");

        assert_eq!(
            refusal_of(&err),
            Some((ImapStatus::No, "Mailbox does not exist".into()))
        );
        assert_eq!(refusal_of(&anyhow!("boom")), None);
    }

    #[test]
    fn a_refused_lsub_reads_as_a_refusal() {
        let status = status(StatusKind::Bad, "Parse Error");
        let err = Error::from(ImapClientError::Command(ImapCommandError {
            command: "LSUB",
            failure: ImapCommandFailure::Bad(Box::new(status)),
        }));

        assert_eq!(
            refusal_of(&err),
            Some((ImapStatus::Bad, "Parse Error".into()))
        );
    }

    /// A `BAD` is a refusal as a `NO` is: printed under its own status,
    /// the command ending on the partial outcome (exit 3).
    #[test]
    fn an_imap_command_answered_bad_prints_its_completion() {
        let status = status(StatusKind::Bad, "Parse Error");
        let err = Error::from(ImapClientError::Command(ImapCommandError {
            command: "LSUB",
            failure: ImapCommandFailure::Bad(Box::new(status)),
        }));
        let mut printer = CapturePrinter::default();

        let result = print::<ImapDoneOutput>(&mut printer, Err(err));
        let err = result.unwrap_err();

        assert!(partial_outcome_of(&err).is_some(), "{err:#}");
        assert_eq!(
            printer.into_single().unwrap(),
            json!({ "status": "BAD", "text": "Parse Error" })
        );
    }

    /// A failure that is no refusal of the command stays the failure, printing
    /// nothing: a `BYE`, and the `SEARCH` a client-side sort runs.
    #[test]
    fn an_imap_failure_that_is_no_refusal_stays_the_failure() {
        let bye = ImapClientError::Command(ImapCommandError {
            command: "SELECT",
            failure: ImapCommandFailure::Bye(String::from("closing")),
        });
        let status = status(StatusKind::No, "SEARCH refused");
        let search = ImapClientError::MessageSort(ImapMessageSortError::Search(ImapCommandError {
            command: "SEARCH",
            failure: ImapCommandFailure::No(Box::new(status)),
        }));

        for err in [bye, search] {
            let shown = err.to_string();
            let mut printer = CapturePrinter::default();

            let result = print::<ImapDoneOutput>(&mut printer, Err(Error::from(err)));
            let err = result.unwrap_err();

            assert!(partial_outcome_of(&err).is_none(), "{err:#}");
            assert_eq!(err.to_string(), shown);
            assert!(printer.into_single().is_err());
        }
    }

    #[test]
    fn a_completion_prints_its_status_beside_its_data() {
        let done = ImapOutcome::Done {
            status: ImapStatus::Ok,
            data: ImapDoneOutput {
                done: "Mailbox closed",
            },
        };
        let refused = ImapOutcome::<ImapDoneOutput>::Refused {
            status: ImapStatus::Bad,
            text: "Unknown command".into(),
        };

        assert_eq!(
            serde_json::to_value(done).unwrap(),
            json!({ "status": "OK" })
        );
        assert_eq!(
            serde_json::to_value(refused).unwrap(),
            json!({ "status": "BAD", "text": "Unknown command" })
        );
    }
}
