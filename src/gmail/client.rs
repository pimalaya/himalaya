//! # Gmail client
//!
//! The wrapper around Himalaya's HTTP host every Gmail-specific subcommand
//! receives, plus the credential helper the unified client and the account
//! checker take. The host implements io-gmail's [`GmailClientMethods`]
//! over the credential and the mailbox owner of its [`GmailContext`].
//!
//! The unified API covers the operations every mail backend names, where
//! the `gmail` command reaches for the full REST surface through this
//! wrapper.

use std::{
    future::Future,
    ops::{Deref, DerefMut},
    pin::pin,
};

use anyhow::{Result, anyhow};
use io_gmail::v1::{
    client::{GmailClient as GmailClientMethods, GmailClientError, IO},
    history_poll::GmailHistoryPollError,
    send::{GmailApiError, GmailSendError, gmail_api_url, gmail_request, gmail_send},
};
use io_http::rfc3986::query::http_query_serialize;
use pimalaya_config::secret::SecretResolver;
use pimalaya_stream::{proxy::Proxy, tls::Tls};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::{
    account::context::Account,
    config::{
        AccountConfig, Config,
        gmail::{GmailAuthConfig, GmailConfig},
        proxy::ProxyConfig,
    },
    error::{ErrorCode, mailbox_not_found},
    http::HttpHost,
    refusal::Refusal,
    unified::email::mailbox::{MailboxIndex, MailboxRole},
};

/// Himalaya's HTTP host serving Gmail.
pub type GmailHost = HttpHost<GmailContext>;

/// What io-gmail's client trait reads off the host.
pub struct GmailContext {
    /// The `Authorization` header value every request carries (`Bearer
    /// <token>`).
    pub http_auth: SecretString,
    /// The owner of the mailbox the requests target (usually `me`).
    pub user_id: String,
}

impl GmailClientMethods for GmailHost {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, GmailClientError>
    where
        F: Future<Output = Result<T, E>>,
        GmailClientError: From<E>,
    {
        let coroutine = pin!(coroutine);
        Ok(self.pump(coroutine)?)
    }

    fn http_auth(&self) -> &SecretString {
        &self.context.http_auth
    }

    fn user_id(&self) -> &str {
        &self.context.user_id
    }
}

impl GmailHost {
    /// A host sending the bearer `token` for the mailbox of `user_id`.
    pub fn connect(token: &SecretString, user_id: String, tls: Tls, proxy: Proxy) -> Self {
        let context = GmailContext {
            http_auth: SecretString::from(format!("Bearer {}", token.expose_secret())),
            user_id,
        };

        Self::new(tls, proxy, context)
    }
}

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
    inner: GmailHost,
    /// The labels [`Self::resolve_mailbox_id`] maps names and roles
    /// through, fetched once and cached for the client's lifetime.
    label_index: Option<MailboxIndex>,
}

impl GmailClient {
    /// Builds the client of the Gmail REST API with the configured bearer
    /// credential and user id; the connection opens at the first request.
    pub fn new(config: GmailConfig) -> Result<Self> {
        let mut resolver = SecretResolver::new();
        let token = gmail_token(config.auth, &mut resolver)?;
        let tls = config.tls.into_tls(config.alpn)?;
        let proxy = ProxyConfig::resolve(config.proxy, &mut resolver)?;
        let inner = GmailHost::connect(&token, config.user_id, tls, proxy);

        Ok(Self {
            inner,
            label_index: None,
        })
    }

    /// Maps a label id, name or role onto its opaque Gmail label id.
    ///
    /// It lives here so every backend method stays a pure id consumer.
    /// A value naming no label is refused, Gmail taking no label by any
    /// other name.
    pub fn resolve_mailbox_id(&mut self, mailbox: &str) -> Result<String> {
        let index = self.label_index()?;
        let id = index.resolve(mailbox)?;

        if !index.0.iter().any(|label| label.id == id) {
            return Err(mailbox_not_found(format!(
                "Gmail has no label `{mailbox}`, by id, name or role"
            )));
        }

        Ok(id)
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
        let mut rest = self.raw_get_with(path, pairs)?;

        let next_page = match rest.remove("nextPageToken") {
            Some(Value::String(token)) => Some(token),
            _ => None,
        };
        let items = match rest.remove(collection) {
            Some(Value::Array(items)) => items,
            _ => Vec::new(),
        };

        Ok(GmailRawPage {
            items,
            rest,
            next_page,
        })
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
        let user = self.context.user_id.clone();
        let mut segments = vec!["users", user.as_str()];
        segments.extend_from_slice(path);

        let mut url = gmail_api_url(&segments)?;
        if !pairs.is_empty() {
            url.query_pairs_mut().extend_pairs(pairs);
        }

        let request = gmail_request(&self.context.http_auth, "GET", url)?;
        Ok(self.run(gmail_send(IO, request))?)
    }

    fn label_index(&mut self) -> Result<&MailboxIndex> {
        if self.label_index.is_none() {
            let labels = self.list_mailboxes(false)?.value;
            self.label_index = Some(MailboxIndex(labels));
        }

        Ok(self.label_index.get_or_insert_default())
    }
}

#[cfg(test)]
impl GmailClient {
    /// A client over `script`, sending the token `token` for the mailbox
    /// `me`, its labels not fetched yet.
    pub(crate) fn over(script: crate::http_script::Script) -> Self {
        let context = GmailContext {
            http_auth: SecretString::from("Bearer token"),
            user_id: String::from("me"),
        };

        Self {
            inner: HttpHost::scripted(script, context),
            label_index: None,
        }
    }

    /// A client whose requests are answered by the JSON `bodies`, in
    /// order, beside the requests it sends.
    pub(crate) fn scripted(
        bodies: &[Value],
    ) -> (Self, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let bodies = bodies
            .iter()
            .map(|body| crate::http_script::ok("application/json", &body.to_string()));
        let (script, requests) = crate::http_script::Script::new(bodies.collect());
        (Self::over(script), requests)
    }
}

impl Deref for GmailClient {
    type Target = GmailHost;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for GmailClient {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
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
    let client = GmailClient::new(gmail_config)?;
    Ok((account, client))
}

/// Resolves the configuration into the bare OAuth 2.0 token, the client
/// adding the `Bearer ` prefix itself.
///
/// The token goes through `resolver`, so an account naming one command
/// here and in another block spawns it once.
pub fn gmail_token(config: GmailAuthConfig, resolver: &mut SecretResolver) -> Result<SecretString> {
    Ok(resolver.resolve(config.token)?)
}

/// The code of a Gmail refusal in an error chain, as [`refusal_of`] reads
/// it.
pub(crate) fn refusal_code(cause: &(dyn std::error::Error + 'static)) -> Option<ErrorCode> {
    refusal_of(send_error(cause)?.api()?)
}

/// The Gmail exchange error `cause` is, a history poll round's included.
///
/// Both variants are transparent, so the chain never shows that exchange
/// error as a cause of its own.
fn send_error<'a>(cause: &'a (dyn std::error::Error + 'static)) -> Option<&'a GmailSendError> {
    match cause.downcast_ref::<GmailClientError>() {
        Some(GmailClientError::Send(err)) => Some(err),
        Some(GmailClientError::HistoryPoll(GmailHistoryPollError::Send(err))) => Some(err),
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
    use io_gmail::v1::{
        client::GmailClientError,
        send::{GmailApiError, GmailSendError},
    };

    use crate::error::{self, ErrorCode};

    fn refused(status: u16, reason: &str) -> Error {
        let err = GmailApiError {
            status,
            message: String::from("Refused"),
            reasons: vec![reason.into()],
            ..Default::default()
        };
        let err = GmailClientError::Send(GmailSendError::Api(Box::new(err)));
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
        let err = Error::from(GmailClientError::HistoryPoll(err)).context("Cannot poll");

        assert_eq!(error::code(&err), Some(ErrorCode::RateLimited));
        let refusal = refusal_of(&[refusal], &err).expect("refusal read");
        assert_eq!(refusal.status, Some(429));
        assert_eq!(refusal.reason.as_deref(), Some("rateLimitExceeded"));
    }

    /// A label named by no id, name nor role is `mailbox-not-found`.
    #[test]
    fn a_missing_label_is_coded() {
        use crate::{gmail::client::GmailClient, unified::email::mailbox::MailboxIndex};

        let (mut client, requests) = GmailClient::scripted(&[]);
        client.label_index = Some(MailboxIndex(Vec::new()));

        let err = client.resolve_mailbox_id("Nope").unwrap_err();
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MailboxNotFound), "{err}");
        assert!(requests.lock().unwrap().is_empty());
    }
}
