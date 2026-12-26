//! # ManageSieve delete
//!
//! The `sieve delete` command, RFC 5804 `DELETESCRIPT`.

use anyhow::Result;
use clap::Parser;
use io_managesieve::client::ManagesieveRun;
use pimalaya_cli::printer::Printer;

use crate::{sieve::cli::SieveRaw, utils::id::IdReceipt};

/// Delete one server-side Sieve script.
///
/// A server refuses to delete the active script, so deactivate it
/// first.
#[derive(Debug, Parser)]
pub struct SieveScriptDeleteCommand {
    /// The script name.
    #[arg(value_name = "NAME")]
    pub name: String,
}

impl SieveScriptDeleteCommand {
    /// Deletes the named script.
    pub fn execute(self, printer: &mut impl Printer, client: &mut SieveRaw) -> Result<()> {
        client
            .app
            .managesieve_script_delete(client.session, &self.name)?;

        printer.out(IdReceipt {
            id: self.name,
            done: "Sieve script successfully deleted",
        })
    }
}
