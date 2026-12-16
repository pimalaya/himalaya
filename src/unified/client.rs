//! # Email client
//!
//! The cross-protocol client the unified subcommands not yet on the PIM
//! contract run over: one storage backend.
//!
//! The storage backend is the one [`Resolution`] picks: the first
//! configured one `--backend` allows, local before network. Each method
//! matches on it and calls that protocol's adapter, which takes and returns
//! the CLI's own [`crate::unified::email`] types.
//!
//! The active [`Account`] is threaded as a sibling argument through every
//! `execute` chain rather than bundled into the client.

#![cfg_attr(not(backend), allow(unused_variables))]

use anyhow::{Result, anyhow};
use pimalaya_config::secret::SecretResolver;

#[cfg(feature = "gmail")]
use crate::gmail::client::GmailClient;
#[cfg(feature = "imap")]
use crate::imap::client::ImapClient;
#[cfg(feature = "jmap")]
use crate::jmap::client::JmapClient;
#[cfg(feature = "maildir")]
use crate::maildir::client::MaildirClient;
#[cfg(feature = "mbox")]
use crate::mbox::client::MboxClient;
#[cfg(feature = "msgraph")]
use crate::msgraph::client::MsgraphClient;
#[cfg(feature = "pimdir")]
use crate::pimdir::client::PimdirClient;
use crate::{
    account::context::Account,
    config::{AccountConfig, Config},
    unified::{
        backend::Backend,
        capability::Resolution,
        email::{envelope::EnvelopePage, outcome::Outcome, search::query::SearchEmailsQuery},
    },
};

/// The client the unified subcommands not yet on the PIM contract run
/// over.
pub struct EmailClient {
    /// The transports the account's verbs resolve to.
    resolution: Resolution,
    storage: Option<BackendClient>,
}

/// The active storage backend, one of the compiled-in per-protocol
/// clients.
enum BackendClient {
    #[cfg(feature = "imap")]
    Imap(Box<ImapClient>),
    #[cfg(feature = "jmap")]
    Jmap(Box<JmapClient>),
    #[cfg(feature = "gmail")]
    Gmail(Box<GmailClient>),
    #[cfg(feature = "msgraph")]
    Msgraph(Box<MsgraphClient>),
    #[cfg(feature = "maildir")]
    Maildir(Box<MaildirClient>),
    #[cfg(feature = "mbox")]
    Mbox(Box<MboxClient>),
    #[cfg(feature = "pimdir")]
    Pimdir(Box<PimdirClient>),
}

impl EmailClient {
    /// Opens the connections of the active account, bailing when nothing
    /// usable is configured.
    pub fn new(
        config: Config,
        name: &str,
        #[allow(unused_mut)] mut account_config: AccountConfig,
        backend: Backend,
    ) -> Result<(Account, Self)> {
        let resolution = Resolution::of(name, &account_config, backend);
        let mut resolver = SecretResolver::new();
        let storage = open_storage(&mut account_config, resolution.storage, &mut resolver)?;

        #[cfg(feature = "smtp")]
        let has_transport =
            storage.is_some() || (backend.allows_smtp() && account_config.smtp.is_some());
        #[cfg(not(feature = "smtp"))]
        let has_transport = storage.is_some();
        if !has_transport {
            let supported: Vec<Backend> = Backend::COMPILED
                .iter()
                .copied()
                .filter(|b| *b != Backend::Sieve)
                .collect();

            return Err(account_config.no_backend_error(name, backend, &supported));
        }

        let account = Account {
            name: Some(name.to_string()),
            ..Account::from(config).merge(Account::from(account_config))
        };

        Ok((
            account,
            Self {
                resolution,
                storage,
            },
        ))
    }

    /// Searches a mailbox with the unified query, one page of it.
    pub fn search_envelopes(
        &mut self,
        mailbox: &str,
        query: Option<&SearchEmailsQuery>,
        page: Option<u32>,
        page_size: Option<u32>,
        with_attachment: bool,
    ) -> Result<Outcome<EnvelopePage>> {
        let mailbox = self.resolve_mailbox_id(mailbox)?;
        let mailbox = mailbox.as_str();
        match self.storage_mut()? {
            #[cfg(feature = "imap")]
            BackendClient::Imap(client) => {
                client.search_envelopes(mailbox, query, page, page_size, with_attachment)
            }
            #[cfg(feature = "jmap")]
            BackendClient::Jmap(client) => {
                client.search_envelopes(mailbox, query, page, page_size, with_attachment)
            }
            #[cfg(feature = "maildir")]
            BackendClient::Maildir(client) => {
                client.search_envelopes(mailbox, query, page, page_size, with_attachment)
            }
            #[cfg(feature = "mbox")]
            BackendClient::Mbox(client) => {
                client.search_envelopes(mailbox, query, page, page_size, with_attachment)
            }
            #[cfg(feature = "pimdir")]
            BackendClient::Pimdir(client) => client
                .search_envelopes(mailbox, query, page, page_size, with_attachment)
                .map(Outcome::from),
            #[cfg(feature = "gmail")]
            BackendClient::Gmail(client) => {
                client.search_envelopes(mailbox, query, page, page_size, with_attachment)
            }
            #[cfg(feature = "msgraph")]
            BackendClient::Msgraph(client) => client
                .search_envelopes(mailbox, query, page, page_size, with_attachment)
                .map(Outcome::from),
            #[cfg(not(backend))]
            _ => Err(anyhow!("No storage backend is configured for this account")),
        }
    }

    /// The account the client runs for and the backends it resolved to.
    pub fn resolution(&self) -> &Resolution {
        &self.resolution
    }

    /// Maps a human mailbox name onto the backend-native id every
    /// operation method expects.
    ///
    /// Every dispatching method runs it first, so adapters only see ids.
    /// Idempotent, an id passing through unchanged, which lets a caller
    /// compare a mailbox against the trash.
    pub fn resolve_mailbox_id(&mut self, mailbox: &str) -> Result<String> {
        match self.storage_mut()? {
            #[cfg(feature = "imap")]
            BackendClient::Imap(client) => client.resolve_mailbox_id(mailbox),
            #[cfg(feature = "jmap")]
            BackendClient::Jmap(client) => client.resolve_mailbox_id(mailbox),
            #[cfg(feature = "gmail")]
            BackendClient::Gmail(client) => client.resolve_mailbox_id(mailbox),
            #[cfg(feature = "msgraph")]
            BackendClient::Msgraph(client) => client.resolve_mailbox_id(mailbox),
            #[cfg(feature = "pimdir")]
            BackendClient::Pimdir(client) => client.resolve_mailbox_id(mailbox),
            #[cfg(feature = "maildir")]
            BackendClient::Maildir(client) => client.resolve_mailbox_id(mailbox),
            #[allow(unreachable_patterns)]
            _ => Ok(mailbox.to_string()),
        }
    }

    /// Keeps the storage connection alive: `NOOP` on IMAP, nothing for a
    /// backend holding no connection between requests.
    pub fn keep_alive(&mut self) -> Result<()> {
        match self.storage.as_mut() {
            #[cfg(feature = "imap")]
            Some(BackendClient::Imap(client)) => client.keep_alive(),
            _ => Ok(()),
        }
    }

    /// Whether a command lost the storage's connection, every later one
    /// being refused: a session builds the client again rather than keep it.
    pub fn is_lost(&self) -> bool {
        match &self.storage {
            #[cfg(feature = "imap")]
            Some(BackendClient::Imap(client)) => client.session.is_lost(),
            _ => false,
        }
    }

    fn storage_mut(&mut self) -> Result<&mut BackendClient> {
        self.storage
            .as_mut()
            .ok_or_else(|| anyhow!("No storage backend is configured for this account"))
    }
}

/// Opens the storage backend the resolver picked, taking its block out
/// of the account.
#[cfg_attr(
    not(any(
        feature = "maildir",
        feature = "mbox",
        feature = "pimdir",
        feature = "jmap",
        feature = "gmail",
        feature = "msgraph",
        feature = "imap"
    )),
    allow(unused_variables)
)]
fn open_storage(
    account_config: &mut AccountConfig,
    storage: Option<Backend>,
    #[cfg_attr(not(feature = "imap"), allow(unused_variables))] resolver: &mut SecretResolver,
) -> Result<Option<BackendClient>> {
    let client = match storage {
        #[cfg(feature = "maildir")]
        Some(Backend::Maildir) => account_config
            .maildir
            .take()
            .map(|config| BackendClient::Maildir(Box::new(MaildirClient::new(config)))),
        #[cfg(feature = "mbox")]
        Some(Backend::Mbox) => account_config
            .mbox
            .take()
            .map(|config| BackendClient::Mbox(Box::new(MboxClient::new(config)))),
        #[cfg(feature = "pimdir")]
        Some(Backend::Pimdir) => match account_config.pimdir.take() {
            Some(config) => Some(BackendClient::Pimdir(Box::new(PimdirClient::new(config)?))),
            None => None,
        },
        #[cfg(feature = "jmap")]
        Some(Backend::Jmap) => match account_config.jmap.take() {
            Some(config) => {
                let client = JmapClient::new(config, &mut SecretResolver::new())?;
                Some(BackendClient::Jmap(Box::new(client)))
            }
            None => None,
        },
        #[cfg(feature = "gmail")]
        Some(Backend::Gmail) => match account_config.gmail.take() {
            Some(config) => {
                let client = GmailClient::new(config, &mut SecretResolver::new())?;
                Some(BackendClient::Gmail(Box::new(client)))
            }
            None => None,
        },
        #[cfg(feature = "msgraph")]
        Some(Backend::Msgraph) => match account_config.msgraph.take() {
            Some(config) => {
                let client = MsgraphClient::new(config, &mut SecretResolver::new())?;
                Some(BackendClient::Msgraph(Box::new(client)))
            }
            None => None,
        },
        #[cfg(feature = "imap")]
        Some(Backend::Imap) => match account_config.imap.take() {
            Some(config) => Some(BackendClient::Imap(Box::new(ImapClient::new(
                config, resolver,
            )?))),
            None => None,
        },
        _ => None,
    };

    Ok(client)
}
