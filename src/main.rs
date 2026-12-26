//! # Himalaya
//!
//! The `himalaya` binary over the library: parses the command line, runs
//! the command over a fresh session and reports its outcome. The crate's
//! architecture is the library's header (src/lib.rs).

#![forbid(unsafe_code)]

use std::{path::Path, process};

use anyhow::Result;
use clap::CommandFactory;
use himalaya::{
    cli::{self, Cli, Command},
    config::Config,
    error::{code::ErrorCode, report},
    session::Session,
};
use pimalaya_cli::{
    clap::{args::LogFlags, meet_bare_invocation, parse},
    error::{EXIT_FAILURE, ErrorReport},
    log::Logger,
    printer::StdoutPrinter,
    welcome::{is_wanted, shipped_sample},
};
use pimalaya_config::toml::ConfigMissingError;
use simd_cpu::SimdCpu;

fn main() {
    let _ = SimdCpu::install_detected();

    let cli = parse::<Cli>();
    let mut printer = StdoutPrinter::new(&cli.json);

    let session = Session::new(&cli.config.paths, cli.account.name.as_deref(), cli.backend);
    let result = execute(cli.cmd, &cli.log, session, &mut printer).map_err(report::coded);

    if let Err(err) = &result
        && let Some(missing) = err.downcast_ref::<ConfigMissingError>()
        && is_wanted(&printer)
    {
        let sample = shipped_sample("himalaya");
        let path = Path::new(&missing.path);
        let welcome = cli::welcome(path, &cli.config.paths, sample.as_deref());
        eprint!("{welcome}");
        process::exit(EXIT_FAILURE);
    }

    ErrorReport::<ErrorCode>::eval_coded(&mut printer, result);
}

/// Runs the subcommand over a fresh session, or meets a bare `himalaya`.
fn execute(
    cmd: Option<Command>,
    log: &LogFlags,
    mut session: Session,
    printer: &mut StdoutPrinter,
) -> Result<()> {
    Logger::try_init(log)?;

    let Some(cmd) = cmd else {
        let paths = session.source.config_paths;
        let missing = || {
            Config::load(paths)
                .err()
                .filter(|err| err.is::<ConfigMissingError>())
        };
        return meet_bare_invocation(&*printer, Cli::command(), missing);
    };

    let result = cmd.execute_stdout(printer, &mut session);
    session.close();
    result
}
