//! # Session
//!
//! The clients the commands of one run share, each built the first time a
//! command needs it and kept for the commands after it.
//!
//! A one-shot run uses a fresh [`Session`]; the [`crate::repl`] and the
//! [`crate::mcp`] server keep theirs, so each client connects once. A
//! failed command drops its client, whose connection may be dead or left
//! mid-exchange, and the next command builds it again.

use std::path::PathBuf;

#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
use anyhow::Result;
#[cfg(feature = "gmail")]
use io_gmail::pim::GmailPimBackend;
#[cfg(feature = "imap")]
use io_imap::pim::ImapPimBackend;
#[cfg(feature = "jmap")]
use io_jmap::pim::JmapPimBackend;
#[cfg(feature = "maildir")]
use io_maildir::pim::MaildirPimBackend;
#[cfg(feature = "mbox")]
use io_mbox::pim::MboxPimBackend;
#[cfg(feature = "msgraph")]
use io_msgraph::pim::MsgraphPimBackend;
#[cfg(any(backend, feature = "smtp"))]
use io_pim::session::PimKept;
#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
use pimalaya_cli::printer::Printer;

#[cfg(any(
    feature = "imap",
    feature = "jmap",
    feature = "gmail",
    feature = "msgraph",
    feature = "maildir",
    feature = "mbox"
))]
use crate::app::App;
#[cfg(any(backend, feature = "smtp"))]
use crate::pim::Opened;
#[cfg(feature = "pimdir")]
use crate::pimdir::pim::PimdirPimBackend;
#[cfg(feature = "sieve")]
use crate::sieve::client::SieveClient;
#[cfg(feature = "smtp")]
use crate::smtp::cli::SmtpRaw;
use crate::unified::backend::Backend;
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
    /// The account the unified commands on the PIM contract run over,
    /// kept until a command fails or loses its connection.
    #[cfg(any(backend, feature = "smtp"))]
    pub pim: PimKept<Opened>,
    /// The binding session of the `imap` commands, apart from the unified
    /// one so that the mailbox they select stays theirs.
    #[cfg(feature = "imap")]
    pub imap: Option<(Account, (ImapPimBackend, App<'static>))>,
    /// The binding session of the `jmap` commands, which `vacation` shares,
    /// apart from the unified one as v3 kept its client.
    #[cfg(feature = "jmap")]
    pub jmap: Option<(Account, (JmapPimBackend, App<'static>))>,
    /// The binding session of the `gmail` commands, which `vacation`
    /// shares, apart from the unified one as v3 kept its client.
    #[cfg(feature = "gmail")]
    pub gmail: Option<(Account, (GmailPimBackend, App<'static>))>,
    /// The binding session of the `msgraph` commands, apart from the
    /// unified one as v3 kept its client.
    #[cfg(feature = "msgraph")]
    pub msgraph: Option<(Account, (MsgraphPimBackend, App<'static>))>,
    /// The binding store of the `maildir` commands, apart from the
    /// unified one as v3 kept its client.
    #[cfg(feature = "maildir")]
    pub maildir: Option<(Account, (MaildirPimBackend, App<'static>))>,
    /// The binding store of the `mbox` commands, apart from the unified
    /// one as v3 kept its client.
    #[cfg(feature = "mbox")]
    pub mbox: Option<(Account, (MboxPimBackend, App<'static>))>,
    /// The binding store of the `pimdir` commands, apart from the unified
    /// one as v3 kept its client.
    #[cfg(feature = "pimdir")]
    pub pimdir: Option<(Account, PimdirPimBackend)>,
    /// The binding session of the `smtp` commands.
    #[cfg(feature = "smtp")]
    pub smtp: Option<(Account, SmtpRaw)>,
    /// The client of the `sieve` commands.
    #[cfg(feature = "sieve")]
    pub sieve: Option<(Account, SieveClient)>,
}

/// The account a session runs against, as the global flags name it.
#[derive(Clone, Copy, Debug, Default)]
pub struct SessionAccount<'a> {
    /// The configuration paths, `-c` or the canonical ones.
    pub config_paths: &'a [PathBuf],
    /// The account `-a` names, the default one when `None`.
    pub name: Option<&'a str>,
    /// The backend `--backend` allows for the unified commands.
    pub backend: Backend,
}

#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
impl SessionAccount<'_> {
    /// Runs a command over the client in `slot`, building it when empty and
    /// emptying it when the command fails.
    pub fn run<P: Printer, C>(
        self,
        printer: &mut P,
        slot: &mut Option<(Account, C)>,
        build: impl FnOnce(Config, String, AccountConfig) -> Result<(Account, C)>,
        command: impl FnOnce(&mut P, &mut Account, &mut C) -> Result<()>,
    ) -> Result<()> {
        let (account, client) = match slot.take() {
            Some(kept) => slot.insert(kept),
            None => {
                let (config, name, account_config) = resolve_account(self.config_paths, self.name)?;
                slot.insert(build(config, name, account_config)?)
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
            pim: PimKept::default(),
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
        return self.pim.kept.is_some();

        #[cfg(not(any(backend, feature = "smtp")))]
        false
    }

    /// Keeps the unified client's connection alive for an idle caller:
    /// `NOOP` on IMAP, nothing for a stateless backend or an empty slot.
    ///
    /// A failure empties the slot, so the next command connects again.
    pub fn keep_alive(&mut self) -> anyhow::Result<()> {
        #[cfg(any(backend, feature = "smtp"))]
        return self.pim.keep(Opened::keep_alive);

        #[cfg(not(any(backend, feature = "smtp")))]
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

        let account = SessionAccount {
            config_paths: &config_paths,
            ..Default::default()
        };
        let mut printer = StdoutPrinter::new(&JsonFlag::default());
        let mut slot: Option<(Account, ())> = None;
        let builds = Cell::new(0);
        let build = |config: Config, _name, _account_config| {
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
