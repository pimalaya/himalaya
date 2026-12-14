//! # ManageSieve client
//!
//! The ManageSieve session every `sieve` subcommand receives: the [`App`]
//! it runs on and io-managesieve's [`ManagesieveSession`] handle into it.
//!
//! The library opens the whole session, so this layer only turns the
//! `[sieve]` block into its arguments. ManageSieve has no tags: once a
//! command fails mid-response, io-managesieve refuses every later one on
//! the session, so a late reply never answers the next one.

use anyhow::{Result, anyhow};
use io_free::buffer::ReadBuffers;
use io_managesieve::{
    client::{ManagesieveRun, ManagesieveSession},
    send::MAX_RESPONSE,
    session::{ManagesieveSessionOpenOptions, ManagesieveSessionTransport, default_port},
};
use io_net::connect::NetProfile;
use io_net_std::view::NetView;
use io_sasl::mechanism::Sasl;
use pimalaya_config::secret::{Secret, SecretResolver};
use url::Url;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config, sieve::SieveConfig},
    net::{self, NetBackend},
    secret,
    server::parse_server,
};

/// The size each read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: a response may reach
/// io-managesieve's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * MAX_RESPONSE;

/// A live ManageSieve session for script management.
pub struct SieveClient {
    /// The catalogue the session runs on.
    pub app: App<'static>,
    /// The session, a handle into the catalogue's net module.
    pub session: ManagesieveSession,
}

impl SieveClient {
    /// Resolves the credentials of `config` into `secrets`, so a command
    /// shared with IMAP and SMTP runs once, then opens the session.
    pub fn new(config: SieveConfig, secrets: &mut SecretResolver) -> Result<Self> {
        secret::resolve(secrets, sieve_secrets(&config)?)?;
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &config.tls,
            proxy: config.proxy.as_ref(),
        };
        let view = net::view([backend], secrets)?;
        Self::open(view, config, secrets)
    }

    /// Opens the session with the default profile of `view`,
    /// authenticating with the credentials `secrets` resolved.
    ///
    /// The session offers the block's ALPN protocols, none when the list
    /// is empty.
    pub fn open(view: NetView, config: SieveConfig, secrets: &SecretResolver) -> Result<Self> {
        let server = parse_sieve_server(&config.server)?;
        let sasl: Option<Sasl> = match config.sasl {
            Some(_) if server.scheme() == "unix" => None,
            Some(cfg) => {
                let host = server.host_str().ok_or_else(|| {
                    anyhow!("Cannot derive host from ManageSieve server `{server}`")
                })?;
                let port = server.port().unwrap_or(default_port(server.scheme()));
                Some(cfg.try_into_sasl(host, port, secrets)?)
            }
            None => None,
        };
        let opts = ManagesieveSessionOpenOptions {
            starttls: config.starttls.unwrap_or(server.scheme() == "sieve"),
            allow_cleartext_auth: config.allow_cleartext_auth,
            alpn: config.alpn,
            ..Default::default()
        };
        let transport = ManagesieveSessionTransport::from_url(&server)?;

        let mut app = App::open(view);
        app.buffers = ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT);
        let (session, _) = app.managesieve_session_open(&transport, sasl, opts)?;

        Ok(Self { app, session })
    }
}

/// The secrets the session of `config` authenticates with and its proxy
/// connects through, a `unix://` socket authenticating with none.
fn sieve_secrets(config: &SieveConfig) -> Result<Vec<&Secret>> {
    let server = parse_sieve_server(&config.server)?;
    let sasl = match server.scheme() {
        "unix" => None,
        _ => config.sasl.as_ref().and_then(|sasl| sasl.secret()),
    };
    let proxy = config
        .proxy
        .as_ref()
        .and_then(|proxy| proxy.password.as_ref());

    Ok(sasl.into_iter().chain(proxy).collect())
}

/// Parses a ManageSieve server string into a URL.
///
/// Accepts `sieve`/`sieves://host[:port]`, a `unix:///path` socket, or a
/// bare `host[:port]` defaulting to `sieve://`, not to implicit TLS as IMAP
/// and SMTP do: ManageSieve registers one port and no implicit-TLS twin.
pub fn parse_sieve_server(server: &str) -> Result<Url> {
    parse_server(server, "sieve", &["sieve", "sieves", "unix"])
}

/// Opens the ManageSieve session of a resolved account, failing when it has
/// no `[sieve]` block.
pub fn build_sieve_client(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, SieveClient)> {
    let sieve_config = account_config
        .sieve
        .take()
        .ok_or_else(|| anyhow!("Sieve config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = SieveClient::new(sieve_config, &mut SecretResolver::new())?;
    Ok((account, client))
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
