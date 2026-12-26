//! # Network
//!
//! The network settings of an [`App`]: the deadlines cairn/spec/backends.md
//! asks, and the profile each connection runs with, projected from its
//! block's `tls` and `proxy` tables by pimalaya-config.
//!
//! An App starts from [`base`], holding no profile: each network backend
//! of an account gets a profile number of its own (`crate::config::pim`),
//! added when a command first reaches it ([`endpoint_add`]).
//!
//! A proxy password is resolved as the account secrets are, through
//! io-pim's [`pim_secret_resolve`] and the session's [`PimMemo`], so a
//! command an account secret and a proxy secret share runs once.

use std::{fs::File, path::Path, time::Duration};

use anyhow::{Context, Result};
use io_free::run::Run;
use io_net::connect::NetProfile;
use io_net_std::view::{NetProfileView, NetView};
use io_pim::endpoint::{PimMemo, pim_secret_resolve};
use pimalaya_config::{
    net::{
        ProxyConfig, TlsConfig,
        view::{ProxyConfigError, profile_view},
    },
    secret::{Secret, SecretResolver},
};
use secrecy::SecretString;

use crate::{app::App, error::pim::report};

/// How long a read, a connect, a TLS handshake or a write waits for the
/// server: one minute, each socket operation its own budget.
pub const NET_TIMEOUT: Duration = Duration::from_secs(60);

/// The network settings of an App holding no profile yet, every socket
/// operation waiting [`NET_TIMEOUT`] at most.
pub fn base() -> NetView {
    let mut view = NetView {
        connect_timeout: Some(NET_TIMEOUT),
        read_timeout: Some(NET_TIMEOUT),
        write_timeout: Some(NET_TIMEOUT),
        ..NetView::default()
    };
    view.profiles.clear();
    view
}

/// Adds to `app` the `profile` of an endpoint with the `tls` and `proxy`
/// tables, a profile added before kept.
///
/// The proxy password is read from `memo`, or resolved on `app` and kept
/// there; an unreadable certificate or key file is refused, named.
pub fn endpoint_add(
    app: &mut App<'static>,
    profile: NetProfile,
    tls: &TlsConfig,
    proxy: Option<&ProxyConfig>,
    memo: &mut PimMemo,
) -> Result<()> {
    let password = match proxy.and_then(|proxy| proxy.password.as_ref()) {
        None => None,
        Some(secret) => {
            let resolved = app.run(|io| pim_secret_resolve(io, memo, secret));
            Some(resolved.map_err(report)?)
        }
    };

    let view = endpoint(tls, proxy, password)?;
    if app.modules.net.profile_add(profile, view).is_err() {
        log::debug!("keep the network profile {} added before", profile.0);
    }

    Ok(())
}

/// The profile of an endpoint with the `tls` and `proxy` tables, the
/// proxy's `password` already resolved, its deadlines the App's.
///
/// The password goes as a literal, which pimalaya-config's projection
/// reads off an empty resolver; an unreadable certificate or key file is
/// refused, named, before any connection.
pub fn endpoint(
    tls: &TlsConfig,
    proxy: Option<&ProxyConfig>,
    password: Option<SecretString>,
) -> Result<NetProfileView> {
    if let Some(cert) = &tls.cert {
        readable(cert, "TLS certificate")?;
    }

    if let Some(client) = &tls.client {
        readable(&client.cert, "TLS client certificate")?;
        readable(&client.key, "TLS client key")?;
    }

    let proxy = proxy.map(|proxy| ProxyConfig {
        password: password.map(Secret::Raw),
        ..proxy.clone()
    });

    profile_view(tls, proxy.as_ref(), &SecretResolver::new()).map_err(proxy_error)
}

/// Refuses the `what` file at `path` when it cannot be read, naming it.
fn readable(path: &Path, what: &str) -> Result<()> {
    File::open(path)
        .map(|_| ())
        .with_context(|| format!("Cannot read {what} `{}`", path.display()))
}

/// The error of a `proxy` table that cannot be projected: a refused URL
/// reads as the URL's own error, its causes after it.
fn proxy_error(err: ProxyConfigError) -> anyhow::Error {
    match err {
        ProxyConfigError::Url(err) => anyhow::Error::new(err),
        err => anyhow::Error::new(err),
    }
}

#[cfg(test)]
mod tests {
    use io_net::connect::NetProfile;
    use io_pim::endpoint::PimMemo;
    use pimalaya_config::{
        command::CommandConfig,
        net::{ProxyConfig, TlsConfig},
        secret::Secret,
    };
    use secrecy::{ExposeSecret, SecretString};

    use crate::{
        app::App,
        config::net::{NET_TIMEOUT, base, endpoint, endpoint_add},
    };

    /// Every socket operation of a client waits [`NET_TIMEOUT`] at most:
    /// its connect, its TLS handshake and each read and write.
    #[test]
    fn a_view_bounds_each_socket_operation_by_the_timeout() {
        let view = base();

        assert_eq!(view.connect_timeout, Some(NET_TIMEOUT));
        assert_eq!(view.read_timeout, Some(NET_TIMEOUT));
        assert_eq!(view.write_timeout, Some(NET_TIMEOUT));
        assert!(view.profiles.is_empty());
    }

    /// A refused proxy URL is the error itself, as Himalaya always showed
    /// it, rather than a generic message with the URL's error as source.
    #[test]
    fn a_refused_proxy_url_reads_as_its_own_error() {
        let tls = TlsConfig::default();
        let proxy = ProxyConfig {
            url: String::from("https://proxy.example.com:3128"),
            username: None,
            password: None,
        };

        let err = endpoint(&tls, Some(&proxy), None).unwrap_err();
        let shown = err.to_string();

        assert!(
            shown.starts_with("Proxy url https://proxy.example.com:3128 "),
            "{shown}"
        );
        assert!(shown.contains("`http://`"), "{shown}");
    }

    /// A proxy password command already in the memo, which an account
    /// secret put there, is read from it rather than run again.
    #[test]
    fn a_proxy_password_comes_from_the_memo() {
        let command = CommandConfig::Shell(String::from("false"));
        let mut memo = PimMemo::new();
        memo.insert(command.clone(), SecretString::from("pass"));

        let tls = TlsConfig::default();
        let proxy = ProxyConfig {
            url: String::from("socks5h://proxy.example.com"),
            username: Some(String::from("user")),
            password: Some(Secret::Command(command.clone())),
        };

        let mut app = App::open(base());
        endpoint_add(
            &mut app,
            NetProfile::default(),
            &tls,
            Some(&proxy),
            &mut memo,
        )
        .unwrap();
        assert_eq!(memo[&command].expose_secret(), "pass");
    }
}
