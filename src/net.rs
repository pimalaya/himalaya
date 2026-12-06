//! # Network budget
//!
//! The one deadline every network backend's host gives pimalaya-stream's
//! `NetHost`, as cairn/spec/backends.md asks.

use std::time::Duration;

/// How long a read, a connect, a TLS handshake or a write waits for the
/// server: one minute, each socket operation its own budget.
pub const NET_TIMEOUT: Duration = Duration::from_secs(60);
