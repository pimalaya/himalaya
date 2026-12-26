//! # Errors
//!
//! Himalaya's failures: the stable codes a caller acts on ([`code`]), the
//! report reading them off a failure's chain ([`report`]) and the errors
//! of one item among several (`item`).
//!
//! The failures of io-pim (`pim`), of io-pimdir (`pimdir`) and of the HTTP
//! servers (`refusal`) are translated into them.

pub mod code;
#[cfg(unified)]
pub mod item;
#[cfg(bindings)]
pub mod pim;
#[cfg(feature = "pimdir")]
pub mod pimdir;
#[cfg(any(feature = "gmail", feature = "jmap", feature = "msgraph"))]
pub mod refusal;
pub mod report;
