//! # Account capability
//!
//! The `account capability` command, listing what the account serves of
//! the unified API, which backend serves each capability and how well.

use std::path::PathBuf;

use anyhow::Result;
#[cfg(feature = "pimdir")]
use anyhow::anyhow;
use clap::Parser;
#[cfg(feature = "pimdir")]
use io_pim::capability::{PimCapability, PimDomain};
use io_pim_backends::BackendKind;
#[cfg(feature = "pimdir")]
use io_pimdir::client::pim::PimdirPimSession;
#[cfg(feature = "pimdir")]
use pimalaya_cli::capability::CapabilityLevel;
use pimalaya_cli::{
    capability::{AccountCapability, AccountCapabilityOutput},
    printer::Printer,
};

use crate::{
    cli::resolve_account,
    unified::capability::{self, StoreSupport},
};
#[cfg(feature = "pimdir")]
use crate::{
    config::{pim::pimdir_config, pimdir::PimdirConfig},
    error::pimdir::pimdir_failure,
};

/// List what the account serves of the unified API.
///
/// One row per capability: the backend running it, the level it is
/// served at (`full`, `partial`, `server` when the server decides once
/// connected, `none`) and what the level leaves out. Read from the
/// account's configuration and the capability tables, nothing connecting;
/// on a pimdir account the writes are read from what the store's sources
/// declare. `--backend` shows the account under that filter.
#[derive(Debug, Parser)]
pub struct AccountCapabilityCommand;

impl AccountCapabilityCommand {
    /// Finds the backend running each capability for the account and
    /// lists them.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        config_paths: &[PathBuf],
        account_name: Option<&str>,
        backend: Option<BackendKind>,
    ) -> Result<()> {
        let (_, name, account_config) = resolve_account(config_paths, account_name)?;
        let routing = capability::routing(&account_config, backend);

        let rows = capability::all().into_iter().map(|capability| {
            let (backends, support) = capability::serving(&routing, capability);
            (capability, backends, support)
        });
        let rows = Vec::from_iter(rows);

        #[cfg(feature = "pimdir")]
        let runs = |row: &(_, Vec<_>, _)| row.1.first() == Some(&BackendKind::Pimdir);
        #[cfg(feature = "pimdir")]
        let holds = rows
            .iter()
            .any(|row| row.0 == PimCapability::MailboxList && runs(row));

        #[cfg(feature = "pimdir")]
        let pimdir = match account_config.pimdir {
            Some(config) if rows.iter().any(runs) => match open(&config) {
                Err(err) if holds => return Err(err),
                store => Some(store),
            },
            _ => None,
        };

        let mut capabilities = Vec::new();

        for (capability, backends, support) in rows {
            #[cfg_attr(not(feature = "pimdir"), allow(unused_mut))]
            let mut support = StoreSupport::from(support);

            #[cfg(feature = "pimdir")]
            if let (Some(BackendKind::Pimdir), Some(store)) = (backends.first(), &pimdir) {
                let declared = match store {
                    Ok(session) => session.store_support(capability).map_err(pimdir_failure),
                    Err(err) => Err(anyhow!("{err}")),
                };
                support = match declared {
                    Ok(declared) => declared.map_or(support, StoreSupport::from),
                    Err(err) if holds => return Err(err),
                    Err(err) => StoreSupport {
                        level: CapabilityLevel::None,
                        detail: Some(err.to_string()),
                    },
                };
            }

            capabilities.push(AccountCapability {
                name: capability.to_string(),
                backends: Vec::from_iter(backends.iter().map(ToString::to_string)),
                level: support.level,
                detail: support.detail,
            });
        }

        printer.out(AccountCapabilityOutput {
            account: name,
            capabilities,
        })
    }
}

/// The store of `config`, its mail account found.
#[cfg(feature = "pimdir")]
fn open(config: &PimdirConfig) -> Result<PimdirPimSession> {
    let session = PimdirPimSession::open(&pimdir_config(config)).map_err(pimdir_failure)?;
    session.account(PimDomain::Mail).map_err(pimdir_failure)?;
    Ok(session)
}
