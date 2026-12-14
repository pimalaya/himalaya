//! # Gmail client
//!
//! The Gmail session every Gmail-specific subcommand receives: the
//! catalogue it runs io-gmail's commands on ([`GmailRun`]) and the
//! session they are lent, holding the connections, the credential and the
//! mailbox owner.
//!
//! The unified API covers the operations every mail backend names, where
//! the `gmail` command reaches for the full REST surface through this
//! wrapper.
//!
//! [`GmailRun`]: io_gmail::v1::client::GmailRun

use anyhow::{Result, anyhow};
use io_free::{buffer::ReadBuffers, run::Run};
use io_gmail::v1::{
    batch::{GmailBatchRequest, GmailBatchResponse, gmail_batch},
    client::GmailSession,
    history_poll::GmailHistoryPollError,
    send::{GmailApiError, GmailSendError, gmail_api_url, gmail_request, gmail_send},
};
use io_http::{
    rfc3986::query::http_query_serialize, rfc9110::request::HttpRequest,
    rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN,
};
use io_net::connect::NetProfile;
use pimalaya_config::secret::SecretResolver;
use secrecy::{ExposeSecret, SecretString};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use url::Url;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config, gmail::GmailConfig},
    error::{ErrorCode, mailbox_not_found},
    net::{self, NetBackend},
    refusal::Refusal,
    secret,
    unified::email::mailbox::{MailboxIndex, MailboxRole},
};

/// The size the read buffers start at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: past the largest head.
///
/// A head too long fails in its coroutine before the buffer is full; a
/// body moves out as it is read and never needs it.
const READ_BUFFER_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// One page of a Gmail listing as Gmail sent it, its cursor lifted out.
pub struct GmailRawPage {
    /// The items of the page, each as Gmail sent it.
    pub items: Vec<Value>,
    /// The other keys of the page, such as `resultSizeEstimate` or
    /// `historyId`.
    pub rest: Map<String, Value>,
    /// Gmail's `nextPageToken`, `None` on the last page.
    pub next_page: Option<String>,
}

/// A live Gmail client and the label index it caches.
pub struct GmailClient {
    /// The catalogue the commands run on.
    pub app: App<'static>,
    /// The connections, the credential and the mailbox owner.
    pub session: GmailSession,
    /// The labels [`Self::resolve_mailbox_id`] maps names and roles
    /// through, fetched once and cached for the client's lifetime.
    label_index: Option<MailboxIndex>,
}

impl GmailClient {
    /// Builds the client of the Gmail REST API with the configured bearer
    /// credential and user id; the connection opens at the first request.
    ///
    /// The token and the proxy password go through `secrets`, so an
    /// account naming one command here and in another block spawns it
    /// once.
    pub fn new(config: GmailConfig, secrets: &mut SecretResolver) -> Result<Self> {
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
        let mut session = GmailSession::new(SecretString::from(http_auth));
        session.user_id = config.user_id;
        session.layer.alpn = config.alpn;

        Ok(Self {
            app,
            session,
            label_index: None,
        })
    }

    /// Maps a label id, name or role onto its opaque Gmail label id.
    ///
    /// It lives here so every backend method stays a pure id consumer.
    /// A value naming no label is refused, Gmail taking no label by any
    /// other name.
    pub fn resolve_mailbox_id(&mut self, mailbox: &str) -> Result<String> {
        resolve_label(self.label_index()?, mailbox)
    }

    /// The id of the label carrying `role`, `None` when none does.
    pub fn role_mailbox_id(&mut self, role: &MailboxRole) -> Result<Option<String>> {
        self.label_index()?.with_role(role)
    }

    /// Drops the cached labels, so the next lookup sees a label created,
    /// renamed or deleted since.
    pub fn forget_mailboxes(&mut self) {
        self.label_index = None;
    }

    /// Sends `request` and reads its JSON answer.
    pub fn send<T: DeserializeOwned>(&mut self, request: HttpRequest) -> Result<T, GmailSendError> {
        let Self { app, session, .. } = self;
        app.run(|io| session.run(io, async move |http, _, _| gmail_send(http, request).await))
    }

    /// Sends `requests` as one call of Gmail's batch endpoint, one answer
    /// per request.
    pub fn batch<T: DeserializeOwned>(
        &mut self,
        requests: &[GmailBatchRequest],
    ) -> Result<Vec<GmailBatchResponse<T>>, GmailSendError> {
        let Self { app, session, .. } = self;
        app.run(|io| {
            session.run(io, async move |http, auth, _| {
                gmail_batch(http, auth, requests).await
            })
        })
    }

    /// One page of `users/<user>/<collection>` as Gmail sent it, its
    /// `nextPageToken` taken out as the cursor.
    ///
    /// The items are `[]` when Gmail leaves the key out of an empty page.
    pub fn raw_list<P: Serialize>(&mut self, collection: &str, params: &P) -> Result<GmailRawPage> {
        let pairs = http_query_serialize(params).map_err(GmailSendError::from)?;
        self.raw_list_at(&[collection], collection, pairs)
    }

    /// [`Self::raw_list`] at `users/<user>/<path>` with items under
    /// `collection`, for the settings listings whose path and key differ.
    pub fn raw_list_at(
        &mut self,
        path: &[&str],
        collection: &str,
        pairs: Vec<(String, String)>,
    ) -> Result<GmailRawPage> {
        let page = self.raw_get_with(path, pairs)?;
        Ok(raw_page(page, collection))
    }

    /// The resource at `users/<user>/<path>`, as Gmail sent it.
    pub fn raw_get(&mut self, path: &[&str]) -> Result<Map<String, Value>> {
        self.raw_get_with(path, Vec::new())
    }

    /// The resource at `users/<user>/<path>`, queried by `pairs`, as Gmail
    /// sent it.
    pub fn raw_get_with(
        &mut self,
        path: &[&str],
        pairs: Vec<(String, String)>,
    ) -> Result<Map<String, Value>> {
        let url = raw_url(&self.session.user_id, path, pairs)?;
        self.raw_get_at(url)
    }

    /// The resource at `url`, as Gmail sent it.
    pub fn raw_get_at(&mut self, url: Url) -> Result<Map<String, Value>> {
        let request = gmail_request(&self.session.http_auth, "GET", url)?;
        Ok(self.send(request)?)
    }

    fn label_index(&mut self) -> Result<&MailboxIndex> {
        if self.label_index.is_none() {
            let labels = self.list_mailboxes(false)?.value;
            self.label_index = Some(MailboxIndex(labels));
        }

        Ok(self.label_index.get_or_insert_default())
    }
}

/// The URL of `users/<user>/<path>`, queried by `pairs`.
pub(crate) fn raw_url(
    user: &str,
    path: &[&str],
    pairs: Vec<(String, String)>,
) -> Result<Url, GmailSendError> {
    let mut segments = vec!["users", user];
    segments.extend_from_slice(path);

    let mut url = gmail_api_url(&segments)?;
    if !pairs.is_empty() {
        url.query_pairs_mut().extend_pairs(pairs);
    }

    Ok(url)
}

/// The page Gmail sent as `page`, its items under `collection` (`[]` when
/// Gmail leaves the key out) and its `nextPageToken` lifted out.
pub(crate) fn raw_page(mut page: Map<String, Value>, collection: &str) -> GmailRawPage {
    let next_page = match page.remove("nextPageToken") {
        Some(Value::String(token)) => Some(token),
        _ => None,
    };
    let items = match page.remove(collection) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };

    GmailRawPage {
        items,
        rest: page,
        next_page,
    }
}

/// The id of the label `mailbox` names in `index` by id, name or role; a
/// value naming no label is refused.
fn resolve_label(index: &MailboxIndex, mailbox: &str) -> Result<String> {
    let id = index.resolve(mailbox)?;

    if !index.0.iter().any(|label| label.id == id) {
        return Err(mailbox_not_found(format!(
            "Gmail has no label `{mailbox}`, by id, name or role"
        )));
    }

    Ok(id)
}

/// Opens the Gmail client of an already-resolved account, returning it
/// beside the merged [`Account`].
///
/// Bails when the account declares no `[gmail]` block.
pub fn build_gmail_client(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, GmailClient)> {
    let gmail_config = account_config
        .gmail
        .take()
        .ok_or_else(|| anyhow!("Gmail config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = GmailClient::new(gmail_config, &mut SecretResolver::new())?;
    Ok((account, client))
}

/// The code of a Gmail refusal in an error chain, as [`refusal_of`] reads
/// it.
pub(crate) fn refusal_code(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorCode> {
    refusal_of(send_error(cause)?.api()?)
}

/// The Gmail exchange error `cause` is, a history poll round's included.
///
/// The round's variant is transparent, so the chain never shows that
/// exchange error as a cause of its own.
fn send_error<'a>(cause: &'a (dyn std::error::Error + 'static)) -> Option<&'a GmailSendError> {
    match cause.downcast_ref::<GmailHistoryPollError>() {
        Some(GmailHistoryPollError::Send(err)) => Some(err),
        Some(_) => None,
        None => cause.downcast_ref::<GmailSendError>(),
    }
}

/// The code of what Gmail refused: a rate limit (429, or a 403 naming one)
/// or the daily quota is `rate-limited`, another 403 `permission-denied`.
pub(crate) fn refusal_of(err: &GmailApiError) -> Option<ErrorCode> {
    if err.is_rate_limited() || is_daily_limit(err) {
        Some(ErrorCode::RateLimited)
    } else if err.status == 403 {
        Some(ErrorCode::PermissionDenied)
    } else {
        None
    }
}

/// Whether Google refused the daily quota, by reason or message; the
/// unauthenticated daily limit aside, which a missing credential meets.
fn is_daily_limit(err: &GmailApiError) -> bool {
    let text: String = err
        .message
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let named = text.contains("dailylimit") || text.contains("perday");

    err.has_reason("dailyLimitExceeded") || (named && !text.contains("unauthenticated"))
}

/// The refusal of a Gmail error in a chain: status, first reason (else the
/// canonical status) and message.
pub(crate) fn refusal(cause: &(dyn std::error::Error + 'static)) -> Option<Refusal> {
    let err = send_error(cause)?.api()?;
    let reason = err.reasons.first().or(err.google_status.as_ref());

    Some(Refusal {
        status: Some(err.status),
        reason: reason.cloned(),
        message: err.message.clone(),
        code: None,
        retry_after: err.retry_after.map(|delay| delay.as_secs()),
    })
}

#[cfg(test)]
mod tests {
    use anyhow::Error;
    use io_gmail::v1::send::{GmailApiError, GmailSendError};

    use crate::error::{self, ErrorCode};

    fn refused(status: u16, reason: &str) -> Error {
        let err = GmailApiError {
            status,
            message: String::from("Refused"),
            reasons: vec![reason.into()],
            ..Default::default()
        };
        let err = GmailSendError::Api(Box::new(err));
        Error::from(err).context("Cannot list Gmail labels")
    }

    /// A rate limit codes `rate-limited`, another 403 `permission-denied`,
    /// the rest uncoded.
    #[test]
    fn a_whole_refusal_is_coded() {
        let code = |status, reason| error::code(&refused(status, reason));

        assert_eq!(code(429, "rateLimitExceeded"), Some(ErrorCode::RateLimited));
        assert_eq!(
            code(403, "userRateLimitExceeded"),
            Some(ErrorCode::RateLimited)
        );
        assert_eq!(
            code(403, "insufficientPermissions"),
            Some(ErrorCode::PermissionDenied)
        );
        assert_eq!(code(500, "backendError"), None);
    }

    /// A daily quota is a rate limit as the family codes it, though
    /// waiting a minute does not lift it, where it was `permission-denied`.
    #[test]
    fn a_daily_limit_is_rate_limited() {
        let code = |status, reason| error::code(&refused(status, reason));

        assert_eq!(
            code(403, "dailyLimitExceeded"),
            Some(ErrorCode::RateLimited)
        );
    }

    /// A history poll round refused reads as the exchange it wraps: both
    /// variants are transparent, so the chain never shows that exchange.
    #[test]
    fn a_history_poll_refusal_is_coded_and_read() {
        use io_gmail::v1::history_poll::GmailHistoryPollError;

        use crate::{gmail::client::refusal, refusal::refusal_of};

        let err = GmailApiError {
            status: 429,
            message: String::from("Refused"),
            reasons: vec![String::from("rateLimitExceeded")],
            ..Default::default()
        };
        let err = GmailHistoryPollError::Send(GmailSendError::Api(Box::new(err)));
        let err = Error::from(err).context("Cannot poll");

        assert_eq!(error::code(&err), Some(ErrorCode::RateLimited));
        let refusal = refusal_of(&[refusal], &err).expect("refusal read");
        assert_eq!(refusal.status, Some(429));
        assert_eq!(refusal.reason.as_deref(), Some("rateLimitExceeded"));
    }

    /// A label named by no id, name nor role is `mailbox-not-found`; one
    /// named by its name resolves to its id.
    #[test]
    fn a_missing_label_is_coded() {
        use crate::{
            gmail::client::resolve_label,
            unified::email::mailbox::{Mailbox, MailboxIndex},
        };

        let work = Mailbox {
            id: String::from("Label_1"),
            name: String::from("Work"),
            role: None,
            total: None,
            unread: None,
        };
        let index = MailboxIndex(vec![work]);

        assert_eq!(resolve_label(&index, "Work").unwrap(), "Label_1");

        let err = resolve_label(&index, "Nope").unwrap_err();
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MailboxNotFound), "{err}");
    }

    /// A resource path joins `gmail/v1/users/<user>/`, each segment
    /// encoded, its query pairs after it.
    #[test]
    fn a_resource_url_joins_the_user_and_its_query() {
        use crate::gmail::client::raw_url;

        let url = raw_url("me", &["settings", "sendAs", "a b@x.org"], Vec::new()).unwrap();
        assert_eq!(
            url.as_str(),
            "https://gmail.googleapis.com/gmail/v1/users/me/settings/sendAs/a%20b@x.org"
        );

        let pairs = vec![(String::from("format"), String::from("minimal"))];
        let url = raw_url("me", &["threads", "t1"], pairs).unwrap();
        assert_eq!(url.path(), "/gmail/v1/users/me/threads/t1");
        assert_eq!(url.query(), Some("format=minimal"));
    }

    /// A page keeps its items under their key, `[]` when Gmail leaves the
    /// key out, its `nextPageToken` lifted out and the rest kept.
    #[test]
    fn a_page_lifts_its_token_and_keeps_the_rest() {
        use serde_json::json;

        use crate::gmail::client::raw_page;

        let message = json!({"id": "m1", "x-vendor": 1});
        let sent = json!({"messages": [message], "nextPageToken": "p2", "resultSizeEstimate": 3});
        let page = raw_page(sent.as_object().unwrap().clone(), "messages");
        assert_eq!(page.items, [message]);
        assert_eq!(page.next_page.as_deref(), Some("p2"));
        assert_eq!(
            page.rest,
            *json!({"resultSizeEstimate": 3}).as_object().unwrap()
        );

        let page = raw_page(
            json!({"resultSizeEstimate": 0})
                .as_object()
                .unwrap()
                .clone(),
            "messages",
        );
        assert!(page.items.is_empty());
        assert_eq!(page.next_page, None);
    }
}
