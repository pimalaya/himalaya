//! # JMAP
//!
//! The `jmap` block converted into io-jmap's backend, with the App on its
//! network settings, for the unified and the raw commands.

use anyhow::Result;
use io_free::{buffer::ReadBuffers, run::Run};
use io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN;
use io_jmap::pim::{JmapPimAuth, JmapPimBackend, JmapPimConfig};
use io_net::connect::NetProfile;
use url::Url;

use crate::{
    app::{App, secret::SecretHost},
    config::jmap::{JmapAuthConfig, JmapConfig},
    net::{self, NetBackend},
    pim::{BUFFER_SIZE, credential::secrets_lent},
    secret,
    server::parse_server,
};

/// The most a read buffer of a JMAP session grows to, in octets.
pub const READ_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// The library configuration of a `jmap` block, with the App on its
/// network settings.
///
/// The proxy password is resolved up front in the account's `secrets`,
/// the secret of the credentials keyed there for the session to ask.
pub fn jmap_backend(
    config: JmapConfig,
    secrets: &mut SecretHost,
) -> Result<(JmapPimBackend, App<'static>)> {
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    secret::resolve(&mut secrets.resolver, password)?;

    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], &secrets.resolver)?;

    let auth = match config.auth {
        JmapAuthConfig::Header(token) => JmapPimAuth::Header(secrets.key(token)),
        JmapAuthConfig::Bearer { token } => JmapPimAuth::Bearer(secrets.key(token)),
        JmapAuthConfig::Basic { username, password } => JmapPimAuth::Basic {
            username,
            password: secrets.key(password),
        },
    };

    let config = JmapPimConfig {
        server: parse_jmap_server(&config.server)?,
        alpn: config.alpn,
        auth,
        identity_id: config.identity_id,
        drafts_mailbox_id: config.drafts_mailbox_id,
        sent_mailbox_id: config.sent_mailbox_id,
    };
    let session = None;
    Ok((JmapPimBackend { config, session }, App::open(view)))
}

/// Reads the session of a `jmap` block through its binding, for the raw
/// `jmap` commands and `account check`.
///
/// The account's `secrets` are lent to its App as [`secrets_lent`] does.
pub fn jmap_open(
    config: JmapConfig,
    secrets: &mut SecretHost,
) -> Result<(JmapPimBackend, App<'static>)> {
    let (mut jmap, mut app) = jmap_backend(config, secrets)?;
    app.buffers = ReadBuffers::new(BUFFER_SIZE, READ_LIMIT);
    secrets_lent(&mut app, secrets, |app| {
        app.run(|io| jmap.session(io)).map(drop)
    })?;
    Ok((jmap, app))
}

/// Parses the JMAP `server` field into a URL, a bare host taking
/// `https://`, any scheme but `http` and `https` refused.
pub fn parse_jmap_server(server: &str) -> Result<Url> {
    parse_server(server, "https", &["http", "https"])
}

#[cfg(test)]
mod tests {
    use crate::pim::jmap::*;

    #[test]
    fn a_non_ascii_jmap_host_is_refused() {
        assert!(parse_jmap_server("https://b\u{fc}cher.example/jmap").is_err());
        assert!(parse_jmap_server("b\u{fc}cher.example").is_err());

        let url = parse_jmap_server("https://xn--bcher-kva.example/jmap").unwrap();
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
        let url = parse_jmap_server("xn--bcher-kva.example").unwrap();
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
    }

    /// Blob downloads on a foreign authority over the raw commands' session
    /// run the credential command once, with the session, on one connection.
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
        use serde_json::json;

        use crate::{app::secret::SecretHost, config::jmap::JmapConfig};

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
        let session = json!({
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

        let (mut jmap, mut app) = jmap_open(config, &mut SecretHost::default()).unwrap();
        let state = jmap.session.as_mut().unwrap();
        for blob in ["B1", "B2"] {
            let url = url::Url::parse(&format!("{blob_url}/download/A/{blob}")).unwrap();
            let blob = app.jmap_blob_download(state, &url).unwrap();
            assert_eq!(blob, b"blob");
        }

        let runs = std::fs::read_to_string(runs).unwrap();
        assert_eq!(runs.lines().count(), 1, "{runs}");
        assert_eq!(downloads.load(Ordering::SeqCst), 1);
    }
}
