//! # Vacation command
//!
//! The `vacation` command, reading or changing the auto-reply on the
//! backend keeping it.

use anyhow::Result;
use clap::Subcommand;
use io_pim::capability::PimCapability;
use pimalaya_cli::printer::Printer;

use crate::{
    session::Session,
    unified::{
        capability,
        vacation::{get::VacationGetCommand, set::VacationSetCommand},
    },
};

/// Manage the auto-reply using the unified API.
///
/// The auto-reply answers incoming mail while it is on, within its window
/// when it has one. It is a feature of the account rather than of a
/// mailbox, so it is read from the first configured backend keeping one,
/// whatever backend stores the mail.
#[derive(Debug, Subcommand)]
pub enum VacationCommand {
    #[command(after_long_help = capability::help("vacation", "get"))]
    Get(VacationGetCommand),
    #[command(after_long_help = capability::help("vacation", "set"))]
    Set(VacationSetCommand),
}

impl VacationCommand {
    /// Reads the auto-reply, or changes it then reads it, over the first
    /// configured backend `--backend` allows that keeps one.
    ///
    /// Refused before anything opens, then run on the client of the
    /// unified commands.
    #[cfg_attr(not(any(feature = "jmap", feature = "gmail")), allow(unused_variables))]
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let backend = session.backend;
        let loaded = session.account()?;
        let name = loaded.name.clone();
        let routing = capability::routing(&loaded.config, backend);
        let route = [PimCapability::Vacation];
        capability::require(&name, backend, &routing, &route)?;

        match capability::serving(&routing, PimCapability::Vacation)
            .0
            .first()
        {
            #[cfg(feature = "jmap")]
            Some(io_pim_backends::BackendKind::Jmap) => self.run(printer, session),
            #[cfg(feature = "gmail")]
            Some(io_pim_backends::BackendKind::Gmail) => self.run(printer, session),
            _ => Err(capability::missing(format!(
                "Account `{name}` cannot `vacation`: this build keeps no client for it"
            ))),
        }
    }

    /// Prints the auto-reply read, or changed with the patch of a `set`
    /// then read.
    #[cfg(any(feature = "jmap", feature = "gmail"))]
    fn run(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        use io_pim::{
            mail::vacation::{PimVacationGetParams, PimVacationSetParams},
            run::PimRun,
        };

        use crate::unified::{
            run::unified,
            vacation::{get::VacationGetOutput, set::VacationSetOutput},
        };

        let route = [PimCapability::Vacation];
        unified(session, &route, false, |opened| match self {
            Self::Get(_) => {
                let params = PimVacationGetParams;
                let vacation =
                    opened.run(&route, |app, backends| app.vacation_get(backends, &params))?;
                let vacation = vacation.into();
                printer.out(VacationGetOutput { vacation })
            }
            Self::Set(cmd) => {
                let patch = cmd.patch();
                let params = PimVacationSetParams { patch: &patch };
                let vacation =
                    opened.run(&route, |app, backends| app.vacation_set(backends, &params))?;
                let vacation = vacation.into();
                printer.out(VacationSetOutput { vacation })
            }
        })
    }
}
