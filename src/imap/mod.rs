//! # IMAP
//!
//! The `imap` command family, mirroring the flat RFC 3501 command list,
//! spoken on the session io-imap's binding opens for the unified commands.

pub mod cli;
pub mod envelope;
pub mod error;
pub mod fetch;
pub mod flag;
pub mod id;
pub mod mailbox;
pub mod message;
pub mod output;
pub mod raw;
pub mod schema;
pub mod utils;
