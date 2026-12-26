//! # Raw protocol input and output
//!
//! What the protocol passthroughs share: the raw command the IMAP, SMTP
//! and ManageSieve commands take ([`command`]), and the JSON payload the
//! Gmail, JMAP and Microsoft Graph requests print ([`json`]).

#[cfg(any(feature = "imap", feature = "smtp", feature = "sieve"))]
pub mod command;
#[cfg(any(feature = "gmail", feature = "jmap", feature = "msgraph"))]
pub mod json;
