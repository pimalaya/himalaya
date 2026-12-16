//! # Email
//!
//! The cross-protocol email domain types, the shapes the unified
//! subcommands render.
//!
//! The unified commands ([`crate::pim`]) and the backend submodules of
//! the raw commands and the pimdir store build them.

pub mod address;
pub mod envelope;
pub mod flag;
pub mod mailbox;
pub mod outcome;
pub mod search;
#[cfg(feature = "pimdir")]
pub mod submission;
pub mod vacation;
