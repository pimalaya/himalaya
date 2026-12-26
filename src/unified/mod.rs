//! # Unified API
//!
//! The cross-protocol commands, behaving the same whatever backend serves
//! the active account, and their domain types. Each command validates its
//! input, runs its io-pim capability over the account the session
//! keeps ([`run`]) and converts the output next to itself.
//!
//! The command tree is the same in every build carrying a mail transport,
//! `unified`, whichever backends it compiles: a
//! verb no compiled backend serves still parses, and the routing of
//! [`capability`] refuses it under `capability-missing`.

#[cfg(unified)]
pub mod attachment;
pub mod backend;
pub mod capability;
#[cfg(unified)]
pub mod email;
#[cfg(unified)]
pub mod envelope;
#[cfg(unified)]
pub mod flag;
#[cfg(unified)]
pub mod mailbox;
#[cfg(unified)]
pub mod message;
#[cfg(unified)]
pub mod run;
#[cfg(unified)]
pub mod schema;
#[cfg(unified)]
pub mod vacation;
