//! # Utilities
//!
//! The small helpers several command families share: line endings, list
//! counts, raw output, write receipts and server URLs.

#[cfg(bindings)]
pub mod crlf;
#[cfg(any(
    feature = "gmail",
    feature = "msgraph",
    feature = "jmap",
    feature = "maildir",
    feature = "mbox",
    feature = "sieve"
))]
pub mod id;
pub mod listing;
#[cfg(any(feature = "gmail", feature = "msgraph"))]
pub mod output;
#[cfg(any(
    feature = "imap",
    feature = "smtp",
    feature = "jmap",
    feature = "sieve"
))]
pub mod url;
