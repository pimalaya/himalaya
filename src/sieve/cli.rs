//! # ManageSieve command
//!
//! The `sieve` command, dispatching onto its subcommands over the session
//! the binding keeps.

use anyhow::Result;
use clap::Subcommand;
use io_managesieve::client::ManagesieveSession;
use pimalaya_cli::printer::Printer;

use crate::{
    app::App,
    client::{Client, endpoint, opened},
    sieve::{
        activate::SieveScriptActivateCommand, capability::SieveCapabilityListCommand,
        check::SieveScriptCheckCommand, deactivate::SieveScriptDeactivateCommand,
        delete::SieveScriptDeleteCommand, get::SieveScriptGetCommand, list::SieveScriptListCommand,
        output, put::SieveScriptPutCommand, raw::SieveRawCommand, rename::SieveScriptRenameCommand,
    },
};

/// ManageSieve-specific API.
///
/// Gives access to the raw ManageSieve API, always against the account's
/// `[sieve]` block whatever `--backend` says.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum SieveCommand {
    /// Query server capabilities.
    #[command(alias = "capabilities")]
    Capability(SieveCapabilityListCommand),
    /// List installed scripts.
    List(SieveScriptListCommand),
    /// Download one script.
    Get(SieveScriptGetCommand),
    /// Validate capacity and upload one script.
    Put(SieveScriptPutCommand),
    /// Validate a script without storing it.
    Check(SieveScriptCheckCommand),
    /// Rename one script.
    Rename(SieveScriptRenameCommand),
    /// Delete one script.
    Delete(SieveScriptDeleteCommand),
    /// Activate one script.
    Activate(SieveScriptActivateCommand),
    /// Disable the active script.
    Deactivate(SieveScriptDeactivateCommand),
    /// Send one raw command line.
    Raw(SieveRawCommand),
}

/// The ManageSieve session a subcommand speaks on: the binding's, and the
/// App it runs on.
pub struct SieveRaw<'a> {
    /// The catalogue the session runs on.
    pub app: &'a mut App<'static>,
    /// The session the binding opened.
    pub session: &'a mut ManagesieveSession,
}

impl SieveCommand {
    /// Runs the subcommand on the session the binding keeps.
    pub fn execute(self, printer: &mut impl Printer, client: &mut Client) -> Result<()> {
        let session = opened(endpoint!(client, Sieve)?)?;
        let (account, app) = (&mut client.account, &mut client.app);
        let client = &mut SieveRaw { app, session };

        let result = match self {
            Self::Capability(cmd) => cmd.execute(printer, account, client),
            Self::List(cmd) => cmd.execute(printer, account, client),
            Self::Get(cmd) => cmd.execute(printer, client),
            Self::Put(cmd) => cmd.execute(printer, client),
            Self::Check(cmd) => cmd.execute(printer, client),
            Self::Rename(cmd) => cmd.execute(printer, client),
            Self::Delete(cmd) => cmd.execute(printer, client),
            Self::Activate(cmd) => cmd.execute(printer, client),
            Self::Deactivate(cmd) => cmd.execute(printer, client),
            Self::Raw(cmd) => cmd.execute(printer, client),
        };

        output::print(printer, result)
    }
}
