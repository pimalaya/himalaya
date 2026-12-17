//! # Maildir
//!
//! The `maildir` block converted into io-maildir's backend, for the
//! unified and the raw commands.

use io_maildir::{client::MaildirSession, flag::KeywordHeader, pim::MaildirPimBackend};

use crate::config::maildir::{MaildirConfig, MaildirKeywordHeaderConfig, MaildirLayoutConfig};

impl From<MaildirKeywordHeaderConfig> for KeywordHeader {
    fn from(header: MaildirKeywordHeaderConfig) -> Self {
        match header {
            MaildirKeywordHeaderConfig::XKeywords => Self::XKeywords,
            MaildirKeywordHeaderConfig::XLabel => Self::XLabel,
        }
    }
}

/// The binding of a `maildir` block, the store taking the platform's info
/// separator as io-maildir's session.
impl From<MaildirConfig> for MaildirPimBackend {
    fn from(config: MaildirConfig) -> Self {
        let MaildirSession {
            mut store,
            mut options,
        } = MaildirSession::new(config.root.as_path());
        store.maildirpp = config.layout == MaildirLayoutConfig::MaildirPlusPlus;
        options.dovecot_keywords = config.keywords.dovecot;
        options.keywords_header = config.keywords.header.map(Into::into);
        Self { store, options }
    }
}
