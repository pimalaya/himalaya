//! # Session
//!
//! The clients the commands of one run share, each built the first time a
//! command needs it and kept for the commands after it.
//!
//! A one-shot run uses a fresh [`Session`]; the [`crate::repl`] and the
//! [`crate::mcp`] server keep theirs, so each client connects once. A
//! failed command drops its client, whose connection may be dead or left
//! mid-exchange, and the next command builds it again.
//!
//! A client runs on an `App` borrowing the network settings it was built
//! with, which the session's [`NetViews`] keep.

use std::{cell::OnceCell, path::PathBuf};

#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
use anyhow::Result;
use io_free_hosts::net::view::NetView;
#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
use pimalaya_cli::printer::Printer;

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
#[cfg(feature = "sieve")]
use crate::sieve::client::SieveClient;
#[cfg(feature = "smtp")]
use crate::smtp::client::SmtpClient;
use crate::unified::backend::Backend;
#[cfg(any(backend, feature = "smtp"))]
use crate::unified::client::EmailClient;
#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
use crate::{
    account::context::Account,
    cli::resolve_account,
    config::{AccountConfig, Config},
};

/// The clients of one run, one optional slot per client kind.
pub struct Session<'a> {
    /// The account every client of the session is built for.
    pub account: SessionAccount<'a>,
    /// The client of the unified commands.
    #[cfg(any(backend, feature = "smtp"))]
    pub email: Option<(Account, EmailClient<'a>)>,
    /// The client of the `imap` commands.
    #[cfg(feature = "imap")]
    pub imap: Option<(Account, ImapClient<'a>)>,
    /// The client of the `jmap` commands.
    #[cfg(feature = "jmap")]
    pub jmap: Option<(Account, JmapClient<'a>)>,
    /// The client of the `gmail` commands.
    #[cfg(feature = "gmail")]
    pub gmail: Option<(Account, GmailClient<'a>)>,
    /// The client of the `msgraph` commands.
    #[cfg(feature = "msgraph")]
    pub msgraph: Option<(Account, MsgraphClient<'a>)>,
    /// The client of the `maildir` commands.
    #[cfg(feature = "maildir")]
    pub maildir: Option<(Account, MaildirClient<'a>)>,
    /// The client of the `mbox` commands.
    #[cfg(feature = "mbox")]
    pub mbox: Option<(Account, MboxClient<'a>)>,
    /// The client of the `pimdir` commands.
    #[cfg(feature = "pimdir")]
    pub pimdir: Option<(Account, PimdirClient)>,
    /// The client of the `smtp` commands.
    #[cfg(feature = "smtp")]
    pub smtp: Option<(Account, SmtpClient<'a>)>,
    /// The client of the `sieve` commands.
    #[cfg(feature = "sieve")]
    pub sieve: Option<(Account, SieveClient<'a>)>,
}

/// The account a session runs against, as the global flags name it.
#[derive(Clone, Copy, Debug)]
pub struct SessionAccount<'a> {
    /// The configuration paths, `-c` or the canonical ones.
    pub config_paths: &'a [PathBuf],
    /// The account `-a` names, the default one when `None`.
    pub name: Option<&'a str>,
    /// The backend `--backend` allows for the unified commands.
    pub backend: Backend,
    /// The network settings of the clients built.
    pub views: &'a NetViews,
}

/// The network settings of a session's clients, each kept until the
/// session ends, so that a client's `App` can borrow them.
///
/// A client built again after a failure keeps the settings of its new
/// configuration beside the ones before.
#[derive(Debug, Default)]
pub struct NetViews {
    view: OnceCell<NetView>,
    next: OnceCell<Box<NetViews>>,
}

impl NetViews {
    /// Keeps `view` and lends it.
    pub fn keep(&self, view: NetView) -> &NetView {
        let mut views = self;

        loop {
            if views.view.get().is_none() {
                return views.view.get_or_init(|| view);
            }

            views = views.next.get_or_init(Box::default);
        }
    }
}

#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
impl<'a> SessionAccount<'a> {
    /// Runs a command over the client in `slot`, building it when empty and
    /// emptying it when the command fails.
    ///
    /// `build` is handed the session's [`NetViews`] to keep the client's
    /// network settings in.
    pub fn run<P: Printer, C>(
        self,
        printer: &mut P,
        slot: &mut Option<(Account, C)>,
        build: impl FnOnce(&'a NetViews, Config, String, AccountConfig) -> Result<(Account, C)>,
        command: impl FnOnce(&mut P, &mut Account, &mut C) -> Result<()>,
    ) -> Result<()> {
        let (account, client) = match slot.take() {
            Some(kept) => slot.insert(kept),
            None => {
                let (config, name, account_config) = resolve_account(self.config_paths, self.name)?;
                slot.insert(build(self.views, config, name, account_config)?)
            }
        };

        let result = command(printer, account, client);

        if result.is_err() {
            *slot = None;
        }

        result
    }
}

impl<'a> Session<'a> {
    /// A session for `account` holding no client yet.
    pub fn new(account: SessionAccount<'a>) -> Self {
        Self {
            account,
            #[cfg(any(backend, feature = "smtp"))]
            email: None,
            #[cfg(feature = "imap")]
            imap: None,
            #[cfg(feature = "jmap")]
            jmap: None,
            #[cfg(feature = "gmail")]
            gmail: None,
            #[cfg(feature = "msgraph")]
            msgraph: None,
            #[cfg(feature = "maildir")]
            maildir: None,
            #[cfg(feature = "mbox")]
            mbox: None,
            #[cfg(feature = "pimdir")]
            pimdir: None,
            #[cfg(feature = "smtp")]
            smtp: None,
            #[cfg(feature = "sieve")]
            sieve: None,
        }
    }

    /// Whether the unified client is built, so the next unified command
    /// runs over it rather than connecting first.
    pub fn is_connected(&self) -> bool {
        #[cfg(any(backend, feature = "smtp"))]
        return self.email.is_some();

        #[cfg(not(any(backend, feature = "smtp")))]
        false
    }

    /// Keeps the unified client's connection alive for an idle caller:
    /// `NOOP` on IMAP, nothing for a stateless backend or an empty slot.
    ///
    /// A failure empties the slot, so the next command connects again.
    pub fn keep_alive(&mut self) -> anyhow::Result<()> {
        #[cfg(any(backend, feature = "smtp"))]
        if let Some((_, client)) = self.email.as_mut() {
            let result = client.keep_alive();

            if result.is_err() {
                self.email = None;
            }

            return result;
        }

        Ok(())
    }
}

#[cfg(all(test, any(backend, feature = "smtp", feature = "sieve")))]
mod tests {
    use std::{cell::Cell, fs};

    use anyhow::bail;
    use pimalaya_cli::{clap::args::JsonFlag, printer::StdoutPrinter};
    use tempfile::TempDir;

    use crate::{account::context::Account, session::*};

    #[test]
    fn a_kept_client_is_built_once_and_rebuilt_after_a_failure() {
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.toml");
        fs::write(&config_path, "[accounts.a]\ndefault = true\n").unwrap();
        let config_paths = [config_path];
        let views = NetViews::default();

        let account = SessionAccount {
            config_paths: &config_paths,
            name: None,
            backend: Backend::default(),
            views: &views,
        };
        let mut printer = StdoutPrinter::new(&JsonFlag::default());
        let mut slot: Option<(Account, ())> = None;
        let builds = Cell::new(0);
        let build = |_: &NetViews, config: Config, _name, _account_config| {
            builds.set(builds.get() + 1);
            Ok((Account::from(config), ()))
        };

        account
            .run(&mut printer, &mut slot, build, |_, _, _| Ok(()))
            .unwrap();
        account
            .run(&mut printer, &mut slot, build, |_, _, _| Ok(()))
            .unwrap();
        assert_eq!(builds.get(), 1);

        let failed = account.run(&mut printer, &mut slot, build, |_, _, _| bail!("Dead"));
        assert!(failed.is_err());
        assert!(slot.is_none());

        account
            .run(&mut printer, &mut slot, build, |_, _, _| Ok(()))
            .unwrap();
        assert_eq!(builds.get(), 2);
    }
}
