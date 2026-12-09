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
use io_free::{buffer::ReadBuffers, net::connect::NetProfile};
use io_free_hosts::net::view::NetView;
use io_managesieve::{
    client::{ManagesieveRun, ManagesieveSession},
    send::MAX_RESPONSE,
    session::{ManagesieveSessionOpenOptions, ManagesieveSessionTransport, default_port},
};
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
    session::NetViews,
};

/// The size each read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: a response may reach
/// io-managesieve's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * MAX_RESPONSE;

/// A live ManageSieve session for script management.
pub struct SieveClient<'a> {
    /// The catalogue the session runs on.
    pub app: App<'a>,
    /// The session, a handle into the catalogue's net module.
    pub session: ManagesieveSession,
}

impl<'a> SieveClient<'a> {
    /// Resolves the credentials of `config` into `secrets`, so a command
    /// shared with IMAP and SMTP runs once, then opens the session.
    pub fn new(
        views: &'a NetViews,
        config: SieveConfig,
        secrets: &mut SecretResolver,
    ) -> Result<Self> {
        secret::resolve(secrets, sieve_secrets(&config)?)?;
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &config.tls,
            proxy: config.proxy.as_ref(),
        };
        let view = views.keep(net::view([backend], secrets)?);
        Self::open(view, config, secrets)
    }

    /// Opens the session with the default profile of `view`,
    /// authenticating with the credentials `secrets` resolved.
    ///
    /// The session offers the block's ALPN protocols, none when the list
    /// is empty.
    pub fn open(view: &'a NetView, config: SieveConfig, secrets: &SecretResolver) -> Result<Self> {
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
pub fn build_sieve_client<'a>(
    views: &'a NetViews,
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, SieveClient<'a>)> {
    let sieve_config = account_config
        .sieve
        .take()
        .ok_or_else(|| anyhow!("Sieve config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = SieveClient::new(views, sieve_config, &mut SecretResolver::new())?;
    Ok((account, client))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use io_free::net::NetError;
    use io_managesieve::{
        client::{ManagesieveRun, error::ManagesieveClientError},
        send::{ManagesieveCommandError, ManagesieveCommandFailure, ManagesieveCommandSendError},
    };
    use pimalaya_config::secret::SecretResolver;

    use crate::{
        config::sieve::SieveConfig,
        net::{self, NetBackend},
        sieve::client::{SieveClient, parse_sieve_server},
    };

    /// The read timeout the deadline tests give the catalogue.
    const DEADLINE: Duration = Duration::from_millis(200);

    /// Connects to `server` without STARTTLS nor authentication, every
    /// read, connect, handshake and write waiting [`DEADLINE`] at most.
    fn connect_with(server: &str, deadline: Duration) -> anyhow::Result<SieveClient<'static>> {
        let toml = format!("server = \"{server}\"\nstarttls = false");
        let config: SieveConfig = toml::from_str(&toml).unwrap();
        let secrets = SecretResolver::new();
        let backend = NetBackend {
            profile: Default::default(),
            tls: &config.tls,
            proxy: None,
        };
        let view = net::view_with([backend], &secrets, deadline).unwrap();
        let view = Box::leak(Box::new(view));
        SieveClient::open(view, config, &secrets)
    }

    /// Connects as [`connect_with`] does, with [`DEADLINE`].
    fn connect(server: &str) -> anyhow::Result<SieveClient<'static>> {
        connect_with(server, DEADLINE)
    }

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

    /// A server accepting the connection and never answering the
    /// ClientHello fails the connect once the read timeout passed.
    #[test]
    fn a_silent_tls_peer_fails_the_connect_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let server = format!("sieves://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("connect still blocked 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        let timed_out = err
            .chain()
            .any(|err| matches!(err.downcast_ref(), Some(NetError::TimedOut)));
        assert!(timed_out, "{err:?}");
    }

    /// A server going silent after the greeting fails a command once the
    /// read timeout passed, and loses the connection.
    #[test]
    fn a_silent_peer_fails_the_read_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"OK\r\n").unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let mut client = connect(&format!("sieve://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let _ = tx.send((
                client
                    .app
                    .managesieve_noop(&mut client.session, None)
                    .map(|_| ()),
                client
                    .app
                    .managesieve_noop(&mut client.session, None)
                    .map(|_| ()),
            ));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (noop, next) = res.expect("NOOP still read 10 s after a 200 ms deadline");
        let err = noop.unwrap_err();

        assert!(
            matches!(
                err,
                ManagesieveClientError::Command(ManagesieveCommandError {
                    command: "NOOP",
                    failure: ManagesieveCommandFailure::Send(ManagesieveCommandSendError::Net(
                        NetError::TimedOut
                    )),
                })
            ),
            "{err:?}"
        );
        assert!(
            matches!(next, Err(ManagesieveClientError::ConnectionLost)),
            "{next:?}"
        );
    }

    /// A server that stops reading fails a large PUTSCRIPT once the read
    /// timeout passed, and loses the connection.
    #[test]
    fn a_peer_not_reading_fails_a_write_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"OK\r\n").unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let mut client = connect(&format!("sieve://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let put = client.app.managesieve_script_put(
                &mut client.session,
                "big",
                &vec![b'#'; 64 << 20],
            );
            let _ = tx.send((
                put.map(|_| ()),
                client
                    .app
                    .managesieve_noop(&mut client.session, None)
                    .map(|_| ()),
            ));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (put, next) = res.expect("PUTSCRIPT still writing 10 s after a 200 ms deadline");
        let err = put.unwrap_err();

        assert!(
            matches!(
                err,
                ManagesieveClientError::Command(ManagesieveCommandError {
                    command: "PUTSCRIPT",
                    failure: ManagesieveCommandFailure::Send(ManagesieveCommandSendError::Net(
                        NetError::TimedOut
                    )),
                })
            ),
            "{err:?}"
        );
        assert!(
            matches!(next, Err(ManagesieveClientError::ConnectionLost)),
            "{next:?}"
        );
    }

    /// A command failing mid-response loses the connection: the next one is
    /// refused unwritten, so no late reply can answer it.
    #[test]
    fn a_command_after_a_lost_connection_is_refused_unwritten() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"OK\r\n").unwrap();
            let mut noop = [0; 6];
            stream.read_exact(&mut noop).unwrap();
            stream.write_all(b"OK \"unterminated\r\n").unwrap();

            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).unwrap();
            rest
        });

        let url = format!("sieve://127.0.0.1:{port}");
        let mut client = connect_with(&url, net::NET_TIMEOUT).unwrap();

        let err = client
            .app
            .managesieve_noop(&mut client.session, None)
            .unwrap_err();
        assert!(err.is_connection_lost(), "{err:?}");

        let again = client.app.managesieve_noop(&mut client.session, None);
        assert!(
            matches!(again, Err(ManagesieveClientError::ConnectionLost)),
            "{again:?}"
        );

        drop(client);
        assert!(server.join().unwrap().is_empty());
    }
}
