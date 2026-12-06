//! # Proxy
//!
//! Turns the `[*.proxy]` configuration into the runtime [`Proxy`] the
//! network backends connect through.

use std::ops::RangeInclusive;

use anyhow::{Result, bail};
use pimalaya_config::secret::SecretResolver;
use pimalaya_stream::proxy::{Proxy, ProxyAuth};
use secrecy::{ExposeSecret, SecretString};

use crate::config::proxy::ProxyConfig;

/// The length range of a SOCKS5 username and password, in octets (RFC
/// 1929 section 2).
const SOCKS5_CREDENTIAL_LEN: RangeInclusive<usize> = 1..=255;

impl ProxyConfig {
    /// Resolves an optional configuration, an absent one reading the
    /// environment at connect time.
    pub fn resolve(config: Option<Self>, resolver: &mut SecretResolver) -> Result<Proxy> {
        match config {
            Some(config) => config.try_into_proxy(resolver),
            None => Ok(Proxy::System),
        }
    }

    /// Resolves the configuration into a runtime [`Proxy`], the password
    /// going through `resolver`.
    ///
    /// Credentials that could never authenticate are refused, unshown, as
    /// the URL's are: SOCKS5 ones outside 1 to 255 octets (a missing
    /// password included), an HTTP username holding a colon.
    pub fn try_into_proxy(self, resolver: &mut SecretResolver) -> Result<Proxy> {
        let mut proxy = Proxy::from_url(&self.url)?;

        let auth = match (self.username, self.password) {
            (None, None) => return Ok(proxy),
            (None, Some(_)) => bail!("Proxy password requires a username"),
            (Some(user), pass) => ProxyAuth {
                user,
                pass: match pass {
                    Some(pass) => resolver.resolve(pass)?,
                    None => SecretString::default(),
                },
            },
        };

        match &mut proxy {
            Proxy::Socks5 { auth: slot, .. } => {
                if !SOCKS5_CREDENTIAL_LEN.contains(&auth.user.len()) {
                    bail!("SOCKS5 proxy username must hold 1 to 255 octets");
                }
                if !SOCKS5_CREDENTIAL_LEN.contains(&auth.pass.expose_secret().len()) {
                    bail!("SOCKS5 proxy password must hold 1 to 255 octets");
                }
                *slot = Some(auth);
            }
            Proxy::Http { auth: slot, .. } => {
                if auth.user.contains(':') {
                    bail!(
                        "HTTP proxy username holds a colon, which Basic authentication \
                         cannot carry"
                    );
                }
                *slot = Some(auth);
            }
            Proxy::None | Proxy::System => {}
        }

        Ok(proxy)
    }
}

#[cfg(test)]
mod tests {
    use pimalaya_config::secret::{Secret, SecretResolver};
    use pimalaya_stream::proxy::Proxy;
    use secrecy::{ExposeSecret, SecretString};

    use crate::config::proxy::ProxyConfig;

    /// The proxy `url` resolves to with `username` and `password`.
    fn resolve(url: &str, username: Option<&str>, password: Option<&str>) -> anyhow::Result<Proxy> {
        let config = ProxyConfig {
            url: url.to_owned(),
            username: username.map(str::to_owned),
            password: password.map(|pass| Secret::Raw(SecretString::from(pass))),
        };

        config.try_into_proxy(&mut SecretResolver::new())
    }

    /// An `https` proxy is refused: Himalaya speaks no TLS to a proxy, and
    /// its credentials would go in clear.
    #[test]
    fn an_https_proxy_is_refused() {
        let err = resolve("https://proxy.example.com:3128", None, None).unwrap_err();
        assert!(format!("{err:#}").contains("http://"), "{err:#}");
    }

    /// The configured credentials override the URL's and are refused as
    /// the URL's would be when they could never authenticate, never shown.
    #[test]
    fn credentials_that_could_never_authenticate_are_refused_unshown() {
        let socks = "socks5h://proxy.example.com";
        let long = "x".repeat(256);

        for (url, user, pass) in [
            (socks, "alice", None),
            (socks, "", Some("hunter2")),
            (socks, "alice", Some(long.as_str())),
            ("http://proxy.example.com", "al:ice", Some("hunter2")),
        ] {
            let err = resolve(url, Some(user), pass).unwrap_err();
            let err = format!("{err:#}");
            assert!(!err.contains("hunter2") && !err.contains("al:ice"), "{err}");
        }

        let Proxy::Socks5 { auth, .. } = resolve(socks, Some("alice"), Some("s3")).unwrap() else {
            panic!("a socks5h URL is a SOCKS5 proxy");
        };
        let auth = auth.expect("the configured credentials");
        assert_eq!(
            (auth.user.as_str(), auth.pass.expose_secret()),
            ("alice", "s3")
        );

        let http = resolve("http://proxy.example.com", Some("alice"), None).unwrap();
        assert!(matches!(http, Proxy::Http { auth: Some(_), .. }));
    }
}
