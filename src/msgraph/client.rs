//! # Microsoft Graph client
//!
//! The Graph session every Graph-specific subcommand receives: the
//! catalogue it runs io-msgraph's commands on ([`MsgraphRun`]) and the
//! session those commands are lent, holding the connections, the
//! credential and the mailbox owner.
//!
//! The unified API covers the operations every mail backend names, where
//! the `msgraph` command reaches for the Graph mail surface through this
//! wrapper.
//!
//! [`MsgraphRun`]: io_msgraph::v1::client::MsgraphRun

use anyhow::{Result, anyhow};
use io_free::{buffer::ReadBuffers, run::Run};
use io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN;
use io_msgraph::v1::{
    client::MsgraphSession,
    page::{MsgraphPage, msgraph_page_get},
    send::{
        MSGRAPH_API_BASE, MsgraphRequest, MsgraphSendError, MsgraphSendOutput, msgraph_send,
        path_segment, user_path,
    },
};
use io_net::connect::NetProfile;
use pimalaya_config::secret::SecretResolver;
use secrecy::{ExposeSecret, SecretString};
use serde::de::DeserializeOwned;
use serde_json::Value;
use url::Url;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config, msgraph::MsgraphConfig},
    error::ErrorCode,
    net::{self, NetBackend},
    refusal::Refusal,
    secret,
};

/// The size the read buffers start at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: past the largest head.
///
/// A head too long fails in its coroutine before the buffer is full; a
/// body moves out as it is read and never needs it.
const READ_BUFFER_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// A live Microsoft Graph client.
pub struct MsgraphClient {
    /// The catalogue the commands run on.
    pub app: App<'static>,
    /// The connections, the credential and the mailbox owner.
    pub session: MsgraphSession,
}

impl MsgraphClient {
    /// Builds the client of `https://graph.microsoft.com` with the
    /// configured bearer credential and user id.
    ///
    /// The connection opens at the first request. The token and the proxy
    /// password go through `secrets`, a command run once per account.
    pub fn new(config: MsgraphConfig, secrets: &mut SecretResolver) -> Result<Self> {
        let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
        secret::resolve(secrets, [&config.auth.token].into_iter().chain(password))?;

        let token = secret::get(secrets, &config.auth.token)?;
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &config.tls,
            proxy: config.proxy.as_ref(),
        };
        let view = net::view([backend], secrets)?;

        let mut app = App::open(view);
        app.buffers = ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT);

        let http_auth = format!("Bearer {}", token.expose_secret());
        let mut session = MsgraphSession::new(SecretString::from(http_auth));
        session.user_id = config.user_id;
        session.layer.alpn = config.alpn;

        Ok(Self { app, session })
    }

    /// Sends a request built with [`MsgraphRequest`] and parses its JSON
    /// response into `T`.
    pub fn raw<T: DeserializeOwned>(
        &mut self,
        request: MsgraphRequest,
    ) -> Result<MsgraphSendOutput<T>, MsgraphSendError> {
        let Self { app, session } = self;
        app.run(|io| {
            session.run(io, async move |http, _, _| {
                msgraph_send(http, request).await
            })
        })
    }

    /// Gets the page of `T` an `@odata.nextLink` or an `@odata.deltaLink`
    /// names, asking for at most `max_page_size` items when given.
    pub fn page_get<T: DeserializeOwned>(
        &mut self,
        link: &str,
        max_page_size: Option<u32>,
    ) -> Result<MsgraphSendOutput<MsgraphPage<T>>, MsgraphSendError> {
        let Self { app, session } = self;
        app.run(|io| {
            session.run(io, async move |http, auth, _| {
                msgraph_page_get(http, auth, link, max_page_size).await
            })
        })
    }

    /// The resource at `segments` under the mailbox owner, each segment
    /// percent-encoded, as Graph sent it.
    pub fn raw_get(&mut self, segments: &[&str]) -> Result<Value> {
        let url = raw_get_url(&self.session.user_id, segments)?;
        let request = MsgraphRequest::get(&self.session.http_auth, url);
        Ok(self.raw(request)?.response)
    }
}

/// Opens the Microsoft Graph client for a resolved account, refusing one
/// without a `[msgraph]` block.
pub fn build_msgraph_client(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, MsgraphClient)> {
    let msgraph_config = account_config
        .msgraph
        .take()
        .ok_or_else(|| anyhow!("Microsoft Graph config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = MsgraphClient::new(msgraph_config, &mut SecretResolver::new())?;
    Ok((account, client))
}

/// The URL of the resource at `segments` under the mailbox of `user`, each
/// segment percent-encoded.
fn raw_get_url(user: &str, segments: &[&str]) -> Result<Url> {
    let mut path = user_path(user)?;
    for segment in segments {
        path.push('/');
        path.push_str(&path_segment(segment)?);
    }

    Ok(Url::parse(MSGRAPH_API_BASE)?.join(&path)?)
}

/// The code of a Graph refusal in an error chain, as [`refusal_of`] reads
/// it.
pub(crate) fn refusal_code(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorCode> {
    let err = cause.downcast_ref::<MsgraphSendError>()?;
    let err = err.api()?;

    refusal_of(err.status, &err.code)
}

/// The code of what Graph refused, by status and `error.code`, a quota
/// code winning over the status.
pub(crate) fn refusal_of(status: u16, code: &str) -> Option<ErrorCode> {
    match (status, code) {
        (_, "ErrorQuotaExceeded") | (507, _) => Some(ErrorCode::QuotaExceeded),
        (429, _) => Some(ErrorCode::RateLimited),
        (403, _) => Some(ErrorCode::PermissionDenied),
        _ => None,
    }
}

/// The refusal of a Graph error in a chain, for the `msgraph` commands:
/// the status, `error.code` and `error.message` of what Graph answered.
pub(crate) fn refusal(cause: &(dyn std::error::Error + 'static)) -> Option<Refusal> {
    let err = cause.downcast_ref::<MsgraphSendError>()?;
    let err = err.api()?;

    Some(Refusal {
        status: Some(err.status),
        reason: Some(err.code.clone()).filter(|code| !code.is_empty()),
        message: err.message.clone(),
        code: None,
        retry_after: err.retry_after.map(|delay| delay.as_secs()),
    })
}

#[cfg(test)]
mod tests {
    use anyhow::Error;
    use io_msgraph::v1::send::{MsgraphApiError, MsgraphSendError};

    use crate::{
        error::{self, ErrorCode},
        msgraph::client::{raw_get_url, refusal, refusal_code},
    };

    fn refused(status: u16, code: &str) -> MsgraphSendError {
        MsgraphApiError {
            status,
            code: code.into(),
            ..Default::default()
        }
        .into()
    }

    /// A whole refusal is coded through the context a command adds, a
    /// throttling 429 being `rate-limited`.
    #[test]
    fn a_whole_refusal_is_coded() {
        let code = |status, code| {
            let err = refused(status, code);
            error::code(&Error::from(err).context("Cannot list Graph messages"))
        };

        assert_eq!(
            code(429, "MailboxConcurrency"),
            Some(ErrorCode::RateLimited)
        );
        assert_eq!(
            code(403, "ErrorAccessDenied"),
            Some(ErrorCode::PermissionDenied)
        );
        assert_eq!(
            code(403, "ErrorQuotaExceeded"),
            Some(ErrorCode::QuotaExceeded)
        );
        assert_eq!(
            code(507, "ErrorInternalServerError"),
            Some(ErrorCode::QuotaExceeded)
        );
        assert_eq!(code(500, "ErrorInternalServerError"), None);
    }

    /// A resource path joins `v1.0/<user>/`, each segment encoded.
    #[test]
    fn a_resource_url_joins_the_user_its_segments_encoded() {
        let url = raw_get_url("me", &["mailFolders", "F1"]).unwrap();
        assert_eq!(
            url.as_str(),
            "https://graph.microsoft.com/v1.0/me/mailFolders/F1"
        );

        let url = raw_get_url("me", &["messages", "a/b c"]).unwrap();
        assert_eq!(url.path(), "/v1.0/me/messages/a%2Fb%20c");

        let url = raw_get_url("me", &[]).unwrap();
        assert_eq!(url.path(), "/v1.0/me");
    }

    /// A request Graph refuses reads as its refusal, status, `error.code`
    /// and `error.message`, coded as a failure would be.
    #[test]
    fn a_refused_request_reads_as_its_refusal() {
        let err = MsgraphSendError::from(MsgraphApiError {
            status: 403,
            code: "ErrorAccessDenied".into(),
            message: "Access is denied.".into(),
            ..Default::default()
        });

        let read = refusal(&err).expect("refusal read");
        assert_eq!(read.status, Some(403));
        assert_eq!(read.reason.as_deref(), Some("ErrorAccessDenied"));
        assert_eq!(read.message, "Access is denied.");
        assert_eq!(refusal_code(&err), Some(ErrorCode::PermissionDenied));
    }
}
