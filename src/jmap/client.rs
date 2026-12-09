//! # JMAP client
//!
//! The JMAP session every JMAP-specific subcommand receives: the
//! catalogue it runs io-jmap's commands on ([`JmapRun`]), and the state
//! those commands keep from one to the next, the credential and the
//! session among it.
//!
//! The dispatch layer opens the session up front and hands the ready
//! wrapper down, the merged [`Account`] riding along as a sibling
//! argument.
//!
//! [`JmapRun`]: io_jmap::client::JmapRun

use anyhow::{Result, anyhow};
use io_free::{buffer::ReadBuffers, net::connect::NetProfile};
use io_free_hosts::net::view::NetView;
use io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN;
use io_jmap::client::{JmapClientState, JmapRun};
use pimalaya_config::secret::{Secret, SecretResolver};
use secrecy::{ExposeSecret, SecretString};
use url::Url;

use crate::{
    account::context::Account,
    app::App,
    base64,
    config::{
        AccountConfig, Config,
        jmap::{JmapAuthConfig, JmapConfig},
    },
    error::mailbox_not_found,
    net::{self, NetBackend},
    secret,
    server::parse_server,
    session::NetViews,
    unified::email::mailbox::{MailboxIndex, MailboxRole},
};

/// The size the read buffers start at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: past the largest head.
///
/// A head too long fails in its coroutine before the buffer is full; a
/// body moves out as it is read and never needs it.
const READ_BUFFER_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// A live JMAP session and the mailbox index it caches.
pub struct JmapClient<'a> {
    /// The catalogue the commands run on.
    pub app: App<'a>,
    /// The connections, one per origin, the credential and the session.
    pub state: JmapClientState,
    /// The `[jmap]` block the session was opened from.
    pub config: JmapConfig,
    /// The mailboxes [`Self::resolve_mailbox_id`] maps names and roles
    /// through, fetched once and cached for the client's lifetime.
    mailbox_index: Option<MailboxIndex>,
}

impl<'a> JmapClient<'a> {
    /// Establishes the session, discovering the endpoint through
    /// `/.well-known/jmap` when the configuration names an authority.
    ///
    /// The credential and the proxy password go through `secrets`, so an
    /// account naming one command here and in another block spawns it
    /// once; the network settings are kept in `views`.
    pub fn new(
        views: &'a NetViews,
        config: JmapConfig,
        secrets: &mut SecretResolver,
    ) -> Result<Self> {
        let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
        secret::resolve(secrets, config.auth.secrets().chain(password))?;

        let http_auth = jmap_http_auth(&config.auth, secrets)?;
        let view = views.keep(net_view(&config, secrets)?);
        let url = parse_server_url(&config.server)?;
        let mut client = Self::open(view, config, http_auth);
        client.app.jmap_session_get(&mut client.state, &url)?;

        Ok(client)
    }

    /// The client of `config` over `view`, its session not read yet.
    pub fn open(view: &'a NetView, config: JmapConfig, http_auth: SecretString) -> Self {
        let mut app = App::open(view);
        app.buffers = ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT);

        let mut state = JmapClientState::new(http_auth);
        state.http.alpn = config.alpn.clone();

        Self {
            app,
            state,
            config,
            mailbox_index: None,
        }
    }

    /// Maps a mailbox id, name or role onto its opaque JMAP id.
    ///
    /// It lives here so every backend method stays a pure id consumer.
    /// JMAP naming no mailbox natively, a value matching none is refused
    /// here, the server only answering `invalidArguments` for it.
    pub fn resolve_mailbox_id(&mut self, mailbox: &str) -> Result<String> {
        let index = self.mailbox_index()?;
        let id = index.resolve(mailbox)?;

        if !index.0.iter().any(|m| m.id == id) {
            return Err(mailbox_not_found(format!("Mailbox `{mailbox}` not found")));
        }

        Ok(id)
    }

    /// The id of the mailbox carrying `role`, `None` when none does.
    pub fn role_mailbox_id(&mut self, role: &MailboxRole) -> Result<Option<String>> {
        self.mailbox_index()?.with_role(role)
    }

    /// Drops the cached mailboxes, so the next lookup sees a mailbox
    /// created, renamed or deleted since.
    pub fn forget_mailboxes(&mut self) {
        self.mailbox_index = None;
    }

    fn mailbox_index(&mut self) -> Result<&MailboxIndex> {
        if self.mailbox_index.is_none() {
            let mailboxes = self.list_mailboxes(false)?.value;
            self.mailbox_index = Some(MailboxIndex(mailboxes));
        }

        Ok(self.mailbox_index.get_or_insert_default())
    }
}

#[cfg(test)]
impl JmapClient<'static> {
    /// A client over `session`, its network `script`, its idle connections
    /// reused unchecked so that each read takes the next canned response.
    pub(crate) fn scripted(
        script: crate::http_script::Script,
        session: io_jmap::rfc8620::session::JmapSession,
    ) -> Self {
        let views = Box::leak(Box::<NetViews>::default());
        let view = views.keep(NetView::default());
        let config = JmapConfig {
            server: String::from("https://jmap.example.org"),
            tls: Default::default(),
            proxy: None,
            alpn: Vec::new(),
            auth: JmapAuthConfig::Header(Secret::Raw(SecretString::from("token"))),
            identity_id: None,
            drafts_mailbox_id: None,
            sent_mailbox_id: None,
        };

        let mut client = Self::open(view, config, SecretString::from("token"));
        client.app.modules.net = crate::http_script::NetModule::Script(script);
        client.state.http.probe = false;
        client.state.session = Some(std::sync::Arc::new(session));
        client
    }
}
impl JmapAuthConfig {
    /// The secrets the credential is built from.
    pub fn secrets(&self) -> impl Iterator<Item = &Secret> {
        let secret = match self {
            JmapAuthConfig::Header(token) => token,
            JmapAuthConfig::Bearer { token } => token,
            JmapAuthConfig::Basic { password, .. } => password,
        };

        Some(secret).into_iter()
    }
}

/// Opens the JMAP session of an already-resolved account, returning it
/// beside the merged [`Account`].
///
/// Bails when the account declares no `[jmap]` block.
pub fn build_jmap_client<'a>(
    views: &'a NetViews,
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, JmapClient<'a>)> {
    let jmap_config = account_config
        .jmap
        .take()
        .ok_or_else(|| anyhow!("JMAP config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = JmapClient::new(views, jmap_config, &mut SecretResolver::new())?;
    Ok((account, client))
}

/// Parses the JMAP `server` field into a [`Url`], a bare host defaulting to
/// `https://` and any scheme but `http`/`https` refused.
pub fn parse_server_url(server: &str) -> Result<Url> {
    parse_server(server, "https", &["http", "https"])
}

/// The network settings of a `[jmap]` block, its proxy password taken
/// from `secrets`.
fn net_view(config: &JmapConfig, secrets: &SecretResolver) -> Result<NetView> {
    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };

    net::view([backend], secrets)
}

/// The HTTP `Authorization` header value every request carries.
///
/// Its secret comes from `secrets`, which resolved it before.
pub fn jmap_http_auth(config: &JmapAuthConfig, secrets: &SecretResolver) -> Result<SecretString> {
    match config {
        JmapAuthConfig::Header(token) => secret::get(secrets, token),
        JmapAuthConfig::Bearer { token } => {
            let token = secret::get(secrets, token)?;
            Ok(format!("Bearer {}", token.expose_secret()).into())
        }
        JmapAuthConfig::Basic { username, password } => {
            let password = secret::get(secrets, password)?;
            let creds = format!("{}:{}", username, password.expose_secret());
            let encoded = base64::encode(creds.as_bytes());
            Ok(format!("Basic {encoded}").into())
        }
    }
}

#[cfg(test)]
mod tests {
    use pimalaya_config::secret::{Secret, SecretResolver};
    use secrecy::{ExposeSecret, SecretString};

    use crate::{
        config::jmap::JmapAuthConfig,
        jmap::client::{jmap_http_auth, parse_server_url},
    };

    #[test]
    fn basic_auth_is_standard_padded_base64() {
        let auth = JmapAuthConfig::Basic {
            username: String::from("user"),
            password: Secret::Raw(SecretString::from("pa\u{e9}ss")),
        };
        let header = jmap_http_auth(&auth, &SecretResolver::new()).unwrap();
        assert_eq!(header.expose_secret(), "Basic dXNlcjpwYcOpc3M=");
    }

    #[test]
    fn a_non_ascii_host_is_refused() {
        assert!(parse_server_url("https://b\u{fc}cher.example/jmap").is_err());
        assert!(parse_server_url("b\u{fc}cher.example").is_err());

        let url = parse_server_url("https://xn--bcher-kva.example/jmap").unwrap();
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
        let url = parse_server_url("xn--bcher-kva.example").unwrap();
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
    }

    /// Blob downloads on a foreign authority run the credential command
    /// once, with the session, and share one connection.
    #[test]
    fn blob_downloads_reuse_the_credential_and_the_connection() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
            thread,
        };

        use io_jmap::client::JmapRun;

        use crate::{config::jmap::JmapConfig, jmap::client::JmapClient, session::NetViews};

        fn answer(listener: TcpListener, body: String, accepted: Arc<AtomicUsize>) {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                accepted.fetch_add(1, Ordering::SeqCst);
                let body = body.clone();
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut out = stream;
                    let mut line = String::new();
                    while reader.read_line(&mut line).unwrap_or(0) > 0 {
                        if line == "\r\n" {
                            let len = body.len();
                            let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json";
                            write!(out, "{head}\r\nContent-Length: {len}\r\n\r\n{body}").unwrap();
                        }
                        line.clear();
                    }
                });
            }
        }

        let api = TcpListener::bind("127.0.0.1:0").unwrap();
        let blobs = TcpListener::bind("127.0.0.1:0").unwrap();
        let api_url = format!("http://{}", api.local_addr().unwrap());
        let blob_url = format!("http://{}", blobs.local_addr().unwrap());
        let session = serde_json::json!({
            "username": "user",
            "accounts": {},
            "primaryAccounts": { "urn:ietf:params:jmap:mail": "A" },
            "capabilities": { "urn:ietf:params:jmap:core": {}, "urn:ietf:params:jmap:mail": {} },
            "apiUrl": format!("{api_url}/api"),
            "downloadUrl": format!("{blob_url}/download/{{accountId}}/{{blobId}}"),
            "uploadUrl": format!("{api_url}/upload/{{accountId}}"),
            "eventSourceUrl": format!("{api_url}/events"),
            "state": "s",
        });
        let downloads = Arc::new(AtomicUsize::new(0));
        let accepted = downloads.clone();
        thread::spawn(move || answer(api, session.to_string(), Arc::default()));
        thread::spawn(move || answer(blobs, String::from("blob"), accepted));

        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs");
        let command = format!("echo run >> '{}'; echo token", runs.display());
        let config = format!("server = \"{api_url}/session\"\nauth.header.command = {command:?}\n");
        let config: JmapConfig = toml::from_str(&config).unwrap();

        let views = NetViews::default();
        let mut client = JmapClient::new(&views, config, &mut SecretResolver::new()).unwrap();
        for blob in ["B1", "B2"] {
            let url = url::Url::parse(&format!("{blob_url}/download/A/{blob}")).unwrap();
            let blob = client
                .app
                .jmap_blob_download(&mut client.state, &url)
                .unwrap();
            assert_eq!(blob, b"blob");
        }

        let runs = std::fs::read_to_string(runs).unwrap();
        assert_eq!(runs.lines().count(), 1, "{runs}");
        assert_eq!(downloads.load(Ordering::SeqCst), 1);
    }

    /// The network tests of the HTTP backends, over real loopback peers.
    mod net {
        use std::{
            io::{BufRead, BufReader, Read},
            net::TcpListener,
            sync::mpsc,
            thread,
            time::Duration,
        };

        use io_free::net::{NetError, connect::NetProfile};
        use io_free_hosts::net::{proxy::NetProxy, view::NetView};
        use io_http::{
            client::HttpRun, coroutine::HttpSendError, layer::HttpLayer,
            rfc9110::request::HttpRequest,
        };
        use io_jmap::client::JmapRun;
        use pimalaya_config::secret::{Secret, SecretResolver};
        use secrecy::SecretString;
        use url::Url;

        use crate::{
            app::App,
            config::jmap::{JmapAuthConfig, JmapConfig},
            jmap::client::JmapClient,
            net::{self, NetBackend},
        };

        /// The deadline the views of these tests wait at most.
        const DEADLINE: Duration = Duration::from_millis(200);

        /// A view of one direct profile, every socket operation waiting
        /// [`DEADLINE`] at most.
        fn view() -> NetView {
            let tls = Default::default();
            let backend = NetBackend {
                profile: NetProfile::default(),
                tls: &tls,
                proxy: None,
            };

            let mut view = net::view_with([backend], &SecretResolver::new(), DEADLINE).unwrap();
            for profile in view.profiles.values_mut() {
                profile.proxy = NetProxy::None;
            }
            view
        }

        /// Sends `request` off the test's thread on an `App` over [`view`],
        /// `None` when it is still blocked 10 s later.
        fn send(request: HttpRequest) -> Option<Result<(), HttpSendError>> {
            let (tx, rx) = mpsc::channel();

            thread::spawn(move || {
                let view = view();
                let mut app = App::open(&view);
                let mut layer = HttpLayer::default();
                let _ = tx.send(app.http_send(&mut layer, request).map(|_| ()));
            });

            rx.recv_timeout(Duration::from_secs(10)).ok()
        }

        /// A server accepting the connection and never answering the
        /// ClientHello fails the request once the deadline passed.
        #[test]
        fn a_silent_tls_peer_fails_the_connect_at_the_deadline() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();

            thread::spawn(move || {
                let (_stream, _) = listener.accept().unwrap();
                thread::sleep(Duration::from_secs(30));
            });

            let url = Url::parse(&format!("https://127.0.0.1:{port}/")).unwrap();
            let res = send(HttpRequest::get(url));
            let err = res.expect("connect still blocked 10 s after a 200 ms deadline");
            let err = err.unwrap_err();

            assert!(
                matches!(err, HttpSendError::Connect(NetError::TimedOut)),
                "{err:?}"
            );
        }

        /// A server reading the head and never answering fails the request
        /// once the deadline passed.
        #[test]
        fn a_silent_peer_fails_the_read_at_the_deadline() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();

            thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                thread::sleep(Duration::from_secs(30));
            });

            let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
            let res = send(HttpRequest::get(url));
            let err = res.expect("read still blocked 10 s after a 200 ms deadline");
            let err = err.unwrap_err();

            assert!(
                matches!(err, HttpSendError::Net(NetError::TimedOut)),
                "{err:?}"
            );
        }

        /// A server that stops reading fails a large upload once the
        /// deadline passed.
        #[test]
        fn a_peer_not_reading_fails_a_write_at_the_deadline() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();

            thread::spawn(move || {
                let (_stream, _) = listener.accept().unwrap();
                thread::sleep(Duration::from_secs(30));
            });

            let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
            let request = HttpRequest {
                method: String::from("POST"),
                ..HttpRequest::get(url).body(vec![b'x'; 64 << 20])
            };
            let res = send(request);
            let err = res.expect("upload still writing 10 s after a 200 ms deadline");
            let err = err.unwrap_err();

            assert!(
                matches!(err, HttpSendError::Net(NetError::TimedOut)),
                "{err:?}"
            );
        }

        /// The ClientHello a JMAP client offering `alpn` sends, read by a
        /// peer that answers nothing.
        fn client_hello(alpn: Vec<String>) -> Vec<u8> {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();

            let peer = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut hello = vec![0; 5];
                stream.read_exact(&mut hello).unwrap();
                let len = usize::from(u16::from_be_bytes([hello[3], hello[4]]));
                hello.resize(5 + len, 0);
                stream.read_exact(&mut hello[5..]).unwrap();
                hello
            });

            let url = Url::parse(&format!("https://127.0.0.1:{port}/")).unwrap();
            let config = JmapConfig {
                server: url.to_string(),
                tls: Default::default(),
                proxy: None,
                alpn,
                auth: JmapAuthConfig::Header(Secret::Raw(SecretString::from("token"))),
                identity_id: None,
                drafts_mailbox_id: None,
                sent_mailbox_id: None,
            };

            let view = view();
            let mut client = JmapClient::open(&view, config, SecretString::from("token"));
            let _ = client.app.jmap_session_get(&mut client.state, &url);

            peer.join().unwrap()
        }

        /// Whether `hello` offers the ALPN protocol `id`, its length first.
        fn offers(hello: &[u8], id: &str) -> bool {
            let mut entry = vec![id.len() as u8];
            entry.extend_from_slice(id.as_bytes());
            hello.windows(entry.len()).any(|window| window == entry)
        }

        /// The client offers the configured ALPN protocols alone, none when
        /// the configuration names none, as 3.0.0 did.
        #[test]
        fn the_client_offers_the_configured_alpn_protocols_alone() {
            let hello = client_hello(Vec::new());
            assert!(!offers(&hello, "http/1.1"));

            let hello = client_hello(vec![String::from("h2")]);
            assert!(offers(&hello, "h2"));
            assert!(!offers(&hello, "http/1.1"));
        }
    }
}
