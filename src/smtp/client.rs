//! # SMTP client
//!
//! The SMTP session every SMTP-specific subcommand receives, and
//! `account check` opens: the [`App`] it runs on and io-smtp's
//! [`SmtpSession`] handle into it.
//!
//! Sending is stateless once authenticated, so these commands need no
//! account context: the merged [`Account`] comes back for uniformity.
//! SMTP has no tags: once a command fails mid-reply, io-smtp refuses
//! every later one, so a late reply never answers the next one.

use std::{borrow::Cow, net::Ipv4Addr};

use anyhow::{Result, anyhow};
use io_free::buffer::ReadBuffers;
#[cfg(feature = "imap")]
use io_free_hosts::net::view::NetProfileView;
use io_free_hosts::net::view::NetView;
use io_sasl::mechanism::Sasl;
use io_smtp::{
    client::{SmtpRun, SmtpSession},
    rfc5321::ehlo_domain::SmtpEhloDomain,
    send::SMTP_MAX_REPLY_LEN,
    session::{
        SmtpSessionOpenOptions,
        transport::{SmtpSessionTransport, default_port},
    },
};
use pimalaya_config::secret::{Secret, SecretResolver};
use url::Url;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config, smtp::SmtpConfig},
    net::{self, NetBackend},
    secret,
    server::parse_server,
};

/// The size each read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: a reply may reach
/// io-smtp's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * SMTP_MAX_REPLY_LEN;

/// An SMTP session, for sending messages.
pub struct SmtpClient {
    /// The catalogue the session runs on.
    pub app: App<'static>,
    /// The session, a handle into the catalogue's net module.
    pub session: SmtpSession,
    /// The capability lines of the last EHLO, keyword first.
    pub capabilities: Vec<Cow<'static, str>>,
}

impl SmtpClient {
    /// Resolves the credentials of `config` into `secrets`, then opens the
    /// SMTP connection (TCP/TLS/STARTTLS, greeting, EHLO, SASL).
    ///
    /// A `unix://` sirup socket is already authenticated, so it negotiates
    /// no SASL.
    pub fn new(config: SmtpConfig, secrets: &mut SecretResolver) -> Result<Self> {
        let view = smtp_view(&config, secrets)?;
        Self::open(view, config, secrets)
    }

    /// Opens the connection with the [`net::SMTP`] profile of `view`,
    /// authenticating with the credentials `secrets` resolved.
    pub fn open(view: NetView, config: SmtpConfig, secrets: &SecretResolver) -> Result<Self> {
        let domain: SmtpEhloDomain<'static> = Ipv4Addr::new(127, 0, 0, 1).into();
        let server = parse_smtp_server(&config.server)?;
        let sasl: Option<Sasl> = match config.sasl {
            Some(_) if server.scheme() == "unix" => None,
            Some(cfg) => {
                let host = server
                    .host_str()
                    .ok_or_else(|| anyhow!("Cannot derive host from SMTP server `{server}`"))?;
                let port = server.port().unwrap_or(default_port(server.scheme()));
                Some(cfg.try_into_sasl(host, port, secrets)?)
            }
            None => None,
        };
        let opts = SmtpSessionOpenOptions {
            starttls: config.starttls,
            alpn: config.alpn,
            profile: net::SMTP,
            ..Default::default()
        };
        let transport = SmtpSessionTransport::from_url(&server)?;

        let mut app = App::open(view);
        app.buffers = ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT);
        let (session, data) = app.smtp_session_open(&transport, domain, sasl, &opts)?;

        Ok(Self {
            app,
            session,
            capabilities: data.capabilities,
        })
    }
}

/// Resolves the credentials of `config` into `secrets` and gives the
/// network settings of its [`net::SMTP`] profile.
///
/// A `unix://` socket authenticates with no credential.
pub fn smtp_view(config: &SmtpConfig, secrets: &mut SecretResolver) -> Result<NetView> {
    secret::resolve(secrets, smtp_secrets(config)?)?;

    let backend = NetBackend {
        profile: net::SMTP,
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };

    net::view([backend], secrets)
}

/// The [`net::SMTP`] profile of [`smtp_view`], holding the view's deadlines
/// it sets none of, for the App of another session to add at the send.
#[cfg(feature = "imap")]
pub fn smtp_profile(config: &SmtpConfig, secrets: &mut SecretResolver) -> Result<NetProfileView> {
    let mut view = smtp_view(config, secrets)?;
    let mut profile = view
        .profiles
        .remove(&net::SMTP)
        .ok_or_else(|| anyhow!("The SMTP network profile is missing"))?;

    profile.connect_timeout = profile.connect_timeout.or(view.connect_timeout);
    profile.read_timeout = profile.read_timeout.or(view.read_timeout);
    profile.write_timeout = profile.write_timeout.or(view.write_timeout);

    Ok(profile)
}

/// The secrets the session of `config` authenticates with and its proxy
/// connects through.
fn smtp_secrets(config: &SmtpConfig) -> Result<Vec<&Secret>> {
    let server = parse_smtp_server(&config.server)?;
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

/// Parses an SMTP server string into a URL.
///
/// A full `smtp://` or `smtps://` URL, a bare authority or host taking
/// `smtps://`, or a `unix://` socket for a local proxy such as sirup. Any
/// other scheme is rejected.
pub fn parse_smtp_server(server: &str) -> Result<Url> {
    parse_server(server, "smtps", &["smtp", "smtps", "unix"])
}

/// Opens the SMTP session of an already-resolved account, returning it
/// beside the merged [`Account`].
///
/// Bails when the account declares no `[smtp]` block. The account rides
/// along for uniformity with the other builders, the SMTP subcommands
/// ignoring it.
pub fn build_smtp_client(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, SmtpClient)> {
    let smtp_config = account_config
        .smtp
        .take()
        .ok_or_else(|| anyhow!("SMTP config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = SmtpClient::new(smtp_config, &mut SecretResolver::new())?;
    Ok((account, client))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use io_free::net::NetError;
    use io_smtp::{
        client::{SmtpRun, error::SmtpClientError},
        message::SmtpMessageSendOptions,
        rfc5321::{
            mailbox::SmtpMailbox,
            path::{SmtpForwardPath, SmtpReversePath},
        },
        send::{SmtpCommandError, SmtpCommandFailure, SmtpCommandSendError},
    };
    use pimalaya_config::secret::SecretResolver;

    use crate::{
        config::smtp::SmtpConfig,
        net::{self, NetBackend},
        smtp::client::SmtpClient,
    };

    /// The read timeout the deadline tests give the catalogue.
    const DEADLINE: Duration = Duration::from_millis(200);

    /// Connects to `server` without authenticating, every read, connect,
    /// handshake and write waiting [`DEADLINE`] at most.
    fn connect(server: &str) -> anyhow::Result<SmtpClient> {
        let config: SmtpConfig = toml::from_str(&format!("server = \"{server}\"")).unwrap();
        let secrets = SecretResolver::new();
        let backend = NetBackend {
            profile: net::SMTP,
            tls: &config.tls,
            proxy: None,
        };
        let view = net::view_with([backend], &secrets, DEADLINE).unwrap();
        SmtpClient::open(view, config, &secrets)
    }

    /// Whether `err` or one of its sources is a deadline passed.
    fn timed_out(err: &anyhow::Error) -> bool {
        err.chain()
            .any(|err| matches!(err.downcast_ref(), Some(NetError::TimedOut)))
    }

    /// Accepts one connection, greets it and answers its EHLO, then hands
    /// the stream to `then`.
    fn serve(then: impl FnOnce(std::net::TcpStream) + Send + 'static) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"220 localhost ESMTP\r\n").unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream).read_line(&mut line).unwrap();
            stream.write_all(b"250 localhost\r\n").unwrap();
            then(stream);
        });

        port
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
            let server = format!("smtps://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("connect still blocked 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(timed_out(&err), "{err:?}");
    }

    /// A server accepting the connection and never greeting fails the
    /// greeting's read once the read timeout passed.
    #[test]
    fn a_silent_peer_fails_the_read_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let server = format!("smtp://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("greeting still read 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(timed_out(&err), "{err:?}");
    }

    /// A server that stops reading fails a large DATA once the read
    /// timeout passed, and loses the connection.
    #[test]
    fn a_peer_not_reading_fails_a_write_at_the_read_deadline() {
        let port = serve(|mut stream| {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();

            for reply in ["250 ok\r\n", "250 ok\r\n", "354 go\r\n"] {
                line.clear();
                reader.read_line(&mut line).unwrap();
                stream.write_all(reply.as_bytes()).unwrap();
            }

            thread::sleep(Duration::from_secs(30));
        });

        let mut client = connect(&format!("smtp://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let from = SmtpMailbox::try_from("alice@localhost").unwrap();
            let to = SmtpMailbox::try_from("bob@localhost").unwrap();
            let message = vec![b'x'; 64 << 20];
            let sent = client.app.smtp_message_send(
                &mut client.session,
                SmtpReversePath::SmtpMailbox(from),
                vec![SmtpForwardPath::from(to)],
                &message,
                SmtpMessageSendOptions::default(),
            );
            let _ = tx.send((
                sent.map(|_| ()),
                client.app.smtp_noop(&mut client.session).map(|_| ()),
            ));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (sent, next) = res.expect("DATA still writing 10 s after a 200 ms deadline");
        let err = sent.unwrap_err();

        assert!(err.is_connection_lost(), "{err:?}");
        assert!(
            matches!(next, Err(SmtpClientError::ConnectionLost)),
            "{next:?}"
        );
    }

    /// A command failing mid-reply loses the connection: the next one is
    /// refused unwritten, so the late reply cannot answer it.
    #[test]
    fn a_command_after_a_lost_connection_is_refused_unwritten() {
        let (late, send_late) = mpsc::channel::<()>();
        let (done, rest) = mpsc::channel();
        let port = serve(move |mut stream| {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "NOOP\r\n");

            let _ = send_late.recv();
            stream.write_all(b"250 late\r\n").unwrap();

            let mut bytes = Vec::new();
            let _ = reader.read_to_end(&mut bytes);
            let _ = done.send(bytes);
        });

        let mut client = connect(&format!("smtp://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let noop = client.app.smtp_noop(&mut client.session);
            let _ = tx.send((noop, client));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (noop, mut client) = res.expect("NOOP still read 10 s after a 200 ms deadline");
        let err = noop.unwrap_err();
        assert!(
            matches!(
                err,
                SmtpClientError::Command(SmtpCommandError {
                    command: "NOOP",
                    failure: SmtpCommandFailure::Send(SmtpCommandSendError::Net(
                        NetError::TimedOut
                    )),
                })
            ),
            "{err:?}"
        );

        late.send(()).unwrap();
        thread::sleep(Duration::from_millis(100));

        let again = client.app.smtp_noop(&mut client.session);
        assert!(
            matches!(again, Err(SmtpClientError::ConnectionLost)),
            "{again:?}"
        );

        drop(client);
        let rest = rest.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(rest.is_empty(), "{}", String::from_utf8_lossy(&rest));
    }
}
