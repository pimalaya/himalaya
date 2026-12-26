//! # Maildir
//!
//! The `maildir` command family, covering what maps onto the on-disk
//! layout, over the store of io-maildir's binding.

pub mod arg;
pub mod cli;
pub mod create;
pub mod delete;
pub mod flag;
pub mod list;
pub mod message;
pub mod raw;
pub mod rename;
pub mod schema;
