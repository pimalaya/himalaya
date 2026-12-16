//! The JMAP binding, as io-jmap would hold it: it depends on the contract
//! and on the io-* crates only.

use std::{collections::BTreeMap, error::Error, iter, sync::Arc};

use base64_codec::codec::Base64Codec;
use chrono::DateTime;
use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::Http;
use io_jmap::{
    client::{JmapClientState, error::JmapClientError},
    rfc8620::{
        blob_upload::{JmapBlobUploadError, jmap_blob_upload},
        error::{
            JmapMethodError, JmapSetItemError, jmap_set_item_error_format, jmap_text_sanitize,
        },
        get::JmapUnparsed,
        query::jmap_query_page_follows,
        send::JmapSendError,
        session_get::{JmapSessionGetError, jmap_session_get},
    },
    rfc8621::{
        JMAP_MAIL_CAPABILITY,
        email::{
            JmapEmail, JmapEmailAddress, JmapEmailProperty,
            import::{JmapEmailImportArgs, JmapEmailImported, jmap_email_import},
            query::{
                JmapEmailComparator, JmapEmailFilter, JmapEmailQueryOptions, JmapEmailSortProperty,
                jmap_email_query,
            },
            set::{JmapEmailSetArgs, jmap_email_set},
        },
        email_submission::{
            JMAP_SUBMISSION_CAPABILITY, JmapEmailSubmissionSetItemError,
            send::{JmapEmailSendError, JmapEmailSendParams, jmap_email_send},
        },
        identity::get::jmap_identity_get,
        mailbox::{JmapMailbox, get::jmap_mailbox_get},
    },
};
use io_net::NetIo;
use io_process::ProcessExec;
use secrecy::ExposeSecret;
use url::Url;

use crate::pim::{
    PimAddress, PimEnvelope, PimEnvelopeList, PimEnvelopes, PimError, PimErrorCode, PimFlag,
    PimMailbox, PimMailboxList, PimMailboxRole, PimMailboxes, PimMessageAdd, PimSecret, PimSubmit,
    Result, pim_flags, pim_message_id,
};

/// The JMAP account, a plain library structure: the session resource,
/// the protocols an `https` connection offers through ALPN, how every
/// request authenticates, and the identity, drafts and sent mailboxes a
/// send goes through, each looked up when not given.
pub struct JmapConfig {
    pub server: Url,
    pub alpn: Vec<String>,
    pub auth: JmapAuth,
    pub identity_id: Option<String>,
    pub drafts_mailbox_id: Option<String>,
    pub sent_mailbox_id: Option<String>,
}

/// The `Authorization` header of every request: a value sent as is, an
/// OAuth 2.0 bearer token (RFC 6750), or HTTP Basic (RFC 7617).
pub enum JmapAuth {
    Header(PimSecret),
    Bearer(PimSecret),
    Basic {
        username: String,
        password: PimSecret,
    },
}

/// The JMAP backend: its configuration and the session it keeps between
/// calls, the session resource and the HTTP connections.
pub struct JmapBackend {
    pub config: JmapConfig,
    pub session: Option<JmapClientState>,
}

/// The vocabulary the coroutines run with inside the HTTP layer.
const HTTP: Io<Http> = Io::new();

impl JmapBackend {
    /// The kept session, else one read: the secret resolved into the
    /// header, then the session resource. A credential the server refuses
    /// (HTTP 401) forgets the secret; a failed read closes its connection.
    pub async fn session<V: NetIo + Yields<ProcessExec>>(
        &mut self,
        io: Io<V>,
    ) -> Result<&mut JmapClientState> {
        if let Some(kept) = self.session.take() {
            return Ok(self.session.insert(kept));
        }

        let (JmapAuth::Header(secret)
        | JmapAuth::Bearer(secret)
        | JmapAuth::Basic {
            password: secret, ..
        }) = &self.config.auth;
        let value = secret.get(io).await?;
        let header = match &self.config.auth {
            JmapAuth::Header(_) => value,
            JmapAuth::Bearer(_) => format!("Bearer {}", value.expose_secret()).into(),
            JmapAuth::Basic { username, .. } => {
                let creds = format!("{username}:{}", value.expose_secret());
                let mut encoded = Vec::new();
                Base64Codec::default().encode_vec(creds.as_bytes(), &mut encoded);
                format!("Basic {}", String::from_utf8_lossy(&encoded)).into()
            }
        };

        let mut state = JmapClientState::new(header);
        state.http.alpn = self.config.alpn.clone();
        let auth = state.http_auth.clone();
        let read = jmap_session_get(HTTP, &auth, &self.config.server);

        match state.run(io, read).await {
            Ok(session) => {
                state.session = Some(Arc::new(session));
                Ok(self.session.insert(state))
            }
            Err(err) => {
                if let JmapClientError::SessionGet(JmapSessionGetError::HttpStatus(401)) = err {
                    secret.forget();
                }
                let _ = state.http.close(io).await;
                Err(failed(err))
            }
        }
    }

    /// Every mailbox (`Mailbox/get`), sorted as RFC 8621 section 2.1 has
    /// clients show them, by `sortOrder` then name, the server's order
    /// changing from one of its runs to the next; and each object that
    /// does not deserialize.
    async fn mailboxes<V: NetIo + Yields<ProcessExec>>(
        &mut self,
        io: Io<V>,
    ) -> Result<(Vec<JmapMailbox>, Vec<JmapUnparsed>)> {
        let state = self.session(io).await?;
        let (session, auth) = state.context().map_err(failed)?;
        let get = jmap_mailbox_get(HTTP, &session, &auth, Default::default());
        let mut output = state.run(io, get).await.map_err(failed)?;
        output
            .mailboxes
            .sort_by(|a, b| (a.sort_order, &a.name).cmp(&(b.sort_order, &b.name)));
        Ok((output.mailboxes, output.unparsed))
    }

    /// The id of the mailbox listed under the id `mailbox`, else the name,
    /// else the role; `mailbox-not-found` when none is, an error naming
    /// the ids when several carry the name or the role.
    async fn resolve<V: NetIo + Yields<ProcessExec>>(
        &mut self,
        io: Io<V>,
        mailbox: &str,
    ) -> Result<String> {
        let (listed, _) = self.mailboxes(io).await?;
        if listed.iter().any(|m| m.id.as_deref() == Some(mailbox)) {
            return Ok(mailbox.to_string());
        }

        let ids = |keep: &dyn Fn(&JmapMailbox) -> bool| {
            let kept = listed.iter().filter(|m| keep(m));
            Vec::from_iter(kept.filter_map(|m| m.id.clone()))
        };
        let named = ids(&|m| m.name.as_deref() == Some(mailbox));
        let known = PimMailboxRole::known(mailbox);
        let roled = ids(&|m| known.is_some() && role(m) == known);

        match (named.as_slice(), roled.as_slice()) {
            ([id], _) | ([], [id]) => Ok(id.clone()),
            ([], []) => Err(PimError::new(
                PimErrorCode::MailboxNotFound,
                format!("Mailbox `{mailbox}` not found"),
            )),
            ([], ids) => Err(backend(format!(
                "Several mailboxes carry the `{role}` role ({}): pass the mailbox id, or set \
                `mailbox.alias.{role}` in your configuration",
                ids.join(", "),
                role = known.map_or("", PimMailboxRole::name),
            ))),
            (ids, _) => Err(backend(format!(
                "Several mailboxes are named `{mailbox}` ({}): pass the mailbox id",
                ids.join(", ")
            ))),
        }
    }
}

impl<V: NetIo + Yields<ProcessExec>> PimMailboxList<V> for JmapBackend {
    /// The mailboxes, their counts kept with `counts`, JMAP answering them
    /// inline; an object that does not deserialize is an item error.
    async fn mailbox_list(&mut self, io: Io<V>, counts: bool) -> Result<PimMailboxes> {
        let (listed, unparsed) = self.mailboxes(io).await?;
        let mailboxes = listed.into_iter().map(|mailbox| PimMailbox {
            role: role(&mailbox),
            id: mailbox.id.unwrap_or_default(),
            name: mailbox.name.unwrap_or_default(),
            total: counts.then_some(mailbox.total_emails.into()),
            unread: counts.then_some(mailbox.unread_emails.into()),
        });
        let errors = unreadable(unparsed, PimErrorCode::MailboxUnreadable);
        let mailboxes = mailboxes.collect();
        Ok(PimMailboxes { mailboxes, errors })
    }
}

impl<V: NetIo + Yields<ProcessExec>> PimEnvelopeList<V> for JmapBackend {
    /// An `Email/query` of the mailbox, resolved as listed, chained into
    /// its `Email/get`: the window of the page, the newest `sentAt` first,
    /// the total computed, a page following below it; an object that does
    /// not deserialize is an item error. JMAP tells the attachment anyway.
    async fn envelope_list(
        &mut self,
        io: Io<V>,
        mailbox: &str,
        page: u32,
        size: Option<u32>,
        _attachment: bool,
    ) -> Result<PimEnvelopes> {
        let mailbox = self.resolve(io, mailbox).await?;
        let state = self.session(io).await?;
        let filter = JmapEmailFilter {
            in_mailbox: Some(mailbox),
            ..Default::default()
        };
        let newest = JmapEmailComparator {
            property: JmapEmailSortProperty::SentAt,
            is_ascending: Some(false),
            collation: None,
            keyword: None,
        };
        let query = JmapEmailQueryOptions {
            filter: Some(filter.into()),
            sort: Some(vec![newest]),
            position: size.map(|size| u64::from(page - 1) * u64::from(size)),
            limit: size.map(u64::from),
            calculate_total: true,
            properties: Some(vec![
                JmapEmailProperty::Id,
                JmapEmailProperty::Keywords,
                JmapEmailProperty::Subject,
                JmapEmailProperty::From,
                JmapEmailProperty::To,
                JmapEmailProperty::SentAt,
                JmapEmailProperty::Size,
                JmapEmailProperty::HasAttachment,
                JmapEmailProperty::MessageId,
                JmapEmailProperty::InReplyTo,
            ]),
            ..Default::default()
        };

        let (session, auth) = state.context().map_err(failed)?;
        let query = jmap_email_query(HTTP, &session, &auth, query);
        let output = state.run(io, query).await.map_err(failed)?;
        let listed = output.emails.len() + output.unparsed.len() + output.not_found.len();
        let more = size.is_some_and(|size| {
            jmap_query_page_follows(output.total, listed, page.into(), size.into())
        });

        Ok(PimEnvelopes {
            envelopes: Vec::from_iter(output.emails.into_iter().map(envelope)),
            more,
            total: output.total,
            errors: unreadable(output.unparsed, PimErrorCode::MessageUnreadable),
        })
    }
}

impl<V: NetIo + Yields<ProcessExec>> PimSubmit<V> for JmapBackend {
    /// Refused when the session lacks the submission capability (RFC 8621
    /// section 7); else uploaded and sent by io-jmap's send under the
    /// identity, staged in the drafts mailbox and moved to the sent one,
    /// each configured, else the first listed, by role for the mailboxes.
    /// The server reads the envelope off the header.
    async fn submit(&mut self, io: Io<V>, message: &[u8]) -> Result<()> {
        let config = &self.config;
        let identity = config.identity_id.clone();
        let (mut drafts, mut sent) = (
            config.drafts_mailbox_id.clone(),
            config.sent_mailbox_id.clone(),
        );
        let state = self.session(io).await?;
        let (session, auth) = state.context().map_err(failed)?;

        if !session
            .capabilities
            .contains_key(JMAP_SUBMISSION_CAPABILITY)
        {
            return Err(PimError::new(
                PimErrorCode::Unsupported,
                "Cannot `submit` over jmap: the server does not advertise \
                `urn:ietf:params:jmap:submission`; send over SMTP with `--backend smtp`",
            ));
        }

        let identity_id = match identity {
            Some(id) => id,
            None => {
                let get = jmap_identity_get(HTTP, &session, &auth, Default::default());
                let identities = state.run(io, get).await.map_err(failed)?.identities;
                let first = identities.into_iter().next().map(|identity| identity.id);
                let text = "JMAP send found no identity; set `identity_id` in the account config";
                first.ok_or_else(|| backend(text))?
            }
        };

        if drafts.is_none() || sent.is_none() {
            for mailbox in self.mailboxes(io).await?.0 {
                match role(&mailbox) {
                    Some(PimMailboxRole::Drafts) if drafts.is_none() => drafts = mailbox.id,
                    Some(PimMailboxRole::Sent) if sent.is_none() => sent = mailbox.id,
                    _ => {}
                }
            }
        }

        let text = "JMAP send found no `drafts`-role mailbox; \
            set `drafts_mailbox_id` in the account config";
        let drafts_id = drafts.ok_or_else(|| backend(text))?;
        let state = self.session(io).await?;
        let blob_id = upload(io, state, message).await?;
        let params = JmapEmailSendParams {
            blob_id,
            identity_id,
            drafts_id,
            sent_id: sent,
        };
        let send = jmap_email_send(HTTP, &session, &auth, params);
        let send = async { Ok::<_, JmapClientError>(send.await) };
        state
            .run(io, send)
            .await
            .map_err(failed)?
            .map_err(refused)?;
        Ok(())
    }
}

impl<V: NetIo + Yields<ProcessExec>> PimMessageAdd<V> for JmapBackend {
    /// Uploads the message and imports it into the mailbox, resolved as
    /// listed, `flags` as its keywords; an email the server holds already
    /// (`alreadyExists`, RFC 8621 section 4.8) is filed there with them
    /// instead. Gives the email's id.
    async fn message_add(
        &mut self,
        io: Io<V>,
        mailbox: &str,
        message: &[u8],
        flags: &[PimFlag],
    ) -> Result<Option<String>> {
        let mailbox = self.resolve(io, mailbox).await?;
        let state = self.session(io).await?;
        let blob_id = upload(io, state, message).await?;
        let keywords = Vec::from_iter(flags.iter().map(|flag| match flag.iana {
            Some(iana) => format!("${}", PimFlag::from_iana(iana).raw[1..].to_lowercase()),
            None => flag.raw.clone(),
        }));
        let import = JmapEmailImportArgs {
            blob_id,
            mailbox_ids: BTreeMap::from([(mailbox.clone(), true)]),
            keywords: (!keywords.is_empty())
                .then(|| keywords.iter().map(|k| (k.clone(), true)).collect()),
            received_at: None,
        };

        let (session, auth) = state.context().map_err(failed)?;
        let imports = BTreeMap::from([(String::from("new"), import)]);
        let import = jmap_email_import(HTTP, &session, &auth, imports);
        let id = match state.run(io, import).await.map_err(failed)?.imported("new") {
            JmapEmailImported::Created(id) => return Ok(id),
            JmapEmailImported::Existing(id) => id,
            JmapEmailImported::Refused(err) => {
                let text = format!(
                    "Import JMAP message error{}",
                    jmap_set_item_error_format(&err)
                );
                return Err(set_refusal(text, err.type_name()));
            }
            JmapEmailImported::Missing => {
                return Err(backend("Email/import did not create the imported email"));
            }
        };

        let mut args = JmapEmailSetArgs::default();
        args.add_to_mailbox(id.clone(), mailbox);
        for keyword in keywords {
            args.set_keyword(id.clone(), keyword);
        }
        let set = jmap_email_set(HTTP, &session, &auth, args);
        let set = state.run(io, set).await.map_err(failed)?;
        let unfiled = format!("JMAP server holds the message as `{id}` but could not file it");

        match (set.not_updated.get(&id), set.updated.contains_key(&id)) {
            (Some(err), _) => Err(backend(format!(
                "{unfiled}: JMAP server refused the write{}",
                jmap_set_item_error_format(err)
            ))),
            (None, false) => Err(backend(unfiled)),
            (None, true) => Ok(Some(id)),
        }
    }
}

/// The role of a mailbox, `None` for one no registry knows.
fn role(mailbox: &JmapMailbox) -> Option<PimMailboxRole> {
    let role = mailbox.role.as_ref()?;
    PimMailboxRole::known(&role.to_string())
}

/// Uploads `message` as a `message/rfc822` blob, giving its id.
async fn upload<V: NetIo>(
    io: Io<V>,
    state: &mut JmapClientState,
    message: &[u8],
) -> Result<String> {
    let (session, auth) = state.context().map_err(failed)?;
    let account = session.primary_account_id_for(JMAP_MAIL_CAPABILITY);
    let url = session.resolve_upload_url(&account).map_err(|err| {
        let mut invalid = backend("Resolved JMAP upload URL is invalid");
        invalid.sources.push(err.to_string());
        invalid
    })?;
    let upload = jmap_blob_upload(HTTP, &auth, &url, "message/rfc822", message.to_vec());
    Ok(state.run(io, upload).await.map_err(failed)?.blob_id)
}

/// The envelope of an `Email/get` object, its date the `sentAt`.
fn envelope(email: JmapEmail) -> PimEnvelope {
    let keywords = email.keywords.unwrap_or_default().into_iter();
    let flags = keywords.filter_map(|(keyword, set)| set.then(|| PimFlag::from_raw(keyword)));
    let addresses = |list: Option<Vec<JmapEmailAddress>>| {
        let list = list.unwrap_or_default().into_iter();
        Vec::from_iter(list.map(|a| PimAddress {
            name: a.name,
            email: a.email,
        }))
    };
    let message_ids = email.message_id.unwrap_or_default();
    let in_reply_to = email.in_reply_to.unwrap_or_default();

    PimEnvelope {
        id: email.id.unwrap_or_default(),
        message_id: message_ids.iter().find_map(|id| pim_message_id(id)),
        in_reply_to: in_reply_to
            .iter()
            .filter_map(|id| pim_message_id(id))
            .collect(),
        flags: pim_flags(flags),
        subject: email.subject,
        from: addresses(email.from),
        to: addresses(email.to),
        date: email
            .sent_at
            .and_then(|date| DateTime::parse_from_rfc3339(date.trim()).ok()),
        size: email.size,
        has_attachment: email.has_attachment,
    }
}

/// The item error of each object a get could not deserialize, under
/// `code`, what the deserialization said as its source.
fn unreadable(objects: Vec<JmapUnparsed>, code: PimErrorCode) -> Vec<(Option<String>, PimError)> {
    let errors = objects.into_iter().map(|object| {
        let mut err = PimError::new(code, "Cannot read the object the JMAP server answered");
        err.sources.push(jmap_text_sanitize(&object.error));
        (object.id, err)
    });
    errors.collect()
}

/// A request that failed, coded by the first refusal of its chain: HTTP
/// 403 or a method error `forbidden` `permission-denied`, HTTP 429
/// `rate-limited`, else `backend`.
fn failed(err: JmapClientError) -> PimError {
    let wrapped: Option<&(dyn Error + 'static)> = match &err {
        JmapClientError::Send(err) => Some(err),
        JmapClientError::SessionGet(err) => Some(err),
        JmapClientError::BlobUpload(err) => Some(err),
        _ => None,
    };
    let status = |cause: &(dyn Error + 'static)| {
        if let Some(JmapSendError::HttpStatus(status) | JmapSendError::Request { status, .. }) =
            cause.downcast_ref()
        {
            return Some(*status);
        }
        if let Some(JmapSessionGetError::HttpStatus(status)) = cause.downcast_ref() {
            return Some(*status);
        }
        if let Some(JmapBlobUploadError::HttpStatus(status)) = cause.downcast_ref() {
            return Some(*status);
        }
        let forbidden = matches!(
            cause.downcast_ref(),
            Some(JmapMethodError::Forbidden { .. })
        );
        forbidden.then_some(403)
    };

    let causes = iter::successors(err.source(), |err| (*err).source());
    let mut chain = wrapped.into_iter().chain(causes);
    let code = chain.find_map(|cause| match status(cause)? {
        403 => Some(PimErrorCode::PermissionDenied),
        429 => Some(PimErrorCode::RateLimited),
        _ => None,
    });
    PimError::caused(code.unwrap_or(PimErrorCode::Backend), &err)
}

/// A send that failed: refused recipients under `recipient-refused`, a
/// refused import or submission coded by its SetError, a failed request
/// as [`failed`] codes it.
fn refused(err: JmapEmailSendError) -> PimError {
    match err {
        JmapEmailSendError::Import(err) => failed(JmapClientError::EmailImport(err)),
        JmapEmailSendError::Submit(err) => failed(JmapClientError::EmailSubmissionSet(err)),
        JmapEmailSendError::Refused(JmapEmailSubmissionSetItemError::InvalidRecipients {
            ..
        }) => PimError::new(PimErrorCode::RecipientRefused, err.to_string()),
        JmapEmailSendError::ImportRefused(ref item) => {
            set_refusal(err.to_string(), item.type_name())
        }
        JmapEmailSendError::Refused(ref item) => set_refusal(err.to_string(), item.type_name()),
        _ => PimError::caused(PimErrorCode::Backend, &err),
    }
}

/// The refusal of a write worded `text`, coded by its SetError `kind`
/// (RFC 8620 section 5.3): `forbidden`, `overQuota`, `rateLimit`.
fn set_refusal(text: String, kind: &str) -> PimError {
    let code = match kind {
        "forbidden" => PimErrorCode::PermissionDenied,
        "overQuota" => PimErrorCode::QuotaExceeded,
        "rateLimit" => PimErrorCode::RateLimited,
        _ => PimErrorCode::Backend,
    };
    PimError::new(code, text)
}

/// A failure the server gave no reason for, under `backend`.
fn backend(text: impl ToString) -> PimError {
    PimError::new(PimErrorCode::Backend, text)
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, pin::pin, sync::Arc};

    use io_free::{
        buffer::{Handle, ReadBuffer},
        io::Io,
        pump::{Pump, PumpState},
        vocab,
    };
    use io_net::{NetAnswer, NetError, NetOutput, NetRead, NetYield};
    use io_process::{ProcessExec, ProcessOutput};
    use secrecy::SecretString;
    use url::Url;

    use crate::{
        jmap::{JmapAuth, JmapBackend, JmapConfig},
        pim::{
            PimEnvelopeList, PimFlag, PimFlagIana, PimMailboxList, PimMessageAdd, PimSecret,
            PimSecretMemo, PimSubmit, Result,
        },
    };

    vocab! {
        Test, TestYield, TestOutput {
            Net(group io_net::net_group),
            Exec(ProcessExec),
        }
    }

    const IO: Io<Test> = Io::new();

    /// Stalwart's session resource, its capabilities cut down to mail and
    /// submission.
    const SESSION: &str = r#"{"capabilities":{"urn:ietf:params:jmap:core":{"maxSizeUpload":50000000,"maxConcurrentUpload":4,"maxSizeRequest":10000000,"maxConcurrentRequests":4,"maxCallsInRequest":16,"maxObjectsInGet":500,"maxObjectsInSet":500,"collationAlgorithms":["i;ascii-numeric","i;ascii-casemap","i;unicode-casemap"]},"urn:ietf:params:jmap:mail":{},"urn:ietf:params:jmap:submission":{}},"accounts":{"b":{"name":"test@pimalaya.org","isPersonal":true,"isReadOnly":false,"accountCapabilities":{"urn:ietf:params:jmap:mail":{},"urn:ietf:params:jmap:submission":{}}}},"primaryAccounts":{"urn:ietf:params:jmap:mail":"b","urn:ietf:params:jmap:submission":"b"},"username":"test@pimalaya.org","apiUrl":"http://localhost:28080/jmap/","downloadUrl":"http://localhost:28080/jmap/download/{accountId}/{blobId}/{name}?accept={type}","uploadUrl":"http://localhost:28080/jmap/upload/{accountId}/","eventSourceUrl":"http://localhost:28080/jmap/eventsource/?types={types}&closeafter={closeafter}&ping={ping}","state":"ba75724d"}"#;

    /// Stalwart's mailboxes in the order one of its runs gave them, the
    /// nested one given a `sortOrder`.
    const MAILBOXES: &str = r#"["Mailbox/get",{"accountId":"b","state":"scy","list":[{"id":"i","name":"2024","parentId":"h","role":null,"sortOrder":1,"isSubscribed":false,"totalEmails":1,"unreadEmails":0,"totalThreads":1,"unreadThreads":0},{"id":"a","name":"Inbox","parentId":null,"role":"inbox","sortOrder":0,"isSubscribed":true,"totalEmails":12,"unreadEmails":5,"totalThreads":11,"unreadThreads":5},{"id":"c","name":"Junk Mail","parentId":null,"role":"junk","sortOrder":0,"isSubscribed":true,"totalEmails":0,"unreadEmails":0,"totalThreads":0,"unreadThreads":0},{"id":"d","name":"Drafts","parentId":null,"role":"drafts","sortOrder":0,"isSubscribed":true,"totalEmails":1,"unreadEmails":1,"totalThreads":1,"unreadThreads":1},{"id":"h","name":"Archive","parentId":null,"role":"archive","sortOrder":0,"isSubscribed":false,"totalEmails":2,"unreadEmails":0,"totalThreads":2,"unreadThreads":0},{"id":"b","name":"Deleted Items","parentId":null,"role":"trash","sortOrder":0,"isSubscribed":true,"totalEmails":1,"unreadEmails":0,"totalThreads":1,"unreadThreads":0},{"id":"e","name":"Sent Items","parentId":null,"role":"sent","sortOrder":0,"isSubscribed":true,"totalEmails":2,"unreadEmails":0,"totalThreads":2,"unreadThreads":0}],"notFound":[]},"0"]"#;

    /// An empty page of a mailbox.
    const EMPTY: &str = r#"["Email/query",{"accountId":"b","queryState":"shm","canCalculateChanges":true,"position":0,"ids":[],"total":0},"0"],["Email/get",{"accountId":"b","state":"shm","list":[],"notFound":[]},"1"]"#;

    /// The message the send tests submit.
    const MESSAGE: &[u8] = b"From: test@pimalaya.org\r\nTo: test@pimalaya.org\r\n\r\nHi\r\n";

    /// An HTTP response as Stalwart sends it.
    fn http(status: &str, kind: &str, body: &str) -> Vec<u8> {
        let head = format!(
            "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\n\
            date: Tue, 15 Dec 2026 21:15:11 GMT\r\n\r\n",
            body.len()
        );
        (head + body).into_bytes()
    }

    /// The session resource, `extra` JSON members added.
    fn session() -> Vec<u8> {
        http("200 OK", "application/json; charset=utf-8", SESSION)
    }

    /// The answer of an API request, its method responses `responses`.
    fn api(responses: &str) -> Vec<u8> {
        let body = format!("{{\"methodResponses\":[{responses}],\"sessionState\":\"ba75724d\"}}");
        http("200 OK", "application/json; charset=utf-8", &body)
    }

    /// A refusal as Stalwart words it (RFC 7807).
    fn problem(status: &str, title: &str) -> Vec<u8> {
        let code = &status[..3];
        let body = format!(
            "{{\"type\":\"about:blank\",\"status\":{code},\"title\":\"{title}\",\
            \"detail\":\"You have to authenticate first.\"}}"
        );
        http(status, "application/problem+json", &body)
    }

    /// The host, by hand: each request answered with the next of
    /// `answers`, the check of an idle connection finding it alive, each
    /// secret command printing `s3cret`; it keeps each request whole and
    /// its other asks.
    #[derive(Default)]
    struct Hand {
        answers: VecDeque<Vec<u8>>,
        written: Vec<u8>,
        pending: VecDeque<u8>,
        requests: Vec<String>,
        asked: Vec<String>,
    }

    impl Hand {
        fn new(answers: Vec<Vec<u8>>) -> Self {
            let answers = answers.into();
            Self {
                answers,
                ..Default::default()
            }
        }

        fn pump<T>(&mut self, coroutine: impl Future<Output = T>) -> T {
            let coroutine = pin!(coroutine);
            let mut buffer = ReadBuffer::new(1024, 1 << 20);
            let mut pump = Pump::<Test, _, _>::new(coroutine, &mut buffer);

            loop {
                let (request, mut answer) = match pump.resume() {
                    PumpState::Yielded { request, answer } => (request, answer),
                    PumpState::Complete(output) => return output,
                };

                match request {
                    TestYield::Exec(command) => {
                        self.asked.push(format!("exec {:?}", command.argv));
                        let output = ProcessOutput {
                            status: Some(0),
                            stdout: b"s3cret\n".to_vec(),
                            stderr: Vec::new(),
                        };
                        answer.reply(TestOutput::Exec(output));
                    }
                    TestYield::Net(NetYield::Connect(to)) => {
                        self.asked.push(format!("connect {:?}", to.endpoint));
                        answer.reply(TestOutput::Net(NetOutput::Connect(Ok(Handle(0)))));
                    }
                    TestYield::Net(NetYield::Close(_)) => {
                        self.asked.push(String::from("close"));
                        answer.reply(TestOutput::Net(NetOutput::Close(Ok(()))));
                    }
                    TestYield::Net(NetYield::Write(params)) => {
                        self.written.extend(params.bytes);
                        answer.reply(TestOutput::Net(NetOutput::Write(Ok(()))));
                    }
                    TestYield::Net(NetYield::Read(params)) if params.timeout.is_some() => {
                        answer.fail::<NetRead>(NetError::TimedOut);
                    }
                    TestYield::Net(NetYield::Read(params)) => {
                        if self.pending.is_empty() {
                            let request = String::from_utf8_lossy(&self.written);
                            self.requests.push(request.into_owned());
                            self.written.clear();
                            self.pending.extend(self.answers.pop_front().unwrap());
                        }
                        let spare = answer.spare(params.handle).unwrap();
                        let n = spare.len().min(self.pending.len());
                        for (slot, byte) in spare.iter_mut().zip(self.pending.drain(..n)) {
                            *slot = byte;
                        }
                        answer.filled(params.handle, n);
                    }
                    _ => panic!("unexpected request"),
                }
            }
        }

        /// The request line of each request.
        fn lines(&self) -> Vec<&str> {
            let lines = self.requests.iter().map(|r| r.lines().next().unwrap());
            lines.collect()
        }
    }

    /// The password printed by `pass show jmap`, kept in `memo`.
    fn command(memo: &Arc<PimSecretMemo>) -> PimSecret {
        let argv = Vec::from(["pass", "show", "jmap"].map(String::from));
        let memo = memo.clone();
        PimSecret::Command { argv, memo }
    }

    /// A backend on the local Stalwart signing in with `auth`, the ids
    /// a send goes through looked up.
    fn backend(auth: JmapAuth) -> JmapBackend {
        let config = JmapConfig {
            server: Url::parse("http://localhost:28080/jmap/session").unwrap(),
            alpn: Vec::new(),
            auth,
            identity_id: None,
            drafts_mailbox_id: None,
            sent_mailbox_id: None,
        };
        JmapBackend {
            config,
            session: None,
        }
    }

    /// HTTP Basic as `test@pimalaya.org`, its password printed by a
    /// command kept in `memo`.
    fn basic(memo: &Arc<PimSecretMemo>) -> JmapBackend {
        let username = String::from("test@pimalaya.org");
        let password = command(memo);
        backend(JmapAuth::Basic { username, password })
    }

    /// The error of `result`, its code name and its text.
    fn failure<T>(result: Result<T>) -> (&'static str, String) {
        let err = result.err().expect("an error");
        (err.code.name(), err.text)
    }

    /// The session resource is read once, its secret command run once,
    /// and kept for the next calls on the same connection.
    #[test]
    fn the_session_is_read_once_and_kept() {
        let mut backend = basic(&Arc::default());
        let mut hand = Hand::new(vec![session(), api(MAILBOXES), api(MAILBOXES)]);

        hand.pump(backend.mailbox_list(IO, false)).unwrap();
        hand.pump(backend.mailbox_list(IO, false)).unwrap();

        let lines = [
            "GET /jmap/session HTTP/1.1",
            "POST /jmap/ HTTP/1.1",
            "POST /jmap/ HTTP/1.1",
        ];
        assert_eq!(hand.lines(), lines);
        let connect = r#"connect Tcp { host: "localhost", port: 28080 }"#;
        assert_eq!(hand.asked, [r#"exec ["pass", "show", "jmap"]"#, connect]);
    }

    /// Each scheme puts its header on every request: HTTP Basic the
    /// username and the secret in base64, a bearer token after `Bearer`,
    /// a header value as is.
    #[test]
    fn each_scheme_builds_its_header() {
        let raw = |value: &str| PimSecret::Raw(SecretString::from(value));
        let username = String::from("test@pimalaya.org");
        let cases = [
            (
                JmapAuth::Basic {
                    username,
                    password: raw("P!malaya-test-2026"),
                },
                "Basic dGVzdEBwaW1hbGF5YS5vcmc6UCFtYWxheWEtdGVzdC0yMDI2",
            ),
            (JmapAuth::Bearer(raw("t0ken")), "Bearer t0ken"),
            (JmapAuth::Header(raw("Token x")), "Token x"),
        ];

        for (auth, header) in cases {
            let mut backend = backend(auth);
            let mut hand = Hand::new(vec![session(), api(MAILBOXES)]);
            hand.pump(backend.mailbox_list(IO, false)).unwrap();
            for request in &hand.requests {
                let header = format!("\r\nauthorization: {header}\r\n");
                assert!(
                    request.to_lowercase().contains(&header.to_lowercase()),
                    "{request}"
                );
            }
        }
    }

    /// A credential the server refuses (HTTP 401) fails the call as
    /// io-jmap words it, closes the connection and forgets the secret: the
    /// next call runs its command again.
    #[test]
    fn a_refused_credential_is_forgotten() {
        let memo = Arc::default();
        let mut backend = basic(&memo);
        let unauthorized = problem("401 Unauthorized", "Unauthorized");
        let mut hand = Hand::new(vec![unauthorized, session(), api(MAILBOXES)]);

        let failed = failure(hand.pump(backend.mailbox_list(IO, false)));
        let text = String::from("JMAP session-get failed: HTTP 401");
        assert_eq!(failed, ("backend", text));
        assert!(memo.lock().unwrap().is_empty());
        hand.pump(backend.mailbox_list(IO, false)).unwrap();

        let asked = Vec::from_iter(hand.asked.iter().map(|ask| &ask[..5]));
        assert_eq!(asked, ["exec ", "conne", "close", "exec ", "conne"]);
    }

    /// Mailboxes list by `sortOrder`, then name, whatever the server's
    /// order, their roles read, their counts kept only when asked; an
    /// object that does not deserialize is an item error under its id.
    #[test]
    fn mailboxes_list_in_their_rfc_order() {
        let mut backend = basic(&Arc::default());
        let unparsed = MAILBOXES.replace(r#""name":"Junk Mail""#, r#""name":42"#);
        let mut hand = Hand::new(vec![session(), api(MAILBOXES), api(&unparsed)]);

        let listed = hand.pump(backend.mailbox_list(IO, true)).unwrap();
        let rows = listed.mailboxes.iter().map(|m| {
            let role = m.role.map_or("", |role| role.name());
            (m.id.as_str(), m.name.as_str(), role, m.total, m.unread)
        });
        let expected = [
            ("h", "Archive", "archive", Some(2), Some(0)),
            ("b", "Deleted Items", "trash", Some(1), Some(0)),
            ("d", "Drafts", "drafts", Some(1), Some(1)),
            ("a", "Inbox", "inbox", Some(12), Some(5)),
            ("c", "Junk Mail", "junk", Some(0), Some(0)),
            ("e", "Sent Items", "sent", Some(2), Some(0)),
            ("i", "2024", "", Some(1), Some(0)),
        ];
        assert_eq!(Vec::from_iter(rows), expected);
        assert!(listed.errors.is_empty());

        let listed = hand.pump(backend.mailbox_list(IO, false)).unwrap();
        let counts = listed.mailboxes.iter().map(|m| (m.total, m.unread));
        assert!(counts.into_iter().all(|counts| counts == (None, None)));
        let [(id, err)] = listed.errors.as_slice() else {
            panic!("one item error expected");
        };
        let text = "Cannot read the object the JMAP server answered";
        assert_eq!(
            (id.as_deref(), err.code.name()),
            (Some("c"), "mailbox-unreadable")
        );
        assert_eq!((err.text.as_str(), err.sources.len()), (text, 1));
    }

    /// A mailbox is found by its id, else its name, else its role, and
    /// listed by its id.
    #[test]
    fn a_mailbox_resolves_by_id_then_name_then_role() {
        let mut backend = basic(&Arc::default());
        let mut answers = vec![session()];
        for _ in 0..4 {
            answers.extend([api(MAILBOXES), api(EMPTY)]);
        }
        let mut hand = Hand::new(answers);

        for mailbox in ["e", "Sent Items", "SENT", "2024"] {
            hand.pump(backend.envelope_list(IO, mailbox, 1, Some(5), false))
                .unwrap();
        }

        let queried = hand.requests.iter().filter(|r| r.contains("Email/query"));
        let filters = queried.map(|r| {
            let at = r.find(r#""inMailbox":""#).unwrap() + 13;
            &r[at..at + 1]
        });
        assert_eq!(Vec::from_iter(filters), ["e", "e", "e", "i"]);
    }

    /// A mailbox no listed one stands for is `mailbox-not-found`, a name
    /// or a role several carry an error naming their ids; neither queries
    /// the mailbox.
    #[test]
    fn a_mailbox_not_listed_once_is_refused() {
        let mut backend = basic(&Arc::default());
        let twins = MAILBOXES
            .replace(r#""name":"Archive""#, r#""name":"2024""#)
            .replace(r#""role":"junk""#, r#""role":"sent""#);
        let answers = vec![session(), api(MAILBOXES), api(&twins), api(&twins)];
        let mut hand = Hand::new(answers);

        let mut list = |mailbox| hand.pump(backend.envelope_list(IO, mailbox, 1, None, false));
        let not_found = failure(list("Archive/2024"));
        let named = failure(list("2024"));
        let roled = failure(list("sent"));

        let text = String::from("Mailbox `Archive/2024` not found");
        assert_eq!(not_found, ("mailbox-not-found", text));
        let text = "Several mailboxes are named `2024` (h, i): pass the mailbox id";
        assert_eq!(named, ("backend", String::from(text)));
        let text = "Several mailboxes carry the `sent` role (c, e): pass the mailbox id, or set \
            `mailbox.alias.sent` in your configuration";
        assert_eq!(roled, ("backend", String::from(text)));
        assert!(!hand.requests.iter().any(|r| r.contains("Email/query")));
    }

    /// A page is the query's window, the newest `sentAt` first, its total
    /// computed, a page following below it; each envelope reads its set
    /// keywords as flags in the contract's order, its first message id,
    /// its date with its offset; an object that does not deserialize is
    /// an item error.
    #[test]
    fn a_page_of_envelopes_reads_the_query() {
        let mut backend = basic(&Arc::default());
        let page = r#"["Email/query",{"accountId":"b","queryState":"shm","canCalculateChanges":true,"position":2,"ids":["biaaaaak","zz"],"total":12},"0"],["Email/get",{"accountId":"b","state":"shm","list":[{"id":"biaaaaak","keywords":{"$flagged":true,"$important":true,"$seen":true,"$draft":false,"later":true},"subject":"Server maintenance window","from":[{"name":"Bob Durand","email":"bob@example.net"}],"to":[{"name":null,"email":"test@pimalaya.org"}],"sentAt":"2025-10-19T00:30:00+02:00","size":356,"hasAttachment":false,"messageId":["m1@seed.pimalaya.test","m2@seed.pimalaya.test"],"inReplyTo":["r@seed.pimalaya.test"]},{"id":"zz","keywords":42}],"notFound":[]},"1"]"#;
        let last = page.replace(r#""total":12"#, r#""total":4"#);
        let answers = vec![
            session(),
            api(MAILBOXES),
            api(page),
            api(MAILBOXES),
            api(&last),
        ];
        let mut hand = Hand::new(answers);

        let listed = hand.pump(backend.envelope_list(IO, "inbox", 2, Some(2), false));
        let listed = listed.unwrap();

        let query = hand
            .requests
            .iter()
            .find(|r| r.contains("Email/query"))
            .unwrap();
        let args = r#""calculateTotal":true,"filter":{"inMailbox":"a"},"limit":2,"position":2,"sort":[{"isAscending":false,"property":"sentAt"}]"#;
        assert!(query.contains(args), "{query}");
        assert_eq!((listed.more, listed.total), (true, Some(12)));
        let [envelope] = listed.envelopes.as_slice() else {
            panic!("one envelope expected");
        };
        let flags = Vec::from_iter(envelope.flags.iter().map(|flag| flag.raw.as_str()));
        assert_eq!(flags, ["$seen", "$flagged", "$important", "later"]);
        let date = envelope.date.map(|date| date.to_rfc3339());
        assert_eq!(date.as_deref(), Some("2025-10-19T00:30:00+02:00"));
        let ids = (
            envelope.message_id.as_deref(),
            envelope.in_reply_to.as_slice(),
        );
        assert_eq!(
            ids,
            (
                Some("m1@seed.pimalaya.test"),
                &[String::from("r@seed.pimalaya.test")][..]
            )
        );
        let names = (
            envelope.from[0].name.as_deref(),
            envelope.to[0].name.as_deref(),
        );
        assert_eq!(names, (Some("Bob Durand"), None));
        let sizes = (envelope.size, envelope.has_attachment);
        assert_eq!(sizes, (Some(356), Some(false)));
        let [(id, err)] = listed.errors.as_slice() else {
            panic!("one item error expected");
        };
        assert_eq!(
            (id.as_deref(), err.code.name()),
            (Some("zz"), "message-unreadable")
        );

        let listed = hand.pump(backend.envelope_list(IO, "inbox", 2, Some(2), false));
        assert!(!listed.unwrap().more);
    }

    /// A send checks the submission capability, looks up the identity and
    /// the drafts and sent mailboxes, uploads the message, then imports it
    /// as a draft and submits it, moving it to the sent mailbox; ids
    /// configured skip their lookups.
    #[test]
    fn a_send_uploads_imports_and_submits() {
        let upload = r#"{"accountId":"b","blobId":"blob1","type":"message/rfc822","size":51}"#;
        let upload = http("201 Created", "application/json; charset=utf-8", upload);
        let identities = r#"["Identity/get",{"accountId":"b","state":"sc2","list":[{"id":"b","name":"test@pimalaya.org","email":"test@pimalaya.org","replyTo":null,"bcc":null,"textSignature":"","htmlSignature":"","mayDelete":true}],"notFound":[]},"0"]"#;
        let imported = r#"["Email/import",{"accountId":"b","oldState":"shm","newState":"shq","created":{"outgoing":{"id":"deaaaabe","threadId":"z","blobId":"blob2","size":51}}},"0"]"#;
        let submitted = r#"["EmailSubmission/set",{"accountId":"b","newState":"shu","created":{"outgoing":{"id":"j","sendAt":"2026-12-15T21:15:23Z","undoStatus":"pending"}}},"0"],["Email/set",{"accountId":"b","oldState":"shq","newState":"shy","updated":{"deaaaabe":null}},"0"]"#;
        let mut backend = basic(&Arc::default());
        let answers = [session(), api(identities), api(MAILBOXES), upload.clone()];
        let mut hand = Hand::new([&answers[..], &[api(imported), api(submitted)]].concat());

        hand.pump(backend.submit(IO, MESSAGE)).unwrap();

        let names = hand.requests.iter().map(|r| match r.find("[[\"") {
            Some(at) => &r[at + 3..at + 3 + r[at + 3..].find('"').unwrap()],
            None => r.lines().next().unwrap(),
        });
        let names = Vec::from_iter(names);
        let expected = [
            "GET /jmap/session HTTP/1.1",
            "Identity/get",
            "Mailbox/get",
            "POST /jmap/upload/b/ HTTP/1.1",
            "Email/import",
            "EmailSubmission/set",
        ];
        assert_eq!(names, expected);
        assert!(hand.requests[3].ends_with(str::from_utf8(MESSAGE).unwrap()));
        assert!(hand.requests[4].contains(r#""mailboxIds":{"d":true}"#));
        let moved = r#""mailboxIds/d":null,"mailboxIds/e":true"#;
        assert!(hand.requests[5].contains(r#""identityId":"b""#));
        assert!(hand.requests[5].contains(moved), "{}", hand.requests[5]);

        let mut backend = basic(&Arc::default());
        backend.config.identity_id = Some(String::from("b"));
        backend.config.drafts_mailbox_id = Some(String::from("d"));
        backend.config.sent_mailbox_id = Some(String::from("e"));
        let answers = vec![session(), upload, api(imported), api(submitted)];
        let mut hand = Hand::new(answers);
        hand.pump(backend.submit(IO, MESSAGE)).unwrap();
        assert_eq!(hand.requests.len(), 4);
    }

    /// A session without the submission capability refuses the send before
    /// any upload.
    #[test]
    fn a_session_without_submission_refuses_the_send() {
        let mut backend = basic(&Arc::default());
        let bare = SESSION.replace(r#","urn:ietf:params:jmap:submission":{}}"#, "}");
        let bare = http("200 OK", "application/json; charset=utf-8", &bare);
        let mut hand = Hand::new(vec![bare]);

        let failed = failure(hand.pump(backend.submit(IO, MESSAGE)));

        let text = "Cannot `submit` over jmap: the server does not advertise \
            `urn:ietf:params:jmap:submission`; send over SMTP with `--backend smtp`";
        assert_eq!(failed, ("unsupported", String::from(text)));
        assert_eq!(hand.requests.len(), 1);
    }

    /// A submission refused for its recipients is `recipient-refused`,
    /// naming them; refused otherwise, its SetError words it; the staged
    /// draft is destroyed either way.
    #[test]
    fn a_refused_submission_is_worded_and_coded() {
        let upload = r#"{"accountId":"b","blobId":"blob1","type":"message/rfc822","size":51}"#;
        let upload = http("201 Created", "application/json; charset=utf-8", upload);
        let imported = r#"["Email/import",{"accountId":"b","oldState":"shm","newState":"shq","created":{"outgoing":{"id":"deaaaabe","threadId":"z","blobId":"blob2","size":51}}},"0"]"#;
        let destroyed = r#"["Email/set",{"accountId":"b","oldState":"shq","newState":"shy","destroyed":["deaaaabe"]},"0"]"#;
        let refusals = [
            r#"{"type":"invalidRecipients","invalidRecipients":["nobody@invalid"],"description":"Invalid recipients."}"#,
            r#"{"type":"noRecipients","description":"No recipients found in email"}"#,
        ];
        let mut failures = Vec::new();

        for refusal in refusals {
            let mut backend = basic(&Arc::default());
            backend.config.identity_id = Some(String::from("b"));
            backend.config.drafts_mailbox_id = Some(String::from("d"));
            backend.config.sent_mailbox_id = Some(String::from("e"));
            let refused = format!(
                r#"["EmailSubmission/set",{{"accountId":"b","notCreated":{{"outgoing":{refusal}}}}},"0"]"#
            );
            let answers = [session(), upload.clone(), api(imported)];
            let mut hand = Hand::new([&answers[..], &[api(&refused), api(destroyed)]].concat());
            failures.push(failure(hand.pump(backend.submit(IO, MESSAGE))));
            assert!(hand.requests[4].contains(r#""destroy":["deaaaabe"]"#));
        }

        let invalid = "JMAP server refused the recipients nobody@invalid: invalidRecipients: \
            Invalid recipients";
        let none = "Submit JMAP message error: noRecipients: No recipients found in email";
        let expected = [
            ("recipient-refused", String::from(invalid)),
            ("backend", String::from(none)),
        ];
        assert_eq!(failures, expected);
    }

    /// A copy is uploaded and imported into the mailbox, a role resolved
    /// as listed, its flags as keywords; its id the created email's.
    #[test]
    fn a_copy_is_imported_with_its_keywords() {
        let upload = r#"{"accountId":"b","blobId":"blob1","type":"message/rfc822","size":51}"#;
        let upload = http("201 Created", "application/json; charset=utf-8", upload);
        let imported = r#"["Email/import",{"accountId":"b","oldState":"shm","newState":"shq","created":{"new":{"id":"deaaaabg","threadId":"z","blobId":"blob2","size":51}}},"0"]"#;
        let mut backend = basic(&Arc::default());
        let mut hand = Hand::new(vec![session(), api(MAILBOXES), upload, api(imported)]);
        let flags = [
            PimFlag::from_iana(PimFlagIana::Seen),
            PimFlag::from_raw("later"),
        ];

        let id = hand.pump(backend.message_add(IO, "sent", MESSAGE, &flags));

        assert_eq!(id.unwrap().as_deref(), Some("deaaaabg"));
        let import = r#""keywords":{"$seen":true,"later":true},"mailboxIds":{"e":true}"#;
        assert!(hand.requests[3].contains(import), "{}", hand.requests[3]);
    }

    /// A server holding the message already (`alreadyExists`) has its
    /// email filed in the mailbox with the keywords instead, its id given;
    /// a filing it refuses fails the copy.
    #[test]
    fn a_message_held_already_is_filed() {
        let upload = r#"{"accountId":"b","blobId":"blob1","type":"message/rfc822","size":51}"#;
        let upload = http("201 Created", "application/json; charset=utf-8", upload);
        let exists = r#"["Email/import",{"accountId":"b","oldState":"shm","newState":"shm","notCreated":{"new":{"type":"alreadyExists","existingId":"deaaaabe","description":"Duplicate"}}},"0"]"#;
        let filed = r#"["Email/set",{"accountId":"b","oldState":"shm","newState":"shq","updated":{"deaaaabe":null}},"0"]"#;
        let refused = r#"["Email/set",{"accountId":"b","oldState":"shm","newState":"shm","notUpdated":{"deaaaabe":{"type":"forbidden","description":"No way."}}},"0"]"#;
        let mut backend = basic(&Arc::default());
        let answers = [
            session(),
            api(MAILBOXES),
            upload.clone(),
            api(exists),
            api(filed),
        ];
        let more = [api(MAILBOXES), upload, api(exists), api(refused)];
        let mut hand = Hand::new([&answers[..], &more[..]].concat());
        let flags = [PimFlag::from_iana(PimFlagIana::Seen)];

        let id = hand.pump(backend.message_add(IO, "Archive", MESSAGE, &flags));
        let failed = failure(hand.pump(backend.message_add(IO, "Archive", MESSAGE, &flags)));

        assert_eq!(id.unwrap().as_deref(), Some("deaaaabe"));
        let set = r#"{"deaaaabe":{"keywords/$seen":true,"mailboxIds/h":true}}"#;
        assert!(hand.requests[4].contains(set), "{}", hand.requests[4]);
        let text = "JMAP server holds the message as `deaaaabe` but could not file it: JMAP \
            server refused the write: forbidden: No way";
        assert_eq!(failed, ("backend", String::from(text)));
    }

    /// A request the server throttles (HTTP 429) is `rate-limited`, one it
    /// forbids (HTTP 403, or a method error `forbidden`)
    /// `permission-denied`, whichever request it answers.
    #[test]
    fn throttled_and_forbidden_requests_are_coded() {
        let forbidden = r#"["error",{"type":"forbidden","description":"Not yours."},"0"]"#;
        let answers = vec![
            problem("429 Too Many Requests", "Too Many Requests"),
            session(),
            problem("403 Forbidden", "Forbidden"),
            api(forbidden),
        ];
        let mut hand = Hand::new(answers);
        let mut backend = basic(&Arc::default());

        let codes = [(); 3].map(|()| failure(hand.pump(backend.mailbox_list(IO, false))).0);

        assert_eq!(
            codes,
            ["rate-limited", "permission-denied", "permission-denied"]
        );
    }
}
