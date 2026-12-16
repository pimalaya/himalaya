//! # Gmail raw session
//!
//! The Gmail session every Gmail-specific subcommand receives: the
//! catalogue it runs io-gmail's commands on ([`GmailRun`]) and the session
//! io-gmail's binding built, holding the connections, the credential and
//! the mailbox owner.
//!
//! The unified API covers the operations every mail backend names, where
//! the `gmail` command reaches for the full REST surface through this
//! view.
//!
//! [`GmailRun`]: io_gmail::v1::client::GmailRun

use anyhow::Result;
use io_free::run::Run;
use io_gmail::v1::{
    client::GmailSession,
    send::{GmailSendError, gmail_api_url, gmail_request, gmail_send},
};
use io_http::{rfc3986::query::http_query_serialize, rfc9110::request::HttpRequest};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use url::Url;

use crate::app::App;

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

/// The Gmail session a subcommand speaks on: the binding's, and the App
/// it runs on.
pub struct GmailRaw<'a> {
    /// The catalogue the commands run on.
    pub app: &'a mut App<'static>,
    /// The connections, the credential and the mailbox owner.
    pub session: &'a mut GmailSession,
}

impl GmailRaw<'_> {
    /// Sends `request` and reads its JSON answer.
    pub fn send<T: DeserializeOwned>(&mut self, request: HttpRequest) -> Result<T, GmailSendError> {
        let Self { app, session } = self;
        app.run(|io| session.run(io, async move |http, _, _| gmail_send(http, request).await))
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::gmail::raw::{raw_page, raw_url};

    /// A resource path joins `gmail/v1/users/<user>/`, each segment
    /// encoded, its query pairs after it.
    #[test]
    fn a_resource_url_joins_the_user_and_its_query() {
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
