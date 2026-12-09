//! # IMAP outcome
//!
//! What an `imap` command prints: the tagged completion of its exchange,
//! `status: "OK"` beside the data, or `"NO"`/`"BAD"` with the server's text
//! and exit 3, the server having answered. No completion at all (network,
//! TLS, unparsable stream) fails with the failure object.

use std::fmt;

use anyhow::{Error, Result};
use io_imap::{
    client::error::ImapClientError,
    rfc3501::fetch::ImapMessageFetchError,
    rfc5256::{sort::ImapMessageSortError, thread::ImapMessageThreadError},
    send::ImapCommandFailure,
};
use pimalaya_cli::{error::PartialOutcome, printer::Printer};
use schemars::JsonSchema;
use serde::Serialize;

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
    use anyhow::Error;
    use io_imap::{
        client::error::ImapClientError,
        send::{ImapCommandError, ImapCommandFailure, ImapStatusError},
        types::response::StatusKind,
    };
    use serde_json::json;

    use crate::imap::outcome::{ImapDoneOutput, ImapOutcome, ImapStatus, refusal_of};

    fn status(kind: StatusKind, text: &str) -> ImapStatusError {
        ImapStatusError {
            kind,
            code: None,
            text: text.into(),
        }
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
        assert_eq!(refusal_of(&anyhow::anyhow!("boom")), None);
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
