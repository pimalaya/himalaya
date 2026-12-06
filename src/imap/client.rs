//! # IMAP client
//!
//! The wrapper around the IMAP session every IMAP-specific
//! subcommand receives.
//!
//! The dispatch layer opens the session up front and hands the ready
//! wrapper down, the merged [`Account`] riding along as a sibling
//! argument.

use std::ops::{Deref, DerefMut};

use anyhow::{Result, anyhow};
use io_imap::{
    client::{ImapClientError, default_port},
    has_imap_capability,
    session::ImapSessionOpenOptions,
    types::{
        extensions::thread::ThreadingAlgorithm,
        response::{Capability, Code},
    },
};
use io_sasl::mechanism::Sasl;
use pimalaya_config::secret::SecretResolver;
use url::Url;

use crate::{
    account::context::Account,
    config::{AccountConfig, Config, imap::ImapConfig, proxy::ProxyConfig},
    error::ErrorCode,
    imap::{host::ImapHost, id::resolve_auto_id_params},
    server::parse_server,
};

/// A live IMAP session, its capabilities and the sort fallback policy.
pub struct ImapClient {
    inner: ImapHost,
    capabilities: Vec<Capability<'static>>,
    sort_fallback: Option<bool>,
}

impl ImapClient {
    /// Opens the connection and authenticates, caching the capabilities
    /// the handshake reported.
    ///
    /// A `unix://` sirup socket greets with PREAUTH, so it negotiates no SASL.
    pub fn new(config: ImapConfig, resolver: &mut SecretResolver) -> Result<Self> {
        let sort_fallback = config.sort.fallback;
        let tls = config.tls.into_tls(config.alpn)?;
        let auto_id = resolve_auto_id_params(&config.id)?;
        let server = parse_imap_server(&config.server)?;
        let sasl: Option<Sasl> = match config.sasl {
            Some(_) if server.scheme() == "unix" => None,
            Some(cfg) => {
                let host = server
                    .host_str()
                    .ok_or_else(|| anyhow!("Cannot derive host from IMAP server `{server}`"))?;
                let port = server.port().unwrap_or(default_port(server.scheme()));
                Some(cfg.try_into_sasl(host, port, resolver)?)
            }
            None => None,
        };
        let proxy = ProxyConfig::resolve(config.proxy, resolver)?;
        let session = ImapSessionOpenOptions {
            starttls: config.starttls,
            auto_id,
            sasl_ir: config.sasl_ir,
            allow_cleartext_auth: config.allow_cleartext_auth,
            ..Default::default()
        };
        let (inner, capabilities) = ImapHost::connect(&server, tls, proxy, sasl, session)?;
        Ok(Self {
            inner,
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

impl Deref for ImapClient {
    type Target = ImapHost;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for ImapClient {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

/// Opens the IMAP session of an already-resolved account, returning it
/// beside the merged [`Account`].
///
/// Bails when the account declares no `[imap]` block.
pub fn build_imap_client(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, ImapClient)> {
    let imap_config = account_config
        .imap
        .take()
        .ok_or_else(|| anyhow!("IMAP config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = ImapClient::new(imap_config, &mut SecretResolver::new())?;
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
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use anyhow::Error;
    use io_imap::{
        client::ImapClientError,
        rfc3501::{copy::ImapMessageCopyError, create::ImapMailboxCreateError},
        send::ImapStatusError,
        session::ImapSessionOpenError,
        types::response::{Capability, Code, CodeOther, StatusKind},
    };
    use pimalaya_config::secret::SecretResolver;

    use crate::{
        config::imap::ImapConfig,
        error::{self, ErrorCode},
        imap::client::{ImapClient, default_sort_fallback},
    };

    fn refused(code: Code<'static>) -> ImapStatusError {
        ImapStatusError {
            kind: StatusKind::No,
            code: Some(code),
            text: String::from("refused"),
        }
    }

    /// A `NOPERM` or `OVERQUOTA` refusal codes the whole command through
    /// its context; any other stays uncoded.
    #[test]
    fn a_refusal_naming_its_reason_is_coded() {
        let noperm = Code::Other(CodeOther::unvalidated(b"NOPERM".as_slice()));
        let err = Error::from(ImapClientError::MailboxCreate(ImapMailboxCreateError::No(
            refused(noperm),
        )))
        .context("Create IMAP mailbox `X`");
        assert_eq!(error::code(&err), Some(ErrorCode::PermissionDenied));

        let err = Error::from(ImapClientError::MessageCopy(ImapMessageCopyError::No(
            refused(Code::OverQuota),
        )));
        assert_eq!(error::code(&err), Some(ErrorCode::QuotaExceeded));

        let err = Error::from(ImapClientError::MessageCopy(ImapMessageCopyError::No(
            refused(Code::TryCreate),
        )));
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

    /// Serves one IMAP session answering every command `OK`, sending the
    /// lines it received once the client hung up.
    fn serve() -> (String, mpsc::Receiver<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (done, received) = mpsc::channel();

        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut out = stream;
            write!(out, "* OK [CAPABILITY IMAP4rev1 AUTH=PLAIN SASL-IR] hi\r\n").unwrap();

            let mut lines = Vec::new();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let tag = line.split(' ').next().unwrap_or_default().to_owned();
                let verb = line.split(' ').nth(1).unwrap_or_default().trim().to_owned();
                if verb == "CAPABILITY" {
                    let _ = write!(out, "* CAPABILITY IMAP4rev1\r\n");
                }

                lines.push(verb);
                line.clear();
                let _ = write!(out, "{tag} OK done\r\n");
            }

            let _ = done.send(lines);
        });

        (format!("imap://{addr}"), received)
    }

    /// A password goes over a cleartext `imap://` connection only when
    /// `imap.allow-cleartext-auth` opts in, refused unsent otherwise.
    #[test]
    fn a_password_goes_in_cleartext_only_when_allowed() {
        let config = |server: &str, allowed: bool| -> ImapConfig {
            toml::from_str(&format!(
                "server = \"{server}\"\n\
                 allow-cleartext-auth = {allowed}\n\
                 sasl.plain.username = \"alice\"\n\
                 sasl.plain.password.raw = \"secret\"\n"
            ))
            .unwrap()
        };

        let (server, received) = serve();
        let err = ImapClient::new(config(&server, false), &mut SecretResolver::new())
            .err()
            .unwrap();
        let refused = err.downcast_ref::<ImapClientError>();
        assert!(
            matches!(
                refused,
                Some(ImapClientError::SessionOpen(
                    ImapSessionOpenError::CleartextAuth(_)
                ))
            ),
            "{err:?}"
        );
        let lines = received.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!lines.contains(&String::from("AUTHENTICATE")), "{lines:?}");

        let (server, received) = serve();
        let client = ImapClient::new(config(&server, true), &mut SecretResolver::new());
        drop(client.unwrap());
        let lines = received.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(lines.contains(&String::from("AUTHENTICATE")), "{lines:?}");
    }
}
