//! # SMTP client
//!
//! The wrapper around Himalaya's SMTP host every SMTP-specific subcommand
//! receives, and `account check` opens.
//!
//! Sending is stateless once authenticated, so unlike a storage backend
//! these commands need no account context: the merged [`Account`] comes
//! back for dispatch uniformity and is not threaded into them.

use std::{
    borrow::Cow,
    net::Ipv4Addr,
    ops::{Deref, DerefMut},
};

use anyhow::{Result, anyhow};
use io_sasl::mechanism::Sasl;
use io_smtp::{
    rfc5321::SmtpEhloDomain,
    session::{SmtpSessionOpenOptions, default_port},
};
use pimalaya_config::secret::SecretResolver;
use url::Url;

use crate::{
    account::context::Account,
    config::{AccountConfig, Config, proxy::ProxyConfig, smtp::SmtpConfig},
    server::parse_server,
    smtp::host::SmtpHost,
};

/// SMTP client over Himalaya's own host, for sending messages.
pub struct SmtpClient {
    inner: SmtpHost,
    /// The capability lines of the last EHLO, keyword first.
    pub capabilities: Vec<Cow<'static, str>>,
}

impl SmtpClient {
    /// Opens the SMTP connection (TCP/TLS/STARTTLS, greeting, EHLO,
    /// SASL).
    ///
    /// A `unix://` sirup socket is already authenticated, so it negotiates
    /// no SASL.
    pub fn new(config: SmtpConfig, resolver: &mut SecretResolver) -> Result<Self> {
        let tls = config.tls.into_tls(Vec::new())?;
        let domain: SmtpEhloDomain<'static> = Ipv4Addr::new(127, 0, 0, 1).into();
        let server = parse_smtp_server(&config.server)?;
        let sasl: Option<Sasl> = match config.sasl {
            Some(_) if server.scheme() == "unix" => None,
            Some(cfg) => {
                let host = server
                    .host_str()
                    .ok_or_else(|| anyhow!("Cannot derive host from SMTP server `{server}`"))?;
                let port = server.port().unwrap_or(default_port(server.scheme()));
                Some(cfg.try_into_sasl(host, port, resolver)?)
            }
            None => None,
        };
        let proxy = ProxyConfig::resolve(config.proxy, resolver)?;
        let session = SmtpSessionOpenOptions {
            starttls: config.starttls,
            alpn: config.alpn,
            allow_cleartext_auth: config.allow_cleartext_auth,
            ..Default::default()
        };
        let (inner, capabilities) = SmtpHost::connect(&server, domain, tls, proxy, sasl, session)?;
        Ok(Self {
            inner,
            capabilities,
        })
    }
}

/// Parses an SMTP server string into a URL.
///
/// A full `smtp://` or `smtps://` URL, a bare authority or host taking
/// `smtps://`, or a `unix://` socket for a local proxy such as sirup. Any
/// other scheme is rejected.
pub fn parse_smtp_server(server: &str) -> Result<Url> {
    parse_server(server, "smtps", &["smtp", "smtps", "unix"])
}

impl Deref for SmtpClient {
    type Target = SmtpHost;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for SmtpClient {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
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
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use io_smtp::{client::SmtpClientError, session::SmtpSessionOpenError};
    use pimalaya_config::secret::SecretResolver;

    use crate::{config::smtp::SmtpConfig, smtp::client::SmtpClient};

    /// Serves one SMTP session offering PLAIN and accepting every command,
    /// sending the verbs it received once the client hung up.
    fn serve() -> (String, mpsc::Receiver<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (done, received) = mpsc::channel();

        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut out = stream;
            out.write_all(b"220 test ESMTP\r\n").unwrap();

            let mut verbs = Vec::new();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let verb = line.split(' ').next().unwrap_or_default();
                let verb = verb.trim().to_ascii_uppercase();
                let reply = match verb.as_str() {
                    "EHLO" => "250-test\r\n250 AUTH PLAIN\r\n",
                    "AUTH" => "235 ok\r\n",
                    _ => "250 ok\r\n",
                };

                verbs.push(verb);
                line.clear();
                let _ = out.write_all(reply.as_bytes());
            }

            let _ = done.send(verbs);
        });

        (format!("smtp://{addr}"), received)
    }

    /// A password goes over a cleartext `smtp://` connection only when
    /// `smtp.allow-cleartext-auth` opts in, refused unsent otherwise.
    #[test]
    fn a_password_goes_in_cleartext_only_when_allowed() {
        let config = |server: &str, allowed: bool| -> SmtpConfig {
            toml::from_str(&format!(
                "server = \"{server}\"\n\
                 allow-cleartext-auth = {allowed}\n\
                 sasl.plain.username = \"alice\"\n\
                 sasl.plain.password.raw = \"secret\"\n"
            ))
            .unwrap()
        };

        let (server, received) = serve();
        let err = SmtpClient::new(config(&server, false), &mut SecretResolver::new())
            .err()
            .unwrap();
        let refused = err.downcast_ref::<SmtpClientError>();
        assert!(
            matches!(
                refused,
                Some(SmtpClientError::SessionOpen(
                    SmtpSessionOpenError::CleartextAuth(_)
                ))
            ),
            "{err:?}"
        );
        let verbs = received.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!verbs.contains(&String::from("AUTH")), "{verbs:?}");

        let (server, received) = serve();
        let client = SmtpClient::new(config(&server, true), &mut SecretResolver::new());
        drop(client.unwrap());
        let verbs = received.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(verbs.contains(&String::from("AUTH")), "{verbs:?}");
    }
}
