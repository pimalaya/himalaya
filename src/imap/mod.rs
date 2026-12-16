//! # IMAP
//!
//! The `imap` command family, mirroring the flat RFC 3501 command list,
//! spoken on the session io-imap's binding opens for the unified commands.

pub mod backend;
pub mod cli;
pub mod envelope;
pub mod fetch;
pub mod flag;
pub mod id;
pub mod mailbox;
pub mod message;
pub mod outcome;
pub mod raw;
pub mod utils;
