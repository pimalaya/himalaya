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

use std::collections::HashMap;

use anyhow::{Result, anyhow, bail};
use io_free::{buffer::ReadBuffers, net::connect::NetProfile, run::Run};
use io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN;
use io_msgraph::v1::{
    client::{MsgraphRun, MsgraphSession},
    page::{MsgraphPage, msgraph_page_get},
    send::{
        MSGRAPH_API_BASE, MsgraphRequest, MsgraphSendError, MsgraphSendOutput, msgraph_send,
        path_segment, user_path,
    },
};
use pimalaya_config::secret::SecretResolver;
use secrecy::{ExposeSecret, SecretString};
use serde::de::DeserializeOwned;
use serde_json::Value;
use url::Url;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config, msgraph::MsgraphConfig},
    error::{ErrorCode, mailbox_not_found, unknown_mailbox},
    msgraph::backend::well_known_name,
    net::{self, NetBackend},
    refusal::Refusal,
    secret,
    session::NetViews,
    unified::email::mailbox::MailboxRole,
};

/// The size the read buffers start at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: past the largest head.
///
/// A head too long fails in its coroutine before the buffer is full; a
/// body moves out as it is read and never needs it.
const READ_BUFFER_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// A live Microsoft Graph client and the folder ids it resolved.
pub struct MsgraphClient<'a> {
    /// The catalogue the commands run on.
    pub app: App<'a>,
    /// The connections, the credential and the mailbox owner.
    pub session: MsgraphSession,
    /// The folder id each value [`Self::resolve_mailbox_id`] took maps
    /// onto, kept until a folder write.
    mailbox_ids: HashMap<String, String>,
}

impl<'a> MsgraphClient<'a> {
    /// Builds the client of `https://graph.microsoft.com` with the
    /// configured bearer credential and user id.
    ///
    /// The connection opens at the first request. The token and the proxy
    /// password go through `secrets`, a command run once per account; the
    /// network settings are kept in `views`.
    pub fn new(
        views: &'a NetViews,
        config: MsgraphConfig,
        secrets: &mut SecretResolver,
    ) -> Result<Self> {
        let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
        secret::resolve(secrets, [&config.auth.token].into_iter().chain(password))?;

        let token = secret::get(secrets, &config.auth.token)?;
        let backend = NetBackend {
            profile: NetProfile::default(),
            tls: &config.tls,
            proxy: config.proxy.as_ref(),
        };
        let view = views.keep(net::view([backend], secrets)?);

        let mut app = App::open(view);
        app.buffers = ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT);

        let http_auth = format!("Bearer {}", token.expose_secret());
        let mut session = MsgraphSession::new(SecretString::from(http_auth));
        session.user_id = config.user_id;
        session.layer.alpn = config.alpn;

        Ok(Self {
            app,
            session,
            mailbox_ids: HashMap::new(),
        })
    }

    /// Maps a folder id, path or role onto its opaque Graph folder id.
    ///
    /// Tried as a folder id first (reaching a hidden folder), then a path,
    /// then a role or well-known name; any other value is refused. It lives
    /// here so every backend method stays a pure id consumer.
    pub fn resolve_mailbox_id(&mut self, mailbox: &str) -> Result<String> {
        if let Some(id) = self.mailbox_ids.get(mailbox) {
            return Ok(id.clone());
        }

        let id = self.lookup_mailbox_id(mailbox)?;
        self.mailbox_ids.insert(mailbox.to_string(), id.clone());
        Ok(id)
    }

    /// The id of the folder carrying `role`, `None` when none does.
    pub fn role_mailbox_id(&mut self, role: &MailboxRole) -> Result<Option<String>> {
        let Some(name) = well_known_name(role) else {
            return Ok(None);
        };

        Ok(self.folder_id(name)?.ok())
    }

    /// Drops the resolved folder ids, so the next lookup sees a folder
    /// created, renamed or deleted since.
    pub fn forget_mailboxes(&mut self) {
        self.mailbox_ids.clear();
    }

    /// Sends a request built with [`MsgraphRequest`] and parses its JSON
    /// response into `T`.
    pub fn raw<T: DeserializeOwned>(
        &mut self,
        request: MsgraphRequest,
    ) -> Result<MsgraphSendOutput<T>, MsgraphSendError> {
        let Self { app, session, .. } = self;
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
        let Self { app, session, .. } = self;
        app.run(|io| {
            session.run(io, async move |http, auth, _| {
                msgraph_page_get(http, auth, link, max_page_size).await
            })
        })
    }

    /// The resource at `segments` under the mailbox owner, each segment
    /// percent-encoded, as Graph sent it.
    pub fn raw_get(&mut self, segments: &[&str]) -> Result<Value> {
        let mut path = user_path(&self.session.user_id)?;
        for segment in segments {
            path.push('/');
            path.push_str(&path_segment(segment)?);
        }

        let url = Url::parse(MSGRAPH_API_BASE)?.join(&path)?;
        let request = MsgraphRequest::get(&self.session.http_auth, url);
        Ok(self.raw(request)?.response)
    }

    fn lookup_mailbox_id(&mut self, mailbox: &str) -> Result<String> {
        let mut unknown = None;

        if is_folder_id(mailbox) {
            match self.folder_id(mailbox)? {
                Ok(id) => return Ok(id),
                Err(err) => unknown = Some(err),
            }
        }

        let mut named = Vec::new();
        self.list_folders_under(None, "", Some(mailbox), &mut named)?;

        if let [(_, first), others @ ..] = named.as_slice() {
            if others.is_empty() {
                return Ok(first.id.clone());
            }

            let others: Vec<&str> = others.iter().map(|(_, f)| f.id.as_str()).collect();
            bail!(
                "Several mailboxes are named `{mailbox}` ({}, {}): pass the mailbox id",
                first.id,
                others.join(", ")
            );
        }

        let well_known = match MailboxRole::known(mailbox) {
            Some(role) => well_known_name(&role),
            None => WELL_KNOWN_NAMES
                .into_iter()
                .find(|name| name.eq_ignore_ascii_case(mailbox)),
        };

        if let Some(name) = well_known {
            match self.folder_id(name)? {
                Ok(id) => return Ok(id),
                Err(err) => unknown = Some(err),
            }
        }

        let message = format!("Mailbox `{mailbox}` not found");
        match unknown {
            Some(err) => Err(unknown_mailbox(message, err)),
            None => Err(mailbox_not_found(message)),
        }
    }

    /// The id of the folder Graph knows by `value`, or Graph's answer when
    /// it knows none.
    fn folder_id(&mut self, value: &str) -> Result<Result<String, MsgraphSendError>> {
        match self.app.msgraph_mail_folder_get(&mut self.session, value) {
            Ok(folder) => Ok(Ok(folder.response.id)),
            Err(err) if names_no_folder(&err) => Ok(Err(err)),
            Err(err) => Err(err.into()),
        }
    }
}

#[cfg(test)]
impl MsgraphClient<'static> {
    /// A client over `script`, its idle connections reused unchecked so
    /// that each read takes the next canned response.
    ///
    /// It sends the token `token` for the mailbox `me`.
    pub(crate) fn over(script: crate::http_script::Script) -> Self {
        let views = Box::leak(Box::<NetViews>::default());
        let view = views.keep(io_free_hosts::net::view::NetView::default());
        let mut app = App::open(view);
        app.modules.net = crate::http_script::NetModule::Script(script);

        let mut session = MsgraphSession::new(SecretString::from("Bearer token"));
        session.layer.probe = false;

        Self {
            app,
            session,
            mailbox_ids: HashMap::new(),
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

/// Opens the Microsoft Graph client for a resolved account, refusing one
/// without a `[msgraph]` block.
pub fn build_msgraph_client<'a>(
    views: &'a NetViews,
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, MsgraphClient<'a>)> {
    let msgraph_config = account_config
        .msgraph
        .take()
        .ok_or_else(|| anyhow!("Microsoft Graph config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let client = MsgraphClient::new(views, msgraph_config, &mut SecretResolver::new())?;
    Ok((account, client))
}

/// The well-known folder names Graph v1.0 accepts in place of an id.
const WELL_KNOWN_NAMES: [&str; 17] = [
    "archive",
    "clutter",
    "conflicts",
    "conversationhistory",
    "deleteditems",
    "drafts",
    "inbox",
    "junkemail",
    "localfailures",
    "msgfolderroot",
    "outbox",
    "recoverableitemsdeletions",
    "scheduled",
    "searchfolders",
    "sentitems",
    "serverfailures",
    "syncissues",
];

/// Whether `value` is shaped like a Graph folder id: long, base64url.
fn is_folder_id(value: &str) -> bool {
    value.len() >= 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_=".contains(&byte))
}

/// Whether a folder lookup's answer means no such folder: 404, 400
/// `ErrorInvalidIdMalformed`, or a value no path segment can carry.
fn names_no_folder(err: &MsgraphSendError) -> bool {
    let malformed = err
        .api()
        .is_some_and(|err| err.status == 400 && err.code == "ErrorInvalidIdMalformed");

    malformed || err.status() == Some(404) || matches!(err, MsgraphSendError::InvalidRequest(_))
}

/// Whether Graph's answer to a message request means no such message: an
/// unknown id (404) or a malformed one (400 `ErrorInvalidIdMalformed`).
pub(crate) fn names_no_message(status: u16, code: &str) -> bool {
    status == 404 || (status == 400 && code == "ErrorInvalidIdMalformed")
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
    use std::sync::{Arc, Mutex};

    use anyhow::Error;
    use io_msgraph::v1::send::{MsgraphApiError, MsgraphSendError};
    use serde_json::{Value, json};

    use crate::{
        error::{self, ErrorCode},
        http_script::{Script, ok, refused as refused_with},
        msgraph::client::{MsgraphClient, is_folder_id, names_no_folder},
        unified::email::mailbox::MailboxRole,
    };

    fn refused(status: u16, code: &str) -> MsgraphSendError {
        MsgraphApiError {
            status,
            code: code.into(),
            ..Default::default()
        }
        .into()
    }

    /// A 400 names no folder only when Graph codes the id malformed.
    #[test]
    fn only_a_malformed_id_or_a_404_names_no_folder() {
        assert!(names_no_folder(&refused(404, "ErrorItemNotFound")));
        assert!(names_no_folder(&refused(400, "ErrorInvalidIdMalformed")));
        assert!(!names_no_folder(&refused(400, "BadRequest")));
        assert!(!names_no_folder(&refused(403, "ErrorAccessDenied")));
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

    #[test]
    fn only_an_id_shape_is_asked_of_graph_as_an_id() {
        assert!(is_folder_id(
            "AAMkADczZWY5NjZhLTY4NzMtNGM4OS1hZGZiLWZmNzdiNGU3YzUxZgAuAAAAAAAwyvki6t3BQokRIq4u7tKhAQC_mCAVB5-SQqiAnuFDrYg6AAAAAAELAAA="
        ));
        assert!(!is_folder_id("msgfolderroot"));
        assert!(!is_folder_id("No-Such-Folder"));
        assert!(!is_folder_id("Himalaya-Test-MS-A/Sub"));
        assert!(!is_folder_id("a/b?c#d"));
    }

    /// A client over a Graph server answering `responses` in order, and
    /// the requests it reads.
    fn graph(responses: Vec<Vec<u8>>) -> (MsgraphClient<'static>, Arc<Mutex<Vec<String>>>) {
        let (script, requests) = Script::new(responses);
        (MsgraphClient::over(script), requests)
    }

    /// A 200 carrying `body` as JSON.
    fn reply(body: Value) -> Vec<u8> {
        ok("application/json", &body.to_string())
    }

    /// Graph's answer to a folder it knows none by.
    fn missing() -> Vec<u8> {
        let body = r#"{"error":{"code":"ErrorItemNotFound","message":"Not found."}}"#;
        refused_with(404, body)
    }

    /// A folder named by no id, path nor role is `mailbox-not-found`, as is
    /// an id Graph knows no folder by, its answer kept.
    #[test]
    fn a_missing_folder_is_coded() {
        let none = || reply(json!({"value": []}));
        let (mut client, _) = graph(vec![none(), missing(), none()]);

        for name in ["No-Such-Folder", "AAMkADczZWY5NjZhLTY4NzMtNGM4OS1hZGZiAAA="] {
            let err = client.resolve_mailbox_id(name).unwrap_err();
            let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
            assert_eq!(code, Some(ErrorCode::MailboxNotFound), "{name}: {err}");
        }
    }

    /// A path lists only the folders leading to it, never one off the path,
    /// the well-known ones, nor any again once resolved.
    #[test]
    fn a_path_walks_only_the_folders_leading_to_it() {
        let top = json!({"value": [
            {"id": "O", "displayName": "Other", "childFolderCount": 20},
            {"id": "P", "displayName": "Projets", "childFolderCount": 1},
        ]});
        let children = json!({"value": [{"id": "A", "displayName": "Alpha"}]});
        let (mut client, requests) = graph(vec![reply(top), reply(children)]);

        assert_eq!(client.resolve_mailbox_id("Projets/Alpha").unwrap(), "A");
        assert_eq!(client.resolve_mailbox_id("Projets/Alpha").unwrap(), "A");

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2, "{requests:#?}");
        assert!(requests[1].contains("/mailFolders/P/childFolders"));
        assert!(!requests.iter().any(|r| r.contains("$batch")));
    }

    /// Two folders one path names, a top folder whose name holds the
    /// delimiter and a nested one, are refused, naming both.
    #[test]
    fn a_path_two_folders_carry_is_refused() {
        let top = json!({"value": [
            {"id": "X", "displayName": "a/b"},
            {"id": "Y", "displayName": "a", "childFolderCount": 1},
        ]});
        let children = json!({"value": [{"id": "Z", "displayName": "b"}]});
        let (mut client, _) = graph(vec![reply(top), reply(children)]);

        let err = client.resolve_mailbox_id("a/b").unwrap_err().to_string();
        assert!(err.contains("X") && err.contains("Z"), "{err}");
    }

    /// A role no folder is named after is asked of its well-known folder,
    /// one request, and a role the mailbox lacks names none.
    #[test]
    fn a_role_is_asked_of_its_well_known_folder() {
        let top = json!({"value": [{"id": "I", "displayName": "Inbox"}]});
        let sent = json!({"id": "S", "displayName": "Sent Items"});
        let trash = json!({"id": "D", "displayName": "Deleted Items"});
        let responses = vec![reply(top), reply(sent), reply(trash), missing()];
        let (mut client, requests) = graph(responses);

        assert_eq!(client.resolve_mailbox_id("sent").unwrap(), "S");
        let trash = client.role_mailbox_id(&MailboxRole::Trash).unwrap();
        assert_eq!(trash.as_deref(), Some("D"));
        let archive = client.role_mailbox_id(&MailboxRole::Archive).unwrap();
        assert_eq!(archive, None);

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 4, "{requests:#?}");
        assert!(requests[1].contains("/mailFolders/sentitems"));
        assert!(requests[2].contains("/mailFolders/deleteditems"));
        assert!(requests[3].contains("/mailFolders/archive"));
    }
}
