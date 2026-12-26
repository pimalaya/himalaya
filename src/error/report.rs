//! # Error report
//!
//! The code a failure is reported under at every exit (one-shot run, REPL
//! line, MCP call): [`code`] reads it off the chain, and [`coded`]
//! attaches it.
//!
//! A command a server refused takes the refusal's code
//! (`permission-denied`, `quota-exceeded`, `rate-limited`), an account
//! pimalaya-config could not take an `account-*` code.

use anyhow::Error;
use pimalaya_cli::error::{code_of, with_code};
use pimalaya_config::toml::AccountError;

use crate::error::code::ErrorCode;

/// Gives a failure the code of the account or server refusal its chain
/// carries, its messages kept (see [`with_code`]).
pub fn coded(err: Error) -> Error {
    with_code(err, typed_code)
}

/// The code of `err`: the one a coded error in its chain carries, else
/// the one a typed error under it names.
pub fn code(err: &Error) -> Option<ErrorCode> {
    code_of(err).or_else(|| typed_code(err))
}

/// A reader of one kind of typed errors, coding those it knows.
type Reader = fn(&(dyn std::error::Error + 'static)) -> Option<ErrorCode>;

/// The code of the first cause in `err`'s chain a reader codes: the account
/// taken, or the refusal of the server that answered.
fn typed_code(err: &Error) -> Option<ErrorCode> {
    let readers: &[Reader] = &[
        account_code,
        #[cfg(feature = "imap")]
        crate::imap::error::refusal_code,
        #[cfg(feature = "jmap")]
        crate::jmap::error::refusal_code,
        #[cfg(feature = "gmail")]
        crate::gmail::error::refusal_code,
        #[cfg(feature = "msgraph")]
        crate::msgraph::error::refusal_code,
    ];

    err.chain()
        .find_map(|cause| readers.iter().find_map(|reader| reader(cause)))
}

/// The code of the account `-a` names, or the default one, not taken.
fn account_code(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorCode> {
    cause
        .downcast_ref::<AccountError>()
        .map(ErrorCode::of_account)
}
