//! # mbox
//!
//! The `mbox` block converted into io-mbox's backend, for the unified and
//! the raw commands.

use std::env;

use io_mbox::{
    client::MboxSession, format::MboxFormat, lock::MboxLockOptions, path::MboxFsPath,
    pim::MboxPimBackend,
};

use crate::{
    config::mbox::{MboxConfig, MboxFormatConfig},
    mcp,
};

impl From<MboxFormatConfig> for MboxFormat {
    fn from(format: MboxFormatConfig) -> Self {
        match format {
            MboxFormatConfig::Mboxo => Self::MboxO,
            MboxFormatConfig::Mboxrd => Self::MboxRd,
            MboxFormatConfig::Mboxcl => Self::MboxCl,
            MboxFormatConfig::Mboxcl2 => Self::MboxCl2,
        }
    }
}

/// The binding of an `mbox` block: its spool, format and locks, an
/// absolute path taken but under MCP.
///
/// A rewrite's temporary file goes beside the mbox, or in the system's
/// directory where that cannot be written to: without the fallback a
/// spool the user cannot write beside could not be rewritten at all.
impl From<MboxConfig> for MboxPimBackend {
    fn from(config: MboxConfig) -> Self {
        let mut session = MboxSession::new(config.root.as_path());
        session.store.inbox = config.inbox.as_deref().map(Into::into);
        session.store.thunderbird = config.thunderbird;
        session.format = config.format.into();
        session.scanner.content_length = session.format.has_content_length();
        session.lock = MboxLockOptions {
            skip_dotlock: !config.lock.dotlock,
            skip_fcntl: !config.lock.fcntl,
            timeout_secs: config.lock.timeout,
            stale_secs: None,
        };
        session.temp_fallback_dir = Some(MboxFsPath::from(env::temp_dir()));
        let absolute = !mcp::paths_closed();
        Self { session, absolute }
    }
}
