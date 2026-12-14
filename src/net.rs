//! # Network
//!
//! The network settings of a client's [`App`](crate::app::App): one
//! profile per backend it connects, each projected from the backend's
//! `tls` and `proxy` tables by pimalaya-config, under the one deadline
//! cairn/spec/backends.md asks.
//!
//! The storage or protocol backend of a client connects with the default
//! profile, which io-imap and io-http always ask; SMTP connects with
//! [`SMTP`], so that a send runs on the App of an IMAP session.

use std::{fs::File, path::Path, time::Duration};

use anyhow::{Context, Result};
use io_net::connect::NetProfile;
use io_net_std::view::NetView;
use pimalaya_config::{
    net::{
        ProxyConfig, TlsConfig,
        view::{ProxyConfigError, profile_view},
    },
    secret::SecretResolver,
};

/// How long a read, a connect, a TLS handshake or a write waits for the
/// server: one minute, each socket operation its own budget.
pub const NET_TIMEOUT: Duration = Duration::from_secs(60);

/// The profile SMTP connects with.
pub const SMTP: NetProfile = NetProfile(1);

/// The settings of a backend's profile: its TLS and proxy tables.
#[derive(Clone, Copy)]
pub struct NetBackend<'c> {
    /// The profile it connects with.
    pub profile: NetProfile,
    /// Its `tls` table, the account's inherited.
    pub tls: &'c TlsConfig,
    /// Its `proxy` table, the account's inherited, `None` reading the
    /// environment's at each connection.
    pub proxy: Option<&'c ProxyConfig>,
}

/// The network settings of `backends`, every socket operation waiting
/// [`NET_TIMEOUT`] at most, a proxy password taken from `secrets`.
///
/// A certificate or key file that cannot be read is refused, its path
/// named, before any connection.
pub fn view<'c>(
    backends: impl IntoIterator<Item = NetBackend<'c>>,
    secrets: &SecretResolver,
) -> Result<NetView> {
    view_with(backends, secrets, NET_TIMEOUT)
}

/// The network settings of `backends` as [`view`] builds them, every
/// socket operation waiting `timeout` at most.
pub fn view_with<'c>(
    backends: impl IntoIterator<Item = NetBackend<'c>>,
    secrets: &SecretResolver,
    timeout: Duration,
) -> Result<NetView> {
    let mut view = NetView {
        connect_timeout: Some(timeout),
        read_timeout: Some(timeout),
        write_timeout: Some(timeout),
        ..NetView::default()
    };

    for backend in backends {
        if let Some(cert) = &backend.tls.cert {
            readable(cert, "TLS certificate")?;
        }

        if let Some(client) = &backend.tls.client {
            readable(&client.cert, "TLS client certificate")?;
            readable(&client.key, "TLS client key")?;
        }

        let profile = profile_view(backend.tls, backend.proxy, secrets).map_err(proxy_error)?;
        view.profiles.insert(backend.profile, profile);
    }

    Ok(view)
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
    use pimalaya_config::{
        net::{ProxyConfig, TlsConfig},
        secret::SecretResolver,
    };

    use crate::net::{NET_TIMEOUT, NetBackend, view};

    /// Every socket operation of a client waits [`NET_TIMEOUT`] at most:
    /// its connect, its TLS handshake and each read and write.
    #[test]
    fn a_view_bounds_each_socket_operation_by_the_timeout() {
        let tls = TlsConfig::default();
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &tls,
            proxy: None,
        };

        let view = view([backend], &SecretResolver::new()).unwrap();

        assert_eq!(view.connect_timeout, Some(NET_TIMEOUT));
        assert_eq!(view.read_timeout, Some(NET_TIMEOUT));
        assert_eq!(view.write_timeout, Some(NET_TIMEOUT));
        assert!(view.profiles.contains_key(&NetProfile::default()));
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
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &tls,
            proxy: Some(&proxy),
        };

        let err = view([backend], &SecretResolver::new()).unwrap_err();
        let shown = err.to_string();

        assert!(
            shown.starts_with("Proxy url https://proxy.example.com:3128 "),
            "{shown}"
        );
        assert!(shown.contains("`http://`"), "{shown}");
    }
}
