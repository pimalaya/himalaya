//! # Account configuration
//!
//! One `[accounts.<name>]` block of the TOML schema, carrying the
//! optional per-backend sub-blocks its protocols need, and the account
//! `tls` and `proxy` tables its network backends inherit.

use std::path::PathBuf;

use pimalaya_config::net::{ProxyConfig, TlsConfig};
use serde::{Deserialize, de::IgnoredAny};

use crate::config::{
    envelope::EnvelopeConfig, gmail::GmailConfig, imap::ImapConfig, jmap::JmapConfig,
    mailbox::MailboxConfig, maildir::MaildirConfig, mbox::MboxConfig, message::MessageConfig,
    msgraph::MsgraphConfig, pimdir::PimdirConfig, sieve::SieveConfig, smtp::SmtpConfig,
};

/// One `[accounts.<name>]` block, refusing a key it does not know but
/// the `tui` table.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct AccountConfig {
    /// Whether a command with no `-a/--account` runs against this one.
    #[serde(default)]
    pub default: bool,
    /// Address this account sends as, absent `--from`.
    ///
    /// Neither validated nor required, an account that never composes
    /// having no use for it. Aliased to `from`, the spelling himalaya-tui
    /// writes, the two binaries sharing one file.
    #[serde(alias = "from")]
    pub email: Option<String>,
    /// Name the `From` address carries, falling back to the global one.
    ///
    /// Quoting and encoding are the MIME builder's business, so write the
    /// name as it should read. Aliased to `from-name`, the spelling
    /// himalaya-tui writes.
    #[serde(alias = "from-name")]
    pub display_name: Option<String>,
    /// Signature appended to a composed message, falling back to the
    /// global one.
    ///
    /// The value is the signature alone, the separator before it being
    /// `signature-delim`'s business, so one written for either binary
    /// reads the same in the other.
    pub signature: Option<String>,
    /// Separator written before the signature, defaulting to the RFC 3676
    /// section 4.3 `"-- \n"`.
    ///
    /// Written verbatim, so a value meant to stand on its own line carries
    /// its own trailing newline.
    pub signature_delim: Option<String>,
    /// Directory attachments are downloaded to.
    #[serde(default, deserialize_with = "pimalaya_config::shell::expanded_opt")]
    pub downloads_dir: Option<PathBuf>,
    /// `envelope list` rendering options.
    #[serde(default)]
    pub envelope: EnvelopeConfig,
    /// Mailbox aliases.
    #[serde(default)]
    pub mailbox: MailboxConfig,
    /// Message sending options.
    #[serde(default)]
    pub message: MessageConfig,
    /// Proxy every network backend of this account goes through, unless
    /// its own block names one.
    #[serde(default)]
    pub proxy: Option<ProxyConfig>,
    /// TLS every network backend of this account uses, a backend's own
    /// `tls` overriding it field by field.
    #[serde(default)]
    pub tls: Option<TlsConfig>,
    /// The IMAP backend of this account.
    pub imap: Option<ImapConfig>,
    /// The JMAP backend of this account.
    pub jmap: Option<JmapConfig>,
    /// The Gmail backend of this account.
    pub gmail: Option<GmailConfig>,
    /// The Microsoft Graph backend of this account.
    pub msgraph: Option<MsgraphConfig>,
    /// The Maildir backend of this account.
    pub maildir: Option<MaildirConfig>,
    /// The mbox backend of this account.
    pub mbox: Option<MboxConfig>,
    /// The pimdir backend of this account.
    pub pimdir: Option<PimdirConfig>,
    /// The SMTP transport of this account.
    pub smtp: Option<SmtpConfig>,
    /// The ManageSieve endpoint of this account.
    pub sieve: Option<SieveConfig>,
    /// himalaya-tui's own keys of this account.
    #[serde(default)]
    pub tui: Option<IgnoredAny>,
}

impl AccountConfig {
    /// Hands the account TLS to every network backend, each field its
    /// own `tls` leaves unset taking the account's.
    pub fn inherit_tls(&mut self) {
        let Some(tls) = &self.tls else {
            return;
        };

        let slots = [
            self.imap.as_mut().map(|c| &mut c.tls),
            self.jmap.as_mut().map(|c| &mut c.tls),
            self.gmail.as_mut().map(|c| &mut c.tls),
            self.msgraph.as_mut().map(|c| &mut c.tls),
            self.smtp.as_mut().map(|c| &mut c.tls),
            self.sieve.as_mut().map(|c| &mut c.tls),
        ];

        for slot in slots.into_iter().flatten() {
            slot.inherit(tls);
        }
    }

    /// Hands the account proxy to every network backend naming none of
    /// its own.
    pub fn inherit_proxy(&mut self) {
        let Some(proxy) = &self.proxy else {
            return;
        };

        let slots = [
            self.imap.as_mut().map(|c| &mut c.proxy),
            self.jmap.as_mut().map(|c| &mut c.proxy),
            self.gmail.as_mut().map(|c| &mut c.proxy),
            self.msgraph.as_mut().map(|c| &mut c.proxy),
            self.smtp.as_mut().map(|c| &mut c.proxy),
            self.sieve.as_mut().map(|c| &mut c.proxy),
        ];

        for slot in slots.into_iter().flatten() {
            slot.get_or_insert_with(|| proxy.clone());
        }
    }
}
