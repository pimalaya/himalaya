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

use anyhow::{Error, Result, anyhow};
use io_free::{buffer::ReadBuffers, run::Run};
use io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN;
use io_msgraph::v1::{
    client::{MsgraphRun, MsgraphSession},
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
    error::{ErrorCode, mailbox_not_found, unknown_mailbox},
    msgraph::backend::well_known_name,
    net::{self, NetBackend},
    refusal::Refusal,
    secret,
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
pub struct MsgraphClient {
    /// The catalogue the commands run on.
    pub app: App<'static>,
    /// The connections, the credential and the mailbox owner.
    pub session: MsgraphSession,
    /// The folder id each value [`Self::resolve_mailbox_id`] took maps
    /// onto, kept until a folder write.
    mailbox_ids: HashMap<String, String>,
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
        let url = raw_get_url(&self.session.user_id, segments)?;
        let request = MsgraphRequest::get(&self.session.http_auth, url);
        Ok(self.raw(request)?.response)
    }

    /// Runs the steps of [`lookup_plan`] in order, the first naming a
    /// folder giving its id.
    fn lookup_mailbox_id(&mut self, mailbox: &str) -> Result<String> {
        let mut unknown = None;

        for lookup in lookup_plan(mailbox) {
            match lookup {
                Lookup::Id(value) | Lookup::WellKnown(value) => match self.folder_id(value)? {
                    Ok(id) => return Ok(id),
                    Err(err) => unknown = Some(err),
                },
                Lookup::Path(path) => {
                    let mut named = Vec::new();
                    self.list_folders_under(None, "", Some(path), &mut named)?;
                    let ids: Vec<&str> = named.iter().map(|(_, f)| f.id.as_str()).collect();

                    if let Some(id) = path_result(mailbox, &ids) {
                        return id;
                    }
                }
            }
        }

        Err(lookup_failure(mailbox, unknown))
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

/// A step of the lookup of a folder by a value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Lookup<'a> {
    /// The value asked of Graph as a folder id.
    Id(&'a str),
    /// The folders listed for one at the value as a path.
    Path(&'a str),
    /// The well-known name asked of Graph.
    WellKnown(&'static str),
}

/// The lookups of the folder `mailbox`, in order: as an id when shaped like
/// one (hidden folders), as a path, then as a well-known name.
fn lookup_plan(mailbox: &str) -> Vec<Lookup<'_>> {
    let mut plan = Vec::with_capacity(3);

    if is_folder_id(mailbox) {
        plan.push(Lookup::Id(mailbox));
    }

    plan.push(Lookup::Path(mailbox));

    let well_known = match MailboxRole::known(mailbox) {
        Some(role) => well_known_name(&role),
        None => WELL_KNOWN_NAMES
            .into_iter()
            .find(|name| name.eq_ignore_ascii_case(mailbox)),
    };

    if let Some(name) = well_known {
        plan.push(Lookup::WellKnown(name));
    }

    plan
}

/// The id of the one folder of `ids` the path `mailbox` names, `None`
/// when it names none; several are refused, naming each.
fn path_result(mailbox: &str, ids: &[&str]) -> Option<Result<String>> {
    let [first, others @ ..] = ids else {
        return None;
    };

    if others.is_empty() {
        return Some(Ok(first.to_string()));
    }

    Some(Err(anyhow!(
        "Several mailboxes are named `{mailbox}` ({first}, {}): pass the mailbox id",
        others.join(", ")
    )))
}

/// The failure of a lookup of `mailbox` naming no folder: `unknown`,
/// Graph's last answer to a folder asked by id or name, kept when given.
fn lookup_failure(mailbox: &str, unknown: Option<MsgraphSendError>) -> Error {
    let message = format!("Mailbox `{mailbox}` not found");

    match unknown {
        Some(err) => unknown_mailbox(message, err),
        None => mailbox_not_found(message),
    }
}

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
    use anyhow::Error;
    use io_msgraph::v1::send::{MsgraphApiError, MsgraphSendError};

    use crate::{
        error::{self, ErrorCode},
        msgraph::{
            backend::well_known_name,
            client::{
                Lookup, is_folder_id, lookup_failure, lookup_plan, names_no_folder, path_result,
                raw_get_url, refusal, refusal_code,
            },
        },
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

    /// A folder named by no id, path nor role is `mailbox-not-found`, as is
    /// an id Graph knows no folder by, its answer kept.
    #[test]
    fn a_missing_folder_is_coded() {
        let err = lookup_failure("No-Such-Folder", None);
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MailboxNotFound), "{err}");

        let unknown = refused(404, "ErrorItemNotFound");
        let err = lookup_failure("AAMkADczZWY5NjZhLTY4NzMtNGM4OS1hZGZiAAA=", Some(unknown));
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MailboxNotFound), "{err}");
        assert!(format!("{err:#}").contains("404"), "{err:#}");
    }

    /// A value is asked as an id first when shaped like one, then as a
    /// path, then by the well-known name its role or spelling gives.
    #[test]
    fn a_lookup_tries_the_id_then_the_path_then_the_well_known_name() {
        let id = "AAMkADczZWY5NjZhLTY4NzMtNGM4OS1hZGZiAAA=";
        assert_eq!(lookup_plan(id), [Lookup::Id(id), Lookup::Path(id)]);
        assert_eq!(
            lookup_plan("No-Such-Folder"),
            [Lookup::Path("No-Such-Folder")]
        );
        assert_eq!(
            lookup_plan("Inbox"),
            [Lookup::Path("Inbox"), Lookup::WellKnown("inbox")]
        );
        assert_eq!(
            lookup_plan("JunkEmail"),
            [Lookup::Path("JunkEmail"), Lookup::WellKnown("junkemail")]
        );
    }

    /// A role no folder is named after is asked of its well-known folder,
    /// and a role no well-known folder carries names none.
    #[test]
    fn a_role_is_asked_of_its_well_known_folder() {
        assert_eq!(
            lookup_plan("sent"),
            [Lookup::Path("sent"), Lookup::WellKnown("sentitems")]
        );
        assert_eq!(well_known_name(&MailboxRole::Trash), Some("deleteditems"));
        assert_eq!(well_known_name(&MailboxRole::Archive), Some("archive"));
    }

    /// Two folders one path names, a top folder whose name holds the
    /// delimiter and a nested one, are refused, naming both; one is its id.
    #[test]
    fn a_path_two_folders_carry_is_refused() {
        assert!(path_result("a/b", &[]).is_none());
        assert_eq!(path_result("a/b", &["X"]).unwrap().unwrap(), "X");

        let err = path_result("a/b", &["X", "Z"]).unwrap().unwrap_err();
        let err = err.to_string();
        assert!(err.contains("X") && err.contains("Z"), "{err}");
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
