//! # Client
//!
//! An account opened for commands ([`Client`]): its settings, its backends
//! ([`AccountBackends`]) and the App they run on.
//!
//! A session keeps two of them (`crate::session`), one for the unified
//! commands, one for the raw ones. A backend connects the first time a
//! command reaches it: its network profile is registered and the error of
//! its block raised then ([`Client::ready`]).
//!
//! The unified commands route by capability (`crate::unified::run`); a raw
//! command names its backend, whose session [`Client::open`] opens and
//! [`endpoint!`] gives.

use anyhow::{Result, anyhow};
use io_free::run::Run;
#[cfg(feature = "pimdir")]
use io_pim::capability::PimDomain;
use io_pim::{
    endpoint::{PimEndpoint, PimEndpointSessionLocal, PimMemo},
    run::PimRun,
    session::PimBackend,
};
use io_pim_backends::{Backend, BackendKind};

#[cfg(feature = "pimdir")]
use crate::error::pimdir::pimdir_failure;
use crate::{
    account::Account,
    app::App,
    config::pim::{AccountBackends, logins},
    error::pim::report,
    session::LoadedAccount,
};

/// The endpoint of the `$kind` backend of the client `$client`, an error
/// when the account has no such block.
macro_rules! endpoint {
    ($client:expr, $kind:ident) => {{
        let kind = ::io_pim_backends::BackendKind::$kind;
        match $client.backends.pim.get_mut(kind.name()) {
            Some(::io_pim_backends::Backend::$kind(endpoint)) => Ok(endpoint),
            _ => Err($crate::client::missing($client.account.name(), kind)),
        }
    }};
}
pub(crate) use endpoint;

/// The error of an account with no block for `kind`.
pub fn missing(name: &str, kind: BackendKind) -> anyhow::Error {
    let kind = match kind {
        BackendKind::Imap => "IMAP",
        BackendKind::Jmap => "JMAP",
        BackendKind::Gmail => "Gmail",
        BackendKind::Msgraph => "Microsoft Graph",
        BackendKind::Maildir => "Maildir",
        BackendKind::Mbox => "Mbox",
        BackendKind::Pimdir => "pimdir",
        BackendKind::Smtp => "SMTP",
        BackendKind::Sieve => "Sieve",
        other => other.name(),
    };
    anyhow!("{kind} config is missing for account `{name}`")
}

/// The session `endpoint` keeps, once [`Client::open`] opened it.
pub fn opened<C: PimBackend>(endpoint: &mut PimEndpoint<C>) -> Result<&mut C::Session> {
    let session = endpoint.session_mut();
    session.ok_or_else(|| anyhow!("The session is not open"))
}

/// An account opened for commands: its settings, and its backends with
/// the App they run on.
pub struct Client {
    /// The merged settings of the account.
    pub account: Account,
    /// The `--backend` filter its backends were built under.
    pub filter: Option<BackendKind>,
    /// The App the backends run on.
    pub app: App<'static>,
    /// The backends, in v3's order.
    pub backends: AccountBackends,
}

impl Client {
    /// The client of the account `loaded`, its backends those `filter`
    /// allows, nothing opened yet.
    pub fn new(loaded: &LoadedAccount, filter: Option<BackendKind>) -> Self {
        #[cfg(network)]
        let app = App::open(crate::config::net::base());
        #[cfg(not(network))]
        let app = App::local();

        Self {
            account: Account {
                logins: logins(&loaded.config),
                ..loaded.account()
            },
            filter,
            app,
            backends: AccountBackends::of(&loaded.config, filter),
        }
    }

    /// Runs `run` on the client lent `memo`, the session's secrets, which
    /// it gives back after, the secrets it resolved kept there.
    pub fn lent<T>(&mut self, memo: &mut PimMemo, run: impl FnOnce(&mut Self) -> T) -> T {
        core::mem::swap(self.backends.pim.memo_mut(), memo);
        let ran = run(self);
        core::mem::swap(self.backends.pim.memo_mut(), memo);
        ran
    }

    /// Readies the backend under `id`: the error of its block raised, its
    /// network profile added to the App, each once.
    pub fn ready(&mut self, id: &str) -> Result<()> {
        let broken = &mut self.backends.broken;
        if let Some(i) = broken.iter().position(|(known, _)| *known == id) {
            return Err(broken.swap_remove(i).1);
        }

        #[cfg(network)]
        if let Some(i) = self.backends.net.iter().position(|(known, _)| *known == id) {
            let (_, tables) = &self.backends.net[i];
            let (tls, proxy) = (&tables.tls, tables.proxy.as_ref());
            let memo = self.backends.pim.memo_mut();
            crate::config::net::endpoint_add(&mut self.app, tables.profile, tls, proxy, memo)?;
            self.backends.net.swap_remove(i);
        }

        Ok(())
    }

    /// Opens the session of the `kind` backend unless it is, an error when
    /// the account has no such block.
    ///
    /// A pimdir store holding mail of several accounts, none named, is
    /// refused here, whatever the command would read of it.
    pub fn open(&mut self, kind: BackendKind) -> Result<()> {
        if self.backends.pim.get(kind.name()).is_none() {
            return Err(missing(self.account.name(), kind));
        }

        self.ready(kind.name())?;

        let mut memo = core::mem::take(self.backends.pim.memo_mut());
        let backend = self.backends.pim.get_mut(kind.name());
        let result = backend.map_or(Ok(()), |backend: &mut Backend| {
            self.app
                .run(|io| PimEndpointSessionLocal::open(backend, io, &mut memo))
        });
        *self.backends.pim.memo_mut() = memo;

        result.map_err(report)?;

        #[cfg(feature = "pimdir")]
        if kind == BackendKind::Pimdir {
            let pimdir = opened(endpoint!(self, Pimdir)?)?;
            pimdir.account(PimDomain::Mail).map_err(pimdir_failure)?;
        }

        Ok(())
    }

    /// Keeps the sessions alive for an idle caller.
    pub fn keep(&mut self) -> Result<()> {
        self.app.keep(&mut self.backends.pim).map_err(report)
    }

    /// Closes the sessions, politely, a failure logged.
    pub fn close(&mut self) {
        if let Err(err) = self.app.close(&mut self.backends.pim) {
            log::debug!(
                "cannot close a session of account `{}`: {err}",
                self.account.name()
            );
        }
    }
}
