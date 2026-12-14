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
use io_free::buffer::ReadBuffers;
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
use io_net::connect::NetProfile;
use io_net_std::view::NetView;
use io_sasl::mechanism::Sasl;
use pimalaya_config::secret::{Secret, SecretResolver};
use url::Url;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config, imap::ImapConfig},
    error::ErrorCode,
    imap::id::resolve_auto_id_params,
    net::{self, NetBackend},
    secret,
    server::parse_server,
};

/// The size each read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: a response may reach
/// io-imap's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * IMAP_MAX_MESSAGE_LEN;

/// A live IMAP session, its capabilities and the sort fallback policy.
pub struct ImapClient {
    /// The catalogue the session runs on.
    pub app: App<'static>,
    /// The session, a handle into the catalogue's net module.
    pub session: ImapSession,
    /// How the session connected, which a send filing its copy reopens
    /// nothing with.
    #[cfg(feature = "smtp")]
    pub transport: ImapSessionTransport,
    capabilities: Vec<Capability<'static>>,
    sort_fallback: Option<bool>,
}

impl ImapClient {
    /// Resolves the credentials of `config` into `secrets`, then opens the
    /// session with the settings of the `imap` block alone.
    ///
    /// A send filing its copy here adds the [`net::SMTP`] profile to the
    /// catalogue's net module at the send (`NetHostStd::profile_add`).
    pub fn new(config: ImapConfig, secrets: &mut SecretResolver) -> Result<Self> {
        secret::resolve(secrets, imap_secrets(&config)?)?;
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &config.tls,
            proxy: config.proxy.as_ref(),
        };
        let view = net::view([backend], secrets)?;
        Self::open(view, config, secrets)
    }

    /// Opens the connection with the default profile of `view`, logging in
    /// with the credentials `secrets` resolved.
    ///
    /// A `unix://` sirup socket greets with PREAUTH, so it negotiates no
    /// SASL. The session offers the block's ALPN protocols, none when the
    /// list is empty.
    pub fn open(view: NetView, config: ImapConfig, secrets: &SecretResolver) -> Result<Self> {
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
        advertises_thread(&self.capabilities, algorithm)
    }
}

/// Whether `capabilities` advertise RFC 5256 THREAD with `algorithm`.
fn advertises_thread(capabilities: &[Capability<'_>], algorithm: &ThreadingAlgorithm<'_>) -> bool {
    capabilities.iter().any(|capability| {
        matches!(capability, Capability::Thread(advertised) if advertised == algorithm)
    })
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
    use anyhow::Error;
    use io_imap::{
        client::error::ImapClientError,
        send::{ImapCommandError, ImapCommandFailure, ImapStatusError},
        types::{
            extensions::thread::ThreadingAlgorithm,
            response::{Capability, Code, CodeOther, StatusKind},
        },
    };

    use crate::{
        error::{self, ErrorCode},
        imap::client::{advertises_thread, default_sort_fallback},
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

    #[test]
    fn thread_support_follows_the_advertised_algorithms() {
        let advertised = capabilities("IMAP4rev1 THREAD=REFERENCES");

        assert!(advertises_thread(
            &advertised,
            &ThreadingAlgorithm::References
        ));
        assert!(!advertises_thread(
            &advertised,
            &ThreadingAlgorithm::OrderedSubject
        ));
        assert!(!advertises_thread(
            &capabilities("IMAP4rev1"),
            &ThreadingAlgorithm::References
        ));
    }
}
