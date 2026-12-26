//! # ManageSieve put
//!
//! The `sieve put` command, RFC 5804 `PUTSCRIPT`.

use anyhow::Result;
use clap::Parser;
use io_managesieve::client::ManagesieveRun;
use pimalaya_cli::printer::Printer;

use crate::sieve::{
    check::{SieveScriptOutput, warning_lines},
    cli::SieveRaw,
    script::SieveScriptArg,
};

/// Validate capacity and upload one server-side Sieve script.
///
/// The server compiles the script, so a failure names the line at fault
/// and a warning is printed next to the success.
#[derive(Debug, Parser)]
pub struct SieveScriptPutCommand {
    /// The script name.
    #[arg(value_name = "NAME")]
    pub name: String,
    #[command(flatten)]
    pub script: SieveScriptArg,
}

impl SieveScriptPutCommand {
    /// Uploads the script under the given name.
    pub fn execute(self, printer: &mut impl Printer, client: &mut SieveRaw) -> Result<()> {
        let script = self.script.read()?;

        client
            .app
            .managesieve_have_space(client.session, &self.name, script.len() as u32)?;

        let warnings = client
            .app
            .managesieve_script_put(client.session, &self.name, &script)?;

        printer.out(SieveScriptOutput {
            name: Some(self.name),
            warnings: warning_lines(warnings),
        })
    }
}
