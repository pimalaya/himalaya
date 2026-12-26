//! # Session
//!
//! What the commands of one run share: the account the global flags name,
//! loaded the first time a command needs it ([`AccountSource`]), the
//! secrets resolved by command ([`PimMemo`]) and two clients on the
//! account ([`Client`]).
//!
//! One client runs the unified commands, the other the raw ones, so the
//! mailbox a raw `imap select` selects stays selected whatever a unified
//! command does in between: `imap expunge --no-select` acts on it.
//!
//! A one-shot run uses a fresh [`Session`]; the [`crate::repl`] and the
//! [`crate::mcp`] server keep theirs, so while the commands succeed the
//! account loads once and each backend connects once per client.
//!
//! A failed command forgets the account and its secrets, so a
//! configuration corrected after a failure is read again.
//!
//! It drops the client it ran on, the raw one whole, and leaves the other
//! alone, so a raw selection outlives a failed unified command. A partial
//! outcome counts as a failure, a command refused before it ran drops
//! neither.
//!
//! The memo lives on the session alone: it is lent to a client for the
//! time of a command, so a command naming one secret, an account's or a
//! proxy's, runs once.
//!
//! [`Session::close`] closes the sessions kept at exit.

use std::path::PathBuf;

use anyhow::Result;
use io_pim::endpoint::PimMemo;
use io_pim_backends::BackendKind;

#[cfg(bindings)]
use crate::client::Client;
use crate::{
    account::Account,
    cli::resolve_account,
    config::{Config, account::AccountConfig},
};

/// The clients of one run and the account they are opened for.
pub struct Session<'a> {
    /// The account the global flags name, loaded on first use.
    pub source: AccountSource<'a>,
    /// The backend `--backend` allows for the unified commands.
    pub backend: Option<BackendKind>,
    /// The secrets resolved by command, account and proxy ones alike,
    /// lent to the client a command runs on.
    pub memo: PimMemo,
    /// The client of the unified commands, kept until one fails.
    #[cfg(unified)]
    pub unified: Option<Client>,
    /// The client of the raw commands, on every backend of the account,
    /// kept until a raw one fails.
    #[cfg(bindings)]
    pub raw: Option<Client>,
}

impl<'a> Session<'a> {
    /// A session for the account `name` of the configuration at
    /// `config_paths`, the default one when `None`, nothing loaded yet.
    ///
    /// The unified commands run under `backend`.
    pub fn new(
        config_paths: &'a [PathBuf],
        name: Option<&'a str>,
        backend: Option<BackendKind>,
    ) -> Self {
        Self {
            source: AccountSource::new(config_paths, name),
            backend,
            memo: PimMemo::new(),
            #[cfg(unified)]
            unified: None,
            #[cfg(bindings)]
            raw: None,
        }
    }

    /// The account, loaded the first time it is asked.
    pub fn account(&mut self) -> Result<&LoadedAccount> {
        self.source.load()
    }

    /// Forgets the account and its secrets, so the next command reads the
    /// configuration again: a failure may come from a file corrected since.
    pub fn forget(&mut self) {
        self.source.loaded = None;
        self.memo.clear();
    }

    /// Runs the raw `command` over the `kind` backend, its session opened
    /// first unless a command before it did.
    ///
    /// A failure drops the client whole.
    #[cfg(bindings)]
    pub fn raw(
        &mut self,
        kind: BackendKind,
        command: impl FnOnce(&mut Client) -> Result<()>,
    ) -> Result<()> {
        let loaded = self.source.load()?;
        let client = self.raw.get_or_insert_with(|| Client::new(loaded, None));

        let result = client.lent(&mut self.memo, |client| {
            client.open(kind)?;
            command(client)
        });

        if result.is_err() {
            self.drop_raw();
        }

        result
    }

    /// Closes the raw client and drops it.
    #[cfg(bindings)]
    fn drop_raw(&mut self) {
        if let Some(mut raw) = self.raw.take() {
            raw.close();
        }
    }

    /// Whether the unified client is built, so the next unified command
    /// runs over it rather than connecting first.
    pub fn is_connected(&self) -> bool {
        #[cfg(unified)]
        return self.unified.is_some();

        #[cfg(not(unified))]
        false
    }

    /// Keeps the unified sessions alive for an idle caller: `NOOP` on
    /// IMAP, nothing for a stateless backend or no client built.
    ///
    /// A failure drops the client and forgets the account, so the next
    /// command builds it again.
    pub fn keep_alive(&mut self) -> Result<()> {
        #[cfg(unified)]
        if let Some(unified) = &mut self.unified {
            let kept = unified.lent(&mut self.memo, Client::keep);
            if kept.is_err() {
                self.unified = None;
                self.forget();
            }
            return kept;
        }

        Ok(())
    }

    /// Closes the sessions the clients keep, politely (`LOGOUT`), a
    /// failure logged.
    pub fn close(&mut self) {
        #[cfg(unified)]
        if let Some(mut unified) = self.unified.take() {
            unified.close();
        }

        #[cfg(bindings)]
        self.drop_raw();
    }
}

/// The account a session runs against, as the global flags name it,
/// loaded when a command needs it and kept until one fails.
pub struct AccountSource<'a> {
    /// The configuration paths, `-c` or the canonical ones.
    pub config_paths: &'a [PathBuf],
    /// The account `-a` names, the default one when `None`.
    pub name: Option<&'a str>,
    /// The account once loaded.
    loaded: Option<LoadedAccount>,
}

impl<'a> AccountSource<'a> {
    /// The account `name` of the configuration at `config_paths`, not
    /// loaded yet.
    pub fn new(config_paths: &'a [PathBuf], name: Option<&'a str>) -> Self {
        Self {
            config_paths,
            name,
            loaded: None,
        }
    }

    /// The account, loaded the first time it is asked; a failure to load
    /// it is given back each time, nothing kept.
    pub fn load(&mut self) -> Result<&LoadedAccount> {
        match self.loaded.take() {
            Some(loaded) => Ok(self.loaded.insert(loaded)),
            None => {
                let loaded = LoadedAccount::load(self.config_paths, self.name)?;
                Ok(self.loaded.insert(loaded))
            }
        }
    }
}

/// An account as loaded from the configuration.
pub struct LoadedAccount {
    /// The account's name.
    pub name: String,
    /// The account's block, its `tls` and `proxy` tables handed to its
    /// backends.
    pub config: AccountConfig,
    /// The merged settings, the global ones under the account's, naming
    /// no account.
    pub settings: Account,
}

impl LoadedAccount {
    /// Loads the account `name` of the configuration at `config_paths`,
    /// the default one when `None`.
    pub fn load(config_paths: &[PathBuf], name: Option<&str>) -> Result<Self> {
        let (config, name, account_config) = resolve_account(config_paths, name)?;
        Ok(Self::new(config, name, account_config))
    }

    /// The account `name` of `config`, its block `account_config`.
    pub fn new(config: Config, name: String, account_config: AccountConfig) -> Self {
        let settings = Account::from(config).merge(Account::from(account_config.clone()));

        Self {
            name,
            config: account_config,
            settings,
        }
    }

    /// The merged settings, named after the account.
    pub fn account(&self) -> Account {
        Account {
            name: Some(self.name.clone()),
            ..self.settings.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use crate::session::*;

    #[test]
    fn an_account_loads_once_and_a_failed_load_keeps_nothing() {
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.toml");
        let config_paths = [config_path.clone()];
        let mut source = AccountSource::new(&config_paths, None);

        assert!(source.load().is_err());

        fs::write(&config_path, "[accounts.a]\ndefault = true\n").unwrap();
        assert_eq!(source.load().unwrap().name, "a");

        fs::write(&config_path, "[accounts.b]\ndefault = true\n").unwrap();
        let loaded = source.load().unwrap();
        assert_eq!(loaded.name, "a");
        assert_eq!(loaded.account().name.as_deref(), Some("a"));
    }

    /// A block that does not translate fails each command reaching it, a
    /// failed one having the client built again.
    #[cfg(feature = "imap")]
    #[test]
    fn a_wrong_block_fails_every_raw_command_reaching_it() {
        let dir = TempDir::new().unwrap();
        let config_paths = [dir.path().join("config.toml")];
        let config = "[accounts.a]\ndefault = true\nimap.server = \"nope://host\"\n";
        fs::write(&config_paths[0], config).unwrap();
        let mut session = Session::new(&config_paths, None, None);

        let mut run = || session.raw(BackendKind::Imap, |_| Ok(()));
        let first = run().unwrap_err().to_string();
        assert!(first.contains("nope"), "{first}");
        assert_eq!(run().unwrap_err().to_string(), first);
    }

    /// Runs `line` in `session` as the REPL and the MCP server do.
    #[cfg(feature = "maildir")]
    fn run(session: &mut Session, line: &str) -> Result<()> {
        use clap::Parser;
        use pimalaya_cli::printer::CapturePrinter;

        use crate::cli::Cli;

        let cli = Cli::try_parse_from(["himalaya"].into_iter().chain(line.split(' '))).unwrap();
        cli.cmd
            .unwrap()
            .execute(&mut CapturePrinter::default(), session)
    }

    /// Writes a configuration whose one account keeps its Maildir at
    /// `root` of `dir`.
    #[cfg(feature = "maildir")]
    fn write(dir: &TempDir, root: &str) {
        let root = dir.path().join(root);
        let root = root.display();
        let config = format!("[accounts.a]\ndefault = true\nmaildir.root = \"{root}\"\n");
        fs::write(dir.path().join("config.toml"), config).unwrap();
    }

    /// Runs `line` over a Maildir root that is not one, corrects the
    /// configuration as a script would a password, then runs it again.
    #[cfg(feature = "maildir")]
    fn run_corrected(line: &str) -> Result<()> {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("right/cur")).unwrap();
        let config_paths = [dir.path().join("config.toml")];
        let mut session = Session::new(&config_paths, None, None);

        write(&dir, "wrong");
        assert!(run(&mut session, line).is_err());
        write(&dir, "right");
        run(&mut session, line)
    }

    #[cfg(feature = "maildir")]
    #[test]
    fn a_unified_command_reads_a_corrected_configuration() {
        run_corrected("mailbox list").unwrap();
    }

    #[cfg(feature = "maildir")]
    #[test]
    fn a_raw_command_reads_a_corrected_configuration() {
        run_corrected("maildir list").unwrap();
    }

    /// A command refused before it ran forgets the account too, and drops
    /// no client.
    #[cfg(feature = "maildir")]
    #[test]
    fn a_refusal_forgets_the_account_and_keeps_the_clients() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("right/cur")).unwrap();
        let config_paths = [dir.path().join("config.toml")];
        let mut session = Session::new(&config_paths, None, None);
        write(&dir, "right");
        run(&mut session, "maildir list").unwrap();

        assert!(run(&mut session, "vacation get").is_err());
        assert!(session.raw.is_some());

        let config = fs::read_to_string(&config_paths[0]).unwrap();
        fs::write(&config_paths[0], config.replace("accounts.a", "accounts.b")).unwrap();
        assert_eq!(session.account().unwrap().name, "b");
    }

    /// A failure drops the client it ran on, the raw one whole, and leaves
    /// the other alone.
    #[cfg(feature = "maildir")]
    #[test]
    fn a_failure_drops_the_client_it_ran_on() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("right/cur")).unwrap();
        let config_paths = [dir.path().join("config.toml")];
        let mut session = Session::new(&config_paths, None, None);
        write(&dir, "right");

        run(&mut session, "mailbox list").unwrap();
        run(&mut session, "maildir list").unwrap();
        assert!(run(&mut session, "maildir delete --maildir nope").is_err());
        assert!(session.raw.is_none());
        assert!(session.unified.is_some());

        run(&mut session, "maildir list").unwrap();
        assert!(run(&mut session, "envelope list -m nope").is_err());
        assert!(session.raw.is_some());
        assert!(session.unified.is_none());
    }

    /// The raw client a failed unified command left on the configuration
    /// before reads the corrected one after a failure of its own.
    #[cfg(feature = "maildir")]
    #[test]
    fn a_kept_raw_client_reads_a_corrected_configuration_once_it_fails() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("before/cur")).unwrap();
        fs::create_dir_all(dir.path().join("right/cur")).unwrap();
        let config_paths = [dir.path().join("config.toml")];
        let mut session = Session::new(&config_paths, None, None);
        write(&dir, "before");
        run(&mut session, "maildir list").unwrap();
        assert!(run(&mut session, "envelope list -m nope").is_err());

        write(&dir, "right");
        fs::remove_dir_all(dir.path().join("before")).unwrap();
        let err = run(&mut session, "maildir list").unwrap_err().to_string();
        assert!(err.contains("before"), "{err}");
        run(&mut session, "maildir list").unwrap();
    }
}
