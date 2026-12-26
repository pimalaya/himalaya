//! # ManageSieve client
//!
//! The `[sieve]` block as io-managesieve's binding
//! ([`ManagesievePimConfig`]), whose session every `sieve` subcommand runs
//! on.
//!
//! The library opens the whole session, so this layer only turns the block
//! into the binding. ManageSieve has no tags: once a command fails
//! mid-response, io-managesieve refuses every later one on the session, so
//! a late reply never answers the next one.

use anyhow::{Result, anyhow};
use io_managesieve::{
    pim::ManagesievePimConfig,
    session::{ManagesieveSessionOpenOptions, ManagesieveSessionTransport},
};
use pimalaya_config::secret::Secret;
use url::Url;

use crate::{config::sieve::SieveConfig, utils::url::parse_server};

/// The binding of a `sieve` block and its SASL secret, none over a unix
/// socket.
///
/// A bare `sieve://` server upgrades with STARTTLS unless the block says
/// otherwise; the session offers the block's ALPN protocols, none when the
/// list is empty.
pub fn sieve_config(config: &SieveConfig) -> Result<(ManagesievePimConfig, Option<Secret>)> {
    let server = parse_sieve_server(&config.server)?;
    let sasl = config.sasl.as_ref().filter(|_| server.scheme() != "unix");

    if sasl.is_some() && server.host_str().is_none() {
        return Err(anyhow!(
            "Cannot derive host from ManageSieve server `{server}`"
        ));
    }

    let (sasl, secret) = match sasl.map(|sasl| sasl.to_pim()) {
        Some((sasl, secret)) => (Some(sasl), secret),
        None => (None, None),
    };

    let config = ManagesievePimConfig {
        transport: ManagesieveSessionTransport::from_url(&server)?,
        session: ManagesieveSessionOpenOptions {
            starttls: config.starttls.unwrap_or(server.scheme() == "sieve"),
            allow_cleartext_auth: config.allow_cleartext_auth,
            alpn: config.alpn.clone(),
            ..Default::default()
        },
        sasl,
    };
    Ok((config, secret))
}

/// Parses a ManageSieve server string into a URL.
///
/// Accepts `sieve`/`sieves://host[:port]`, a `unix:///path` socket, or a
/// bare `host[:port]` defaulting to `sieve://`, not to implicit TLS as IMAP
/// and SMTP do: ManageSieve registers one port and no implicit-TLS twin.
pub fn parse_sieve_server(server: &str) -> Result<Url> {
    parse_server(server, "sieve", &["sieve", "sieves", "unix"])
}

#[cfg(test)]
mod tests {
    use crate::sieve::client::parse_sieve_server;

    #[test]
    fn a_bare_authority_resolves_to_starttls_rather_than_implicit_tls() {
        let url = parse_sieve_server("sieve.example.com").unwrap();
        assert_eq!(url.scheme(), "sieve");
        assert_eq!(url.port(), None);

        let url = parse_sieve_server("sieves://sieve.example.com:4190").unwrap();
        assert_eq!(url.scheme(), "sieves");
        assert_eq!(url.port(), Some(4190));

        let url = parse_sieve_server("unix:///run/sieve.sock").unwrap();
        assert_eq!(url.scheme(), "unix");

        assert!(parse_sieve_server("imaps://sieve.example.com").is_err());
    }
}
