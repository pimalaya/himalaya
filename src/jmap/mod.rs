//! # JMAP
//!
//! The `jmap` command family, one subcommand group per RFC 8621 data
//! type, spoken on the session io-jmap's binding reads for the unified
//! commands.

pub mod backend;
pub mod cli;
pub mod email;
pub mod error;
pub mod identity;
pub mod mailbox;
pub mod query;
pub mod raw;
pub mod request;
pub mod set;
pub mod submission;
pub mod thread;
pub mod vacation;
