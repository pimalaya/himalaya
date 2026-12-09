//! # IMAP client
//!
//! The IMAP session every IMAP-specific subcommand receives: the
//! [`App`] it runs on, io-imap's [`ImapSession`] handle into it, and what
//! the open reported.
//!
//! The dispatch layer opens the session up front and hands it down, the
//! merged [`Account`] riding along. Once a command loses the connection,
//! io-imap refuses every later one, so the late data of a failed command
//! never lands in the next one's result.

use anyhow::{Result, anyhow};
use io_free::{buffer::ReadBuffers, net::connect::NetProfile};
use io_free_hosts::net::view::NetView;
use io_imap::{
    client::{ImapRun, ImapSession, error::ImapClientError},
    has_imap_capability,
    send::IMAP_MAX_MESSAGE_LEN,
    session::{ImapSessionOpenOptions, ImapSessionTransport, default_port},
    types::{
        extensions::thread::ThreadingAlgorithm,
        response::{Capability, Code},
    },
};
use io_sasl::mechanism::Sasl;
#[cfg(feature = "smtp")]
use log::debug;
use pimalaya_config::secret::{Secret, SecretResolver};
use url::Url;

#[cfg(feature = "smtp")]
use crate::config::smtp::SmtpConfig;
use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config, imap::ImapConfig},
    error::ErrorCode,
    imap::id::resolve_auto_id_params,
    net::{self, NetBackend},
    secret,
    server::parse_server,
    session::NetViews,
};

/// The size each read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: a response may reach
/// io-imap's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * IMAP_MAX_MESSAGE_LEN;

/// A live IMAP session, its capabilities and the sort fallback policy.
pub struct ImapClient<'a> {
    /// The catalogue the session runs on.
    pub app: App<'a>,
    /// The session, a handle into the catalogue's net module.
    pub session: ImapSession,
    /// How the session connected, which a send filing its copy reopens
    /// nothing with.
    #[cfg(feature = "smtp")]
    pub transport: ImapSessionTransport,
    capabilities: Vec<Capability<'static>>,
    sort_fallback: Option<bool>,
}

impl<'a> ImapClient<'a> {
    /// Resolves the credentials of `config` into `secrets`, then opens the
    /// session with the settings of the `imap` block alone.
    pub fn new(
        views: &'a NetViews,
        config: ImapConfig,
        secrets: &mut SecretResolver,
    ) -> Result<Self> {
        secret::resolve(secrets, imap_secrets(&config)?)?;
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &config.tls,
            proxy: config.proxy.as_ref(),
        };
        let view = views.keep(net::view([backend], secrets)?);
        Self::open(view, config, secrets)
    }

    /// Opens the session as [`Self::new`] does, its catalogue also holding
    /// the [`net::SMTP`] profile of `smtp` for a send filing its copy here.
    ///
    /// SMTP settings that cannot be projected leave the profile out: the
    /// send projects them again and fails with their error, the reading
    /// commands never meeting it.
    #[cfg(feature = "smtp")]
    pub fn with_smtp(
        views: &'a NetViews,
        config: ImapConfig,
        smtp: &SmtpConfig,
        secrets: &mut SecretResolver,
    ) -> Result<Self> {
        secret::resolve(secrets, imap_secrets(&config)?)?;

        let imap = NetBackend {
            profile: NetProfile::default(),
            tls: &config.tls,
            proxy: config.proxy.as_ref(),
        };
        let smtp = NetBackend {
            profile: net::SMTP,
            tls: &smtp.tls,
            proxy: smtp.proxy.as_ref(),
        };
        let password = smtp.proxy.and_then(|proxy| proxy.password.as_ref());
        let both =
            secret::resolve(secrets, password).and_then(|()| net::view([imap, smtp], secrets));

        let view = match both {
            Ok(view) => view,
            Err(err) => {
                debug!("leave SMTP out of the IMAP session's catalogue: {err:#}");
                net::view([imap], secrets)?
            }
        };

        Self::open(views.keep(view), config, secrets)
    }

    /// Opens the connection with the default profile of `view`, logging in
    /// with the credentials `secrets` resolved.
    ///
    /// A `unix://` sirup socket greets with PREAUTH, so it negotiates no
    /// SASL. The session offers the block's ALPN protocols, none when the
    /// list is empty.
    pub fn open(view: &'a NetView, config: ImapConfig, secrets: &SecretResolver) -> Result<Self> {
        let sort_fallback = config.sort.fallback;
        let auto_id = resolve_auto_id_params(&config.id)?;
        let server = parse_imap_server(&config.server)?;
        let sasl: Option<Sasl> = match config.sasl {
            Some(_) if server.scheme() == "unix" => None,
            Some(cfg) => {
                let host = server
                    .host_str()
                    .ok_or_else(|| anyhow!("Cannot derive host from IMAP server `{server}`"))?;
                let port = server.port().unwrap_or(default_port(server.scheme()));
                Some(cfg.try_into_sasl(host, port, secrets)?)
            }
            None => None,
        };
        let opts = ImapSessionOpenOptions {
            starttls: config.starttls,
            auto_id,
            sasl_ir: config.sasl_ir,
            alpn: config.alpn,
            ..Default::default()
        };
        let transport = ImapSessionTransport::from_url(&server)?;

        let mut app = App::open(view);
        app.buffers = ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT);
        let (session, capabilities) = app.imap_session_open(&transport, sasl, opts)?;

        Ok(Self {
            app,
            session,
            #[cfg(feature = "smtp")]
            transport,
            capabilities,
            sort_fallback,
        })
    }

    /// Whether to sort client-side with SEARCH and FETCH rather than
    /// issue a server `SORT`.
    ///
    /// `imap.sort.fallback` decides when it is set, and otherwise
    /// `default_sort_fallback` over the advertised capabilities.
    pub fn sort_fallback(&self) -> bool {
        self.sort_fallback
            .unwrap_or_else(|| default_sort_fallback(&self.capabilities))
    }

    /// Whether the server advertised RFC 4315 UIDPLUS.
    ///
    /// With it, `UID EXPUNGE` removes only the given messages. Its
    /// `COPYUID` is not relied on alone: a server sends none when nothing
    /// matched, and some send one that cannot be read.
    pub fn supports_uidplus(&self) -> bool {
        has_imap_capability!(self.capabilities, UidPlus)
    }

    /// Whether the server advertised RFC 6851 MOVE.
    pub fn supports_move(&self) -> bool {
        has_imap_capability!(self.capabilities, Move)
    }

    /// Whether the server advertised RFC 5256 THREAD with `algorithm`.
    pub fn supports_thread(&self, algorithm: &ThreadingAlgorithm<'_>) -> bool {
        self.capabilities.iter().any(|capability| {
            matches!(capability, Capability::Thread(advertised) if advertised == algorithm)
        })
    }
}

/// Whether to sort client-side when `imap.sort.fallback` is unset: the
/// server lacks SORT, or is iCloud, whose SORT ignores its keys and `REVERSE`.
///
/// iCloud is told by its `X-APPLE-REMOTE-LINKS` capability, which holds
/// behind a proxy and on every `*.mail.me.com` host.
fn default_sort_fallback(capabilities: &[Capability<'_>]) -> bool {
    let icloud = capabilities.iter().any(|capability| {
        matches!(capability, Capability::Other(_))
            && capability
                .to_string()
                .eq_ignore_ascii_case("X-APPLE-REMOTE-LINKS")
    });

    icloud || !has_imap_capability!(capabilities, Sort(_))
}

/// Parses an IMAP server string into a URL.
///
/// A full `imap://` or `imaps://` URL, a bare authority or host taking
/// `imaps://`, or a `unix://` socket for a local proxy such as sirup.
/// Any other scheme is rejected.
pub fn parse_imap_server(server: &str) -> Result<Url> {
    parse_server(server, "imaps", &["imap", "imaps", "unix"])
}

/// The secrets the session of `config` authenticates with and its proxy
/// connects through, a `unix://` socket authenticating with none.
fn imap_secrets(config: &ImapConfig) -> Result<Vec<&Secret>> {
    let server = parse_imap_server(&config.server)?;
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

/// Opens the IMAP session of an already-resolved account, returning it
/// beside the merged [`Account`].
///
/// Bails when the account declares no `[imap]` block.
pub fn build_imap_client<'a>(
    views: &'a NetViews,
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, ImapClient<'a>)> {
    let imap_config = account_config
        .imap
        .take()
        .ok_or_else(|| anyhow!("IMAP config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = ImapClient::new(views, imap_config, &mut SecretResolver::new())?;
    Ok((account, client))
}

/// The code of an IMAP refusal in an error chain: `NOPERM` is
/// `permission-denied`, `OVERQUOTA` is `quota-exceeded` (RFC 5530 §3).
pub(crate) fn refusal_code(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorCode> {
    let status = cause.downcast_ref::<ImapClientError>()?.status()?;

    match status.code.as_ref()? {
        Code::OverQuota => Some(ErrorCode::QuotaExceeded),
        Code::Other(code) if code.inner().eq_ignore_ascii_case(b"NOPERM") => {
            Some(ErrorCode::PermissionDenied)
        }
        Code::Other(code) if code.inner().eq_ignore_ascii_case(b"OVERQUOTA") => {
            Some(ErrorCode::QuotaExceeded)
        }
        _ => None,
    }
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

    use anyhow::Error;
    use io_free::net::{NetError, connect::NetProfile};
    use io_imap::{
        client::{ImapRun, error::ImapClientError},
        rfc3501::append::ImapMessageAppendOptions,
        send::{ImapCommandError, ImapCommandFailure, ImapSendError, ImapStatusError},
        types::{
            mailbox::Mailbox,
            response::{Capability, Code, CodeOther, StatusKind},
        },
    };
    use pimalaya_config::secret::SecretResolver;

    use crate::{
        config::imap::ImapConfig,
        error::{self, ErrorCode},
        imap::client::{ImapClient, default_sort_fallback},
        net::{self, NetBackend},
    };

    /// The NO `command` was refused with, under `code`.
    fn refused(command: &'static str, code: Code<'static>) -> ImapClientError {
        let status = ImapStatusError {
            kind: StatusKind::No,
            code: Some(code),
            text: String::from("refused"),
        };

        ImapClientError::Command(ImapCommandError {
            command,
            failure: ImapCommandFailure::No(Box::new(status)),
        })
    }

    /// A `NOPERM` or `OVERQUOTA` refusal codes the whole command through
    /// its context; any other stays uncoded.
    #[test]
    fn a_refusal_naming_its_reason_is_coded() {
        let noperm = Code::Other(CodeOther::unvalidated(b"NOPERM".as_slice()));
        let err = Error::from(refused("CREATE", noperm)).context("Create IMAP mailbox `X`");
        assert_eq!(error::code(&err), Some(ErrorCode::PermissionDenied));

        let err = Error::from(refused("COPY", Code::OverQuota));
        assert_eq!(error::code(&err), Some(ErrorCode::QuotaExceeded));

        let err = Error::from(refused("COPY", Code::TryCreate));
        assert_eq!(error::code(&err), None);
    }

    fn capabilities(line: &str) -> Vec<Capability<'static>> {
        line.split(' ')
            .map(|atom| Capability::try_from(atom.to_owned()).unwrap())
            .collect()
    }

    #[test]
    fn icloud_sorts_on_the_client_though_it_advertises_sort() {
        let icloud = capabilities(
            "XAPPLEPUSHSERVICE IMAP4 IMAP4rev1 CONDSTORE ENABLE QRESYNC QUOTA \
             XAPPLELITERAL NAMESPACE UIDPLUS UNSELECT SORT ESEARCH ESORT \
             CONTEXT=SORT WITHIN SASL-IR ID IDLE X-APPLE-REMOTE-LINKS LIST-STATUS",
        );

        assert!(default_sort_fallback(&icloud));
    }

    #[test]
    fn a_server_sorts_when_it_advertises_sort() {
        let fastmail = capabilities("IMAP4rev1 SORT SORT=DISPLAY XAPPLEPUSHSERVICE");
        let bare = capabilities("IMAP4rev1 IDLE");

        assert!(!default_sort_fallback(&fastmail));
        assert!(default_sort_fallback(&bare));
    }

    /// The read timeout the deadline tests give the catalogue.
    const DEADLINE: Duration = Duration::from_millis(200);

    /// Connects to `server` without authenticating, every read, connect,
    /// handshake and write waiting [`DEADLINE`] at most.
    fn connect(server: &str) -> anyhow::Result<ImapClient<'static>> {
        let config: ImapConfig = toml::from_str(&format!("server = \"{server}\"")).unwrap();
        let secrets = SecretResolver::new();
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &config.tls,
            proxy: None,
        };
        let view = net::view_with([backend], &secrets, DEADLINE).unwrap();
        let view = Box::leak(Box::new(view));
        ImapClient::open(view, config, &secrets)
    }

    /// Whether `err` or one of its sources is a deadline passed.
    fn timed_out(err: &anyhow::Error) -> bool {
        err.chain()
            .any(|err| matches!(err.downcast_ref(), Some(NetError::TimedOut)))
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
            let server = format!("imaps://127.0.0.1:{port}");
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
            let server = format!("imap://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("greeting still read 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(timed_out(&err), "{err:?}");
    }

    /// A server that stops reading fails a large APPEND once the read
    /// timeout passed.
    #[test]
    fn a_peer_not_reading_fails_a_write_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(b"* PREAUTH [CAPABILITY IMAP4rev1] ready\r\n")
                .unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream).read_line(&mut line).unwrap();
            stream.write_all(b"+ go\r\n").unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let mut client = connect(&format!("imap://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let mailbox = Mailbox::try_from("INBOX").unwrap();
            let message = vec![b'x'; 64 << 20];
            let opts = ImapMessageAppendOptions::default();
            let ImapClient { app, session, .. } = &mut client;
            let appended = app.imap_message_append(session, mailbox, &message, opts);
            let _ = tx.send(appended.map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("APPEND still writing 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(
                err,
                ImapClientError::Command(ImapCommandError {
                    command: "APPEND",
                    failure: ImapCommandFailure::Send(ImapSendError::Net(NetError::TimedOut)),
                })
            ),
            "{err:?}"
        );
    }

    /// A command failing mid-response loses the connection: the next one
    /// is refused unwritten, so the late response cannot answer it.
    #[test]
    fn a_command_after_a_lost_connection_is_refused_unwritten() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (late, send_late) = mpsc::channel::<()>();
        let (done, rest) = mpsc::channel();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(b"* PREAUTH [CAPABILITY IMAP4rev1] ready\r\n")
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let tag = line.split(' ').next().unwrap().to_owned();

            let _ = send_late.recv();
            let reply = format!("* LIST () \"/\" Ghost\r\n{tag} OK done\r\n");
            stream.write_all(reply.as_bytes()).unwrap();

            let mut bytes = Vec::new();
            let _ = reader.read_to_end(&mut bytes);
            let _ = done.send(bytes);
        });

        let mut client = connect(&format!("imap://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let noop = client.app.imap_noop(&mut client.session).map(|_| ());
            let _ = tx.send((noop, client));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (noop, mut client) = res.expect("NOOP still read 10 s after a 200 ms deadline");
        let err = noop.unwrap_err();
        assert!(err.is_connection_lost(), "{err:?}");

        late.send(()).unwrap();
        thread::sleep(Duration::from_millis(100));

        let again = client.app.imap_noop(&mut client.session).map(|_| ());
        assert!(
            matches!(again, Err(ImapClientError::ConnectionLost)),
            "{again:?}"
        );

        drop(client);
        let rest = rest.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(rest.is_empty(), "{}", String::from_utf8_lossy(&rest));
    }
}
