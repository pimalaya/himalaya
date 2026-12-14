//! # JMAP send
//!
//! [`jmap_email_send`], the coroutine a JMAP send runs once its message is
//! uploaded: `Email/import` as a draft, `EmailSubmission/set`, then, on a
//! refused submission, `Email/set` destroying the email it imported.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use io_free::io::Io;
use io_http::coroutine::Http;
use io_jmap::{
    client::JmapClientState,
    rfc8621::{
        email::{
            import::{JmapEmailImportArgs, jmap_email_import},
            set::{JmapEmailPatch, JmapEmailSetArgs, jmap_email_set},
        },
        email_submission::set::{
            JmapEmailSubmissionCreate, JmapEmailSubmissionSetArgs, jmap_email_submission_set,
        },
    },
};
use io_net::NetIo;
use log::warn;
use pimalaya_cli::sanitize;

use crate::jmap::{
    backend::{Imported, imported, submission_error},
    error::format_set_error,
};

/// The creation id of the email a send imports, and of its submission.
const OUTGOING: &str = "outgoing";

/// What a send submits: the uploaded message, the identity sending it,
/// the drafts mailbox it is staged in and the sent mailbox it moves to.
#[derive(Clone, Debug)]
pub struct JmapEmailSendParams {
    /// The blob of the uploaded message.
    pub blob_id: String,
    /// The identity the submission is sent under.
    pub identity_id: String,
    /// The mailbox the email is imported into as a draft.
    pub drafts_id: String,
    /// The mailbox the email moves to once submitted, `None` leaving it in
    /// the drafts mailbox.
    pub sent_id: Option<String>,
}

/// Imports the uploaded message as a draft, then submits it, filing it as
/// sent on success (`onSuccessUpdateEmail`, RFC 8621 section 7.5).
///
/// An existing email (`alreadyExists`, RFC 8621 section 4.8) is submitted
/// instead. A refused submission destroys only the email the import made,
/// and the refusal is the result whatever the destroy does.
pub async fn jmap_email_send<V: NetIo>(
    io: Io<V>,
    state: &mut JmapClientState,
    params: JmapEmailSendParams,
) -> Result<()> {
    let http = Io::<Http>::new();
    let (session, auth) = state.context()?;

    let imports = imports(params.blob_id, &params.drafts_id);
    let import = jmap_email_import(http, &session, &auth, imports);
    let (email_id, created) = match imported(state.run(io, import).await?, OUTGOING)? {
        Imported::Created(Some(id)) => (id, true),
        Imported::Existing(id) => (id, false),
        Imported::Created(None) => bail!("Email/import response did not include an email id"),
    };

    let mut submissions = BTreeMap::new();
    submissions.insert(
        OUTGOING.to_string(),
        JmapEmailSubmissionCreate {
            identity_id: params.identity_id,
            email_id: email_id.clone(),
            envelope: None,
        },
    );

    let mut sent = JmapEmailPatch::default()
        .unset_keyword("$draft")
        .set_keyword("$seen");
    if let Some(sent_id) = params.sent_id {
        sent = sent
            .remove_from_mailbox(params.drafts_id)
            .add_to_mailbox(sent_id);
    }

    let args = JmapEmailSubmissionSetArgs {
        create: submissions,
        on_success_update_email: Some(BTreeMap::from([(format!("#{OUTGOING}"), sent)])),
        on_success_destroy_email: None,
    };
    let submit = jmap_email_submission_set(http, &session, &auth, args);
    let submission = state.run(io, submit).await;

    let draft = sanitize::text(&email_id).into_owned();

    let output = match submission {
        Ok(output) => output,
        Err(err) if created => {
            warn!("send failed and may have gone out, the draft {draft} is kept");
            return Err(err.into());
        }
        Err(err) => return Err(err.into()),
    };

    if let Some(err) = output.not_created.values().next() {
        if created {
            let destroy = JmapEmailSetArgs {
                destroy: Some(vec![email_id.clone()]),
                ..Default::default()
            };
            let destroy = jmap_email_set(http, &session, &auth, destroy);

            match state.run(io, destroy).await {
                Ok(set) => {
                    if let Some(err) = set.not_destroyed.get(&email_id) {
                        let err = format_set_error(err);
                        warn!("send refused, but the draft {draft} stays{err}");
                    }
                }
                Err(err) => {
                    let err = sanitize::text(&err.to_string()).into_owned();
                    warn!("send refused, but the draft {draft} stays: {err}");
                }
            }
        }

        return Err(submission_error(err));
    }

    match output.email_set {
        Some(Err(err)) => {
            let err = err.to_string();
            warn!(
                "message sent, but it stays a draft: {}",
                sanitize::text(&err)
            );
        }
        Some(Ok(set)) => {
            for err in set.not_updated.values() {
                let err = format_set_error(err);
                warn!("message sent, but it stays a draft{err}");
            }
        }
        None => {}
    }

    Ok(())
}

/// The import of the blob `blob_id` into `drafts_id`, flagged `$draft`,
/// under [`OUTGOING`].
fn imports(blob_id: String, drafts_id: &str) -> BTreeMap<String, JmapEmailImportArgs> {
    let mailbox_ids = BTreeMap::from([(drafts_id.to_string(), true)]);
    let keywords = BTreeMap::from([("$draft".to_string(), true)]);

    BTreeMap::from([(
        OUTGOING.to_string(),
        JmapEmailImportArgs {
            blob_id,
            mailbox_ids,
            keywords: Some(keywords),
            received_at: None,
        },
    )])
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, pin::pin, sync::Arc};

    use anyhow::Result;
    use io_free::{
        buffer::{Handle, ReadBuffer},
        io::Io,
        pump::{Pump, PumpState},
        vocab::Yields,
    };
    use io_jmap::{client::JmapClientState, rfc8620::session::JmapSession};
    use io_net::{
        Net, NetAnswer, NetClose, NetError, NetRead, NetWrite, NetYield, connect::NetConnect,
    };
    use secrecy::SecretString;
    use serde_json::{Value, json};

    use crate::{
        error::ErrorCode,
        jmap::send::{JmapEmailSendParams, jmap_email_send},
    };

    /// A method response the server answers a call with: its name and its
    /// arguments.
    type Answer = (&'static str, Value);

    /// A state over a session whose API lives on a plain HTTP origin, its
    /// idle connection reused without a probe read.
    fn state() -> JmapClientState {
        let session: JmapSession = serde_json::from_value(json!({
            "username": "user",
            "accounts": {},
            "primaryAccounts": { "urn:ietf:params:jmap:mail": "A" },
            "capabilities": {},
            "apiUrl": "http://jmap.example.org/api",
            "downloadUrl": "http://jmap.example.org/download/{accountId}/{blobId}",
            "uploadUrl": "http://jmap.example.org/upload/{accountId}",
            "eventSourceUrl": "http://jmap.example.org/events",
            "state": "s",
        }))
        .unwrap();

        let mut state = JmapClientState::new(SecretString::from("token"));
        state.http.probe = false;
        state.session = Some(Arc::new(session));
        state
    }

    /// The method call of the HTTP request `bytes`, as `[name, args, id]`.
    fn call(bytes: &[u8]) -> Value {
        let request = String::from_utf8_lossy(bytes);
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        let body: Value = serde_json::from_str(body).unwrap();
        body["methodCalls"][0].clone()
    }

    /// The HTTP response answering `call` with `answer`.
    fn response(call: &Value, (name, args): Answer) -> Vec<u8> {
        let body = json!({ "methodResponses": [[name, args, call[2]]], "sessionState": "s" });
        let body = body.to_string();
        let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json";
        format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    /// Runs the send by hand, each request answered in turn from `answers`,
    /// returning its result and the calls it made as `[name, args, id]`.
    fn send(answers: Vec<Answer>) -> (Result<()>, Vec<Value>) {
        let mut state = state();
        let params = JmapEmailSendParams {
            blob_id: String::from("B1"),
            identity_id: String::from("I1"),
            drafts_id: String::from("D"),
            sent_id: Some(String::from("S")),
        };
        let mut answers: VecDeque<Answer> = answers.into();
        let mut calls = Vec::new();
        let mut written = Vec::new();
        let mut pending: VecDeque<u8> = VecDeque::new();

        let coroutine = pin!(jmap_email_send(Io::<Net>::new(), &mut state, params));
        let mut pump = Pump::<Net, _, _>::new(coroutine, ReadBuffer::new(4096, 1 << 20));

        let result = loop {
            let (ask, mut answer) = match pump.resume() {
                PumpState::Yielded { request, answer } => (request, answer),
                PumpState::Complete(result) => break result,
            };

            match ask {
                NetYield::Connect(_) => {
                    answer.reply(<Net as Yields<NetConnect>>::reply(Ok(Handle(0))));
                }
                NetYield::Write(write) => {
                    written.extend_from_slice(&write.bytes);
                    answer.reply(<Net as Yields<NetWrite>>::reply(Ok(())));
                }
                NetYield::Read(read) if read.timeout.is_some() => {
                    answer.fail::<NetRead>(NetError::TimedOut);
                }
                NetYield::Read(read) => {
                    if pending.is_empty() {
                        let sent = call(&written);
                        written.clear();
                        let next = answers.pop_front().expect("a call past the answers");
                        pending.extend(response(&sent, next));
                        calls.push(sent);
                    }

                    let spare = answer.spare(read.handle).unwrap();
                    let n = spare.len().min(pending.len());
                    for (byte, slot) in pending.drain(..n).zip(spare.iter_mut()) {
                        *slot = byte;
                    }
                    answer.filled(read.handle, n);
                }
                NetYield::Close(_) => {
                    answer.reply(<Net as Yields<NetClose>>::reply(Ok(())));
                }
                _ => panic!("a request past connects, reads, writes and closes"),
            }
        };

        assert!(answers.is_empty(), "answers never asked: {answers:?}");
        (result, calls)
    }

    /// The names of `calls`, in order.
    fn names(calls: &[Value]) -> Vec<&str> {
        calls.iter().map(|call| call[0].as_str().unwrap()).collect()
    }

    fn created() -> Answer {
        let email = json!({ "id": "E1", "blobId": "B1", "threadId": "T1", "size": 4 });
        ("Email/import", json!({ "created": { "outgoing": email } }))
    }

    fn refused() -> Answer {
        let err = json!({
            "type": "invalidRecipients",
            "invalidRecipients": ["nobody@example.org"],
        });
        (
            "EmailSubmission/set",
            json!({ "notCreated": { "outgoing": err } }),
        )
    }

    fn recipient_refused(result: Result<()>) {
        let err = result.unwrap_err();
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::RecipientRefused), "{err}");
    }

    /// The draft is imported, then submitted under the identity, filed as
    /// sent once the submission succeeds.
    #[test]
    fn a_send_imports_the_draft_then_submits_it() {
        let submitted = json!({ "created": { "outgoing": { "id": "S1" } } });
        let answers = vec![created(), ("EmailSubmission/set", submitted)];

        let (result, calls) = send(answers);

        result.unwrap();
        assert_eq!(names(&calls), ["Email/import", "EmailSubmission/set"]);
        let import = &calls[0][1]["emails"]["outgoing"];
        assert_eq!(import["blobId"], "B1");
        assert_eq!(import["mailboxIds"], json!({ "D": true }));
        let submission = &calls[1][1];
        assert_eq!(submission["create"]["outgoing"]["emailId"], "E1");
        assert_eq!(submission["create"]["outgoing"]["identityId"], "I1");
        let filed = &submission["onSuccessUpdateEmail"]["#outgoing"];
        assert_eq!(filed["mailboxIds/S"], true, "{filed}");
    }

    /// A refused submission destroys the email the import created, the
    /// refusal the result.
    #[test]
    fn a_refused_submission_destroys_the_email_it_created() {
        let destroyed = ("Email/set", json!({ "destroyed": ["E1"] }));

        let (result, calls) = send(vec![created(), refused(), destroyed]);

        recipient_refused(result);
        assert_eq!(
            names(&calls),
            ["Email/import", "EmailSubmission/set", "Email/set"]
        );
        assert_eq!(calls[2][1]["destroy"], json!(["E1"]));
    }

    /// A refused submission of an email the server held already destroys
    /// nothing.
    #[test]
    fn a_refused_submission_keeps_an_existing_email() {
        let err = json!({ "type": "alreadyExists", "existingId": "E9" });
        let existing = ("Email/import", json!({ "notCreated": { "outgoing": err } }));

        let (result, calls) = send(vec![existing, refused()]);

        recipient_refused(result);
        assert_eq!(names(&calls), ["Email/import", "EmailSubmission/set"]);
        assert_eq!(calls[1][1]["create"]["outgoing"]["emailId"], "E9");
    }

    /// A destroy refused or failing after a refused submission leaves the
    /// submission's refusal the result.
    #[test]
    fn a_failed_destroy_keeps_the_refusal() {
        let not_destroyed = json!({ "notDestroyed": { "E1": { "type": "forbidden" } } });
        let failures = [
            ("Email/set", not_destroyed),
            ("error", json!({ "type": "serverFail" })),
        ];

        for failure in failures {
            let (result, calls) = send(vec![created(), refused(), failure]);

            recipient_refused(result);
            assert_eq!(calls[2][1]["destroy"], json!(["E1"]));
        }
    }
}
