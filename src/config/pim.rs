//! # PIM configuration
//!
//! An account's blocks translated by hand into the backends a client runs
//! on ([`AccountBackends`]): one per block the build compiles and
//! `--backend` allows, under the id of its kind (`imap`), holding the
//! binding's configuration and the source of its secret.
//!
//! The order reproduces v3's routing, a capability running on the first
//! backend serving it: the storage backend (the first of
//! [`STORAGE_ORDER`] configured), SMTP, then the other storage backends
//! in that order (the first keeping an auto-reply answers `vacation`).
//!
//! ManageSieve comes last, serving no capability: no command routes to it,
//! only the `sieve` ones reach it.
//!
//! A block that cannot be translated still becomes a backend, so the
//! routing picks what it picked before, its error raised only when a
//! command reaches it: an account whose IMAP block is wrong still reads
//! its Maildir.
//!
//! The `tls` and `proxy` tables stay Himalaya's, each network backend
//! numbered a profile of its own, which the session registers in the net
//! module when a command first reaches it.

#[cfg(feature = "smtp")]
use std::net::Ipv4Addr;

use anyhow::Error;
#[cfg(any(feature = "imap", feature = "smtp", feature = "jmap"))]
use anyhow::Result;
#[cfg(feature = "gmail")]
use io_gmail::pim::GmailPimConfig;
#[cfg(feature = "imap")]
use io_imap::{
    pim::ImapPimConfig,
    session::{ImapSessionOpenOptions, ImapSessionTransport},
};
#[cfg(feature = "jmap")]
use io_jmap::pim::{JmapPimAuth, JmapPimConfig};
#[cfg(feature = "maildir")]
use io_maildir::{client::MaildirSession, flag::KeywordHeader, pim::MaildirPimConfig};
#[cfg(feature = "mbox")]
use io_mbox::{
    client::MboxSession, format::MboxFormat, lock::MboxLockOptions, path::MboxFsPath,
    pim::MboxPimConfig,
};
#[cfg(feature = "msgraph")]
use io_msgraph::pim::MsgraphPimConfig;
#[cfg(network)]
use io_net::connect::NetProfile;
use io_pim::backends::PimBackends;
#[cfg(bindings)]
use io_pim::endpoint::PimEndpoint;
#[cfg(bindings)]
use io_pim_backends::Backend;
use io_pim_backends::BackendKind;
#[cfg(feature = "pimdir")]
use io_pimdir::client::pim::PimdirPimConfig;
#[cfg(feature = "smtp")]
use io_smtp::{pim::SmtpPimConfig, session::SmtpSessionOpenOptions};
#[cfg(network)]
use pimalaya_config::net::{ProxyConfig, TlsConfig};
use pimalaya_config::secret::Secret;
#[cfg(any(feature = "imap", feature = "smtp", feature = "jmap"))]
use url::Url;

use crate::config::account::AccountConfig;
#[cfg(feature = "maildir")]
use crate::config::maildir::{MaildirConfig, MaildirKeywordHeaderConfig, MaildirLayoutConfig};
#[cfg(feature = "mbox")]
use crate::config::mbox::{MboxConfig, MboxFormatConfig};
#[cfg(feature = "pimdir")]
use crate::config::pimdir::PimdirConfig;
#[cfg(feature = "sieve")]
use crate::sieve::client::sieve_config;
use crate::unified::capability::{STORAGE_ORDER, allows, configures};
#[cfg(any(feature = "imap", feature = "smtp", feature = "jmap"))]
use crate::utils::url::parse_server;

/// The network tables of a backend: its `tls` and its `proxy`, the
/// account's inherited, and the profile it connects with.
#[cfg(network)]
#[derive(Clone, Debug)]
pub struct PimNetTables {
    /// The profile the backend connects with.
    pub profile: NetProfile,
    /// The `tls` table.
    pub tls: TlsConfig,
    /// The `proxy` table, `None` reading the environment's.
    pub proxy: Option<ProxyConfig>,
}

/// An account's blocks as the backends a client runs on.
pub struct AccountBackends {
    /// The backends, in v3's order.
    pub pim: PimBackends<Backend>,
    /// The error of each block that could not be translated, by id.
    pub broken: Vec<(&'static str, Error)>,
    /// The network tables of each backend reaching the network, by id.
    #[cfg(network)]
    pub net: Vec<(&'static str, PimNetTables)>,
}

impl AccountBackends {
    /// Translates the blocks this build compiles and `filter` allows: the
    /// storage backend, SMTP, the other storage backends, then ManageSieve.
    pub fn of(config: &AccountConfig, filter: Option<BackendKind>) -> Self {
        let mut account = Self {
            pim: PimBackends::new(),
            broken: Vec::new(),
            #[cfg(network)]
            net: Vec::new(),
        };

        let configured =
            |backend: &&BackendKind| allows(filter, **backend) && configures(config, **backend);
        let mut storages = STORAGE_ORDER.iter().filter(configured);
        let storage = storages.next();

        if let Some(storage) = storage {
            account.push(config, *storage);
        }

        if allows(filter, BackendKind::Smtp) && configures(config, BackendKind::Smtp) {
            account.push(config, BackendKind::Smtp);
        }

        for storage in storages {
            account.push(config, *storage);
        }

        if allows(filter, BackendKind::Sieve) {
            account.push(config, BackendKind::Sieve);
        }

        account
    }

    /// Adds the backend of the `backend` block, under the id of its kind.
    ///
    /// A kind without a block here, or left out of the build, adds nothing.
    #[cfg_attr(
        not(all(
            feature = "imap",
            feature = "jmap",
            feature = "gmail",
            feature = "msgraph",
            feature = "maildir",
            feature = "mbox",
            feature = "pimdir",
            feature = "smtp",
            feature = "sieve"
        )),
        allow(unused_variables)
    )]
    fn push(&mut self, config: &AccountConfig, backend: BackendKind) {
        match backend {
            #[cfg(feature = "imap")]
            BackendKind::Imap => {
                let Some(imap) = &config.imap else { return };
                let profile = self.net("imap", &imap.tls, imap.proxy.as_ref());
                let (mut binding, secret) = match imap_config(imap) {
                    Ok(translated) => translated,
                    Err(err) => (imap_placeholder(), self.broken("imap", err)),
                };
                binding.session.profile = profile;
                let endpoint = PimEndpoint::new(binding, secret);
                self.bind("imap", Backend::Imap(endpoint));
            }
            #[cfg(feature = "jmap")]
            BackendKind::Jmap => {
                let Some(jmap) = &config.jmap else { return };
                let profile = self.net("jmap", &jmap.tls, jmap.proxy.as_ref());
                let (mut binding, secret) = match jmap_config(jmap) {
                    Ok(translated) => translated,
                    Err(err) => (jmap_placeholder(), self.broken("jmap", err)),
                };
                binding.profile = profile;
                let endpoint = PimEndpoint::new(binding, secret);
                self.bind("jmap", Backend::Jmap(endpoint));
            }
            #[cfg(feature = "gmail")]
            BackendKind::Gmail => {
                let Some(gmail) = &config.gmail else { return };
                let profile = self.net("gmail", &gmail.tls, gmail.proxy.as_ref());
                let binding = GmailPimConfig {
                    user_id: gmail.user_id.clone(),
                    alpn: gmail.alpn.clone(),
                    profile,
                };
                let secret = gmail.auth.token.clone();
                let endpoint = PimEndpoint::new(binding, Some(secret));
                self.bind("gmail", Backend::Gmail(endpoint));
            }
            #[cfg(feature = "msgraph")]
            BackendKind::Msgraph => {
                let Some(msgraph) = &config.msgraph else {
                    return;
                };
                let profile = self.net("msgraph", &msgraph.tls, msgraph.proxy.as_ref());
                let binding = MsgraphPimConfig {
                    user_id: msgraph.user_id.clone(),
                    alpn: msgraph.alpn.clone(),
                    profile,
                };
                let secret = msgraph.auth.token.clone();
                let endpoint = PimEndpoint::new(binding, Some(secret));
                self.bind("msgraph", Backend::Msgraph(endpoint));
            }
            #[cfg(feature = "maildir")]
            BackendKind::Maildir => {
                let Some(maildir) = &config.maildir else {
                    return;
                };
                let endpoint = PimEndpoint::new(maildir_config(maildir), None);
                self.bind("maildir", Backend::Maildir(endpoint));
            }
            #[cfg(feature = "mbox")]
            BackendKind::Mbox => {
                let Some(mbox) = &config.mbox else { return };
                let endpoint = PimEndpoint::new(mbox_config(mbox), None);
                self.bind("mbox", Backend::Mbox(endpoint));
            }
            #[cfg(feature = "pimdir")]
            BackendKind::Pimdir => {
                let Some(pimdir) = &config.pimdir else { return };
                let endpoint = PimEndpoint::new(pimdir_config(pimdir), None);
                self.bind("pimdir", Backend::Pimdir(endpoint));
            }
            #[cfg(feature = "smtp")]
            BackendKind::Smtp => {
                let Some(smtp) = &config.smtp else { return };
                let profile = self.net("smtp", &smtp.tls, smtp.proxy.as_ref());
                let (mut binding, secret) = match smtp_config(smtp) {
                    Ok(translated) => translated,
                    Err(err) => (smtp_placeholder(), self.broken("smtp", err)),
                };
                binding.session.profile = profile;
                let endpoint = PimEndpoint::new(binding, secret);
                self.bind("smtp", Backend::Smtp(endpoint));
            }
            #[cfg(feature = "sieve")]
            BackendKind::Sieve => {
                let Some(sieve) = &config.sieve else { return };
                let profile = self.net("sieve", &sieve.tls, sieve.proxy.as_ref());
                let (mut binding, secret) = match sieve_config(sieve) {
                    Ok(translated) => translated,
                    Err(err) => (sieve_placeholder(), self.broken("sieve", err)),
                };
                binding.session.profile = profile;
                let endpoint = PimEndpoint::new(binding, secret);
                self.bind("sieve", Backend::Sieve(endpoint));
            }
            _ => {}
        }
    }

    /// Adds the binding `binding` under `id`.
    #[cfg(bindings)]
    fn bind(&mut self, id: &str, binding: Backend) {
        self.pim.push(id, binding);
    }

    /// Records `err` as the error of `id`, its secret then none.
    #[allow(dead_code)]
    fn broken(&mut self, id: &'static str, err: Error) -> Option<Secret> {
        self.broken.push((id, err));
        None
    }

    /// Records the network tables of `id` under the next profile.
    #[cfg(network)]
    fn net(
        &mut self,
        id: &'static str,
        tls: &TlsConfig,
        proxy: Option<&ProxyConfig>,
    ) -> NetProfile {
        let profile = NetProfile(self.net.len() as u32);
        let tables = PimNetTables {
            profile,
            tls: tls.clone(),
            proxy: proxy.cloned(),
        };
        self.net.push((id, tables));
        profile
    }
}

/// The addresses the account logs in as, each once: the IMAP and SMTP SASL
/// user names holding an `@` (for PLAIN the acted-as identity too).
pub fn logins(account_config: &AccountConfig) -> Vec<String> {
    use crate::config::sasl::SaslConfig;

    let blocks = [
        account_config.imap.as_ref().and_then(|c| c.sasl.as_ref()),
        account_config.smtp.as_ref().and_then(|c| c.sasl.as_ref()),
    ];
    let mut logins: Vec<String> = Vec::new();

    for sasl in blocks.into_iter().flatten() {
        let names = match sasl {
            SaslConfig::Anonymous(_) => vec![],
            SaslConfig::Login(config) => vec![Some(&config.username)],
            SaslConfig::Plain(config) => vec![Some(&config.authcid), config.authzid.as_ref()],
            SaslConfig::Oauthbearer(config) => vec![Some(&config.username)],
            SaslConfig::Xoauth2(config) => vec![Some(&config.username)],
            SaslConfig::ScramSha256(config) => vec![Some(&config.username)],
        };
        for name in names.into_iter().flatten() {
            if name.contains('@') && !logins.contains(name) {
                logins.push(name.clone());
            }
        }
    }

    logins
}

/// The binding of an `imap` block and its SASL secret, none over a unix
/// socket.
#[cfg(feature = "imap")]
pub fn imap_config(
    config: &crate::config::imap::ImapConfig,
) -> Result<(ImapPimConfig, Option<Secret>)> {
    use crate::imap::id::resolve_auto_id_params;

    let server = parse_imap_server(&config.server)?;
    let sasl = config.sasl.as_ref().filter(|_| server.scheme() != "unix");
    let (sasl, secret) = match sasl.map(|sasl| sasl.to_pim()) {
        Some((sasl, secret)) => (Some(sasl), secret),
        None => (None, None),
    };
    let auto_id = resolve_auto_id_params(&config.id)?;
    let transport = ImapSessionTransport::from_url(&server)?;

    let config = ImapPimConfig {
        sasl,
        transport,
        session: ImapSessionOpenOptions {
            starttls: config.starttls,
            auto_id,
            sasl_ir: config.sasl_ir,
            alpn: config.alpn.clone(),
            ..Default::default()
        },
        sort_fallback: config.sort.fallback,
    };
    Ok((config, secret))
}

/// An IMAP binding standing for a block that could not be translated.
#[cfg(feature = "imap")]
fn imap_placeholder() -> ImapPimConfig {
    ImapPimConfig {
        transport: ImapSessionTransport::Tcp {
            host: String::new(),
            port: 0,
        },
        session: Default::default(),
        sasl: None,
        sort_fallback: None,
    }
}

/// Parses an IMAP server string into a URL: a full `imap://` or `imaps://`
/// URL, a bare authority or host taking `imaps://`, or a `unix://` socket.
#[cfg(feature = "imap")]
pub fn parse_imap_server(server: &str) -> Result<Url> {
    parse_server(server, "imaps", &["imap", "imaps", "unix"])
}

/// The binding of a `jmap` block and the secret of its credentials.
#[cfg(feature = "jmap")]
pub fn jmap_config(
    config: &crate::config::jmap::JmapConfig,
) -> Result<(JmapPimConfig, Option<Secret>)> {
    use crate::config::jmap::JmapAuthConfig;

    let (auth, secret) = match config.auth.clone() {
        JmapAuthConfig::Header(token) => (JmapPimAuth::Header, token),
        JmapAuthConfig::Bearer { token } => (JmapPimAuth::Bearer, token),
        JmapAuthConfig::Basic { username, password } => (JmapPimAuth::Basic { username }, password),
    };

    let config = JmapPimConfig {
        server: parse_jmap_server(&config.server)?,
        alpn: config.alpn.clone(),
        auth,
        identity_id: config.identity_id.clone(),
        drafts_mailbox_id: config.drafts_mailbox_id.clone(),
        sent_mailbox_id: config.sent_mailbox_id.clone(),
        profile: Default::default(),
    };
    Ok((config, Some(secret)))
}

/// A JMAP binding standing for a block that could not be translated.
#[cfg(feature = "jmap")]
fn jmap_placeholder() -> JmapPimConfig {
    JmapPimConfig {
        server: Url::parse("https://localhost/").expect("a valid URL"),
        alpn: Vec::new(),
        auth: JmapPimAuth::Bearer,
        identity_id: None,
        drafts_mailbox_id: None,
        sent_mailbox_id: None,
        profile: Default::default(),
    }
}

/// Parses the JMAP `server` field into a URL, a bare host taking
/// `https://`, any scheme but `http` and `https` refused.
#[cfg(feature = "jmap")]
pub fn parse_jmap_server(server: &str) -> Result<Url> {
    parse_server(server, "https", &["http", "https"])
}

/// The binding of an `smtp` block, greeting as 127.0.0.1, and its SASL
/// secret, none over a unix socket.
#[cfg(feature = "smtp")]
pub fn smtp_config(
    config: &crate::config::smtp::SmtpConfig,
) -> Result<(SmtpPimConfig, Option<Secret>)> {
    use io_smtp::session::transport::SmtpSessionTransport;

    let server = parse_smtp_server(&config.server)?;
    let sasl = config.sasl.as_ref().filter(|_| server.scheme() != "unix");
    let (sasl, secret) = match sasl.map(|sasl| sasl.to_pim()) {
        Some((sasl, secret)) => (Some(sasl), secret),
        None => (None, None),
    };

    let config = SmtpPimConfig {
        transport: SmtpSessionTransport::from_url(&server)?,
        domain: Ipv4Addr::new(127, 0, 0, 1).into(),
        session: SmtpSessionOpenOptions {
            starttls: config.starttls,
            alpn: config.alpn.clone(),
            ..Default::default()
        },
        sasl,
    };
    Ok((config, secret))
}

/// An SMTP binding standing for a block that could not be translated.
#[cfg(feature = "smtp")]
fn smtp_placeholder() -> SmtpPimConfig {
    use io_smtp::session::transport::SmtpSessionTransport;

    SmtpPimConfig {
        transport: SmtpSessionTransport::Tcp {
            host: String::new(),
            port: 0,
        },
        domain: Ipv4Addr::new(127, 0, 0, 1).into(),
        session: Default::default(),
        sasl: None,
    }
}

/// A ManageSieve binding standing for a block that could not be
/// translated.
#[cfg(feature = "sieve")]
fn sieve_placeholder() -> io_managesieve::pim::ManagesievePimConfig {
    use io_managesieve::{pim::ManagesievePimConfig, session::ManagesieveSessionTransport};

    ManagesievePimConfig {
        transport: ManagesieveSessionTransport::Tcp {
            host: String::new(),
            port: 0,
        },
        session: Default::default(),
        sasl: None,
    }
}

/// Parses an SMTP server string into a URL.
///
/// A full `smtp://` or `smtps://` URL, a bare authority or host taking
/// `smtps://`, or a `unix://` socket for a local proxy such as sirup.
#[cfg(feature = "smtp")]
pub fn parse_smtp_server(server: &str) -> Result<Url> {
    parse_server(server, "smtps", &["smtp", "smtps", "unix"])
}

/// The binding of a `maildir` block, the store taking the platform's info
/// separator as io-maildir's session.
#[cfg(feature = "maildir")]
pub fn maildir_config(config: &MaildirConfig) -> MaildirPimConfig {
    let MaildirSession {
        mut store,
        mut options,
    } = MaildirSession::new(config.root.as_path());
    store.maildirpp = config.layout == MaildirLayoutConfig::MaildirPlusPlus;
    options.dovecot_keywords = config.keywords.dovecot;
    options.keywords_header = config.keywords.header.map(|header| match header {
        MaildirKeywordHeaderConfig::XKeywords => KeywordHeader::XKeywords,
        MaildirKeywordHeaderConfig::XLabel => KeywordHeader::XLabel,
    });
    MaildirPimConfig { store, options }
}

/// The binding of an `mbox` block: its spool, format and locks, an
/// absolute path taken but under MCP.
///
/// A rewrite's temporary file goes beside the mbox, or in the system's
/// directory where that cannot be written to: without the fallback a
/// spool the user cannot write beside could not be rewritten at all.
#[cfg(feature = "mbox")]
pub fn mbox_config(config: &MboxConfig) -> MboxPimConfig {
    let mut session = MboxSession::new(config.root.as_path());
    session.store.inbox = config.inbox.as_deref().map(Into::into);
    session.store.thunderbird = config.thunderbird;
    session.format = match config.format {
        MboxFormatConfig::Mboxo => MboxFormat::MboxO,
        MboxFormatConfig::Mboxrd => MboxFormat::MboxRd,
        MboxFormatConfig::Mboxcl => MboxFormat::MboxCl,
        MboxFormatConfig::Mboxcl2 => MboxFormat::MboxCl2,
    };
    session.scanner.content_length = session.format.has_content_length();
    session.lock = MboxLockOptions {
        skip_dotlock: !config.lock.dotlock,
        skip_fcntl: !config.lock.fcntl,
        timeout_secs: config.lock.timeout,
        stale_secs: None,
    };
    session.temp_fallback_dir = Some(MboxFsPath::from(std::env::temp_dir()));
    let absolute = !crate::mcp::paths_closed();
    MboxPimConfig { session, absolute }
}

/// The binding of a `pimdir` block, every action it stages recorded as
/// Himalaya's, no send pending.
#[cfg(feature = "pimdir")]
pub fn pimdir_config(config: &PimdirConfig) -> PimdirPimConfig {
    PimdirPimConfig {
        root: config.root.clone(),
        account: config.account.clone(),
        producer: String::from("himalaya"),
        outbox: None,
        copy: false,
    }
}

#[cfg(test)]
mod tests {
    /// An account's logins are its IMAP and SMTP SASL user names reading
    /// as addresses, each once.
    #[test]
    fn the_logins_are_the_sasl_names_holding_an_address() {
        use pimalaya_config::toml::TomlConfig;

        use crate::config::{Config, pim::logins};

        let toml = "[accounts.icloud]\n\
                    imap.server = \"imap.example.org\"\n\
                    imap.sasl.plain.username = \"me@example.org\"\n\
                    imap.sasl.plain.password.raw = \"x\"\n\
                    imap.sasl.plain.authzid = \"shared@example.org\"\n\
                    smtp.server = \"smtp.example.org\"\n\
                    smtp.sasl.login.username = \"me@example.org\"\n\
                    smtp.sasl.login.password.raw = \"x\"\n\
                    [accounts.local]\n\
                    imap.server = \"imap.example.org\"\n\
                    imap.sasl.login.username = \"me\"\n\
                    imap.sasl.login.password.raw = \"x\"\n";

        let mut config: Config = toml::from_str(toml).unwrap();
        let (_, icloud) = config.take_account(Some("icloud")).unwrap();
        assert_eq!(logins(&icloud), ["me@example.org", "shared@example.org"]);
        let (_, local) = config.take_account(Some("local")).unwrap();
        assert!(logins(&local).is_empty());
    }

    #[cfg(feature = "jmap")]
    #[test]
    fn a_non_ascii_jmap_host_is_refused() {
        use crate::config::pim::parse_jmap_server;

        assert!(parse_jmap_server("https://b\u{fc}cher.example/jmap").is_err());
        assert!(parse_jmap_server("b\u{fc}cher.example").is_err());

        let url = parse_jmap_server("https://xn--bcher-kva.example/jmap").unwrap();
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
        let url = parse_jmap_server("xn--bcher-kva.example").unwrap();
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
    }
}
