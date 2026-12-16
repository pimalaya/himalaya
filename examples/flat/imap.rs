//! The IMAP binding, as io-imap would hold it: it depends on the contract
//! and on the io-* crates only.

use std::{mem, str};

use chrono::{DateTime, FixedOffset};
use io_free::{io::Io, vocab::Yields};
use io_imap::{
    client::{ImapRunIo, ImapSession, error::ImapClientError},
    mailboxes::{imap_mailboxes_code_missing, imap_mailboxes_names, imap_mailboxes_same},
    messages::{add::imap_message_add, imap_messages_window, store::imap_messages_keyword},
    rfc3501::{
        append::ImapMessageAppendOptions, fetch::imap_message_fetch, list::imap_mailbox_list,
        login::ImapLoginError, select::imap_mailbox_select, status::imap_mailbox_status,
    },
    rfc7628::auth_oauthbearer::ImapAuthOauthbearerError,
    rfc7677::auth_scram_sha_256::ImapAuthScramSha256Error,
    sasl::{
        auth_login::ImapAuthLoginError, auth_plain::ImapAuthPlainError,
        auth_xoauth2::ImapAuthXoauth2Error,
    },
    send::ImapCommandFailure,
    session::{
        ImapSessionOpenError, ImapSessionOpenOptions, ImapSessionTransport, imap_session_connect,
        imap_session_start,
    },
    types::{
        body::{BodyStructure, SpecificFields},
        core::IString,
        envelope::Address,
        fetch::{MacroOrMessageDataItemNames, MessageDataItem, MessageDataItemName},
        flag::{Flag, FlagFetch, FlagNameAttribute},
        mailbox::{ListMailbox, Mailbox as ImapMailbox},
        response::{Code, StatusKind},
        sequence::SequenceSet,
        status::{StatusDataItem, StatusDataItemName},
    },
};
use io_net::NetAsk;
use io_process::ProcessExec;
use mime::{header::marker::MESSAGE_ID, tree::cst::MimeCst};

use crate::pim::{
    PimAddress, PimEnvelope, PimEnvelopeList, PimEnvelopes, PimError, PimErrorCode, PimFlag,
    PimFlagIana, PimMailbox, PimMailboxList, PimMailboxRole, PimMailboxes, PimMessageAdd, PimSasl,
    Result, pim_flags, pim_header_decode, pim_media_type, pim_message_id, pim_part_is_protocol,
    pim_part_marks_attachment,
};

/// The IMAP account, a plain library structure: where to connect, the
/// session options (STARTTLS, SASL-IR, ALPN, the ID sent once signed in)
/// and the SASL mechanism, skipped over a local socket.
pub struct ImapConfig {
    pub transport: ImapSessionTransport,
    pub session: ImapSessionOpenOptions,
    pub sasl: Option<PimSasl>,
}

/// The IMAP backend: its configuration and the session it keeps between
/// calls.
pub struct ImapBackend {
    pub config: ImapConfig,
    pub session: Option<ImapSession>,
}

impl ImapBackend {
    /// The kept session unless a failure lost it, else a new one, the lost
    /// one closed. A start failing closes its stream, and forgets the
    /// secret the server refused.
    pub async fn session<V: ImapRunIo + Yields<ProcessExec>>(
        &mut self,
        io: Io<V>,
    ) -> Result<&mut ImapSession> {
        match self.session.take() {
            Some(kept) if !kept.is_lost() => return Ok(self.session.insert(kept)),
            Some(lost) => {
                let _ = io.close(lost.handle).await;
            }
            None => {}
        }

        let (transport, opts) = (&self.config.transport, &self.config.session);
        let sasl = match (transport, &self.config.sasl) {
            (ImapSessionTransport::Unix(_), _) | (_, None) => None,
            (
                ImapSessionTransport::Tcp { host, port } | ImapSessionTransport::Tls { host, port },
                Some(sasl),
            ) => Some(sasl.creds(io, host, *port).await?),
        };

        let session = |err: ImapSessionOpenError| PimError::caused(PimErrorCode::Session, &err);
        let handle = imap_session_connect(io, transport, opts)
            .await
            .map_err(session)?;

        if let Err(err) = imap_session_start(io, handle, transport, sasl, opts.clone()).await {
            let _ = io.close(handle).await;

            let refused = match &err {
                ImapSessionOpenError::Login(ImapLoginError::Command(err))
                | ImapSessionOpenError::AuthLogin(ImapAuthLoginError::Command(err))
                | ImapSessionOpenError::AuthPlain(ImapAuthPlainError::Command(err))
                | ImapSessionOpenError::AuthOauthbearer(ImapAuthOauthbearerError::Command(err))
                | ImapSessionOpenError::AuthXoauth2(ImapAuthXoauth2Error::Command(err))
                | ImapSessionOpenError::AuthScramSha256(ImapAuthScramSha256Error::Command(err)) => {
                    matches!(err.failure, ImapCommandFailure::No(_))
                }
                ImapSessionOpenError::AuthOauthbearer(ImapAuthOauthbearerError::NoWithError {
                    ..
                })
                | ImapSessionOpenError::AuthXoauth2(ImapAuthXoauth2Error::NoWithError { .. }) => {
                    true
                }
                _ => false,
            };

            if refused && let Some(user) = self.config.sasl.as_ref().and_then(PimSasl::user) {
                user.secret.forget();
            }

            return Err(session(err));
        }

        Ok(self.session.insert(ImapSession::new(handle)))
    }
}

impl<V: ImapRunIo + Yields<ProcessExec>> PimMailboxList<V> for ImapBackend {
    /// `LIST "" "*"` without the `\Noselect` rows, `INBOX` named `Inbox`,
    /// the role the first known special-use attribute but `\Subscribed`;
    /// with `counts`, a `STATUS (MESSAGES UNSEEN)` per mailbox. A line
    /// that does not decode or a refused `STATUS` is an item error.
    async fn mailbox_list(&mut self, io: Io<V>, counts: bool) -> Result<PimMailboxes> {
        let session = self.session(io).await?;
        let reference = ImapMailbox::try_from("").map_err(|e| backend(e.to_string()))?;
        let pattern = ListMailbox::try_from("*").map_err(|e| backend(e.to_string()))?;
        let list = imap_mailbox_list(io, session.handle, reference, pattern);
        let listing = session.run(list).await.map_err(|err| {
            let code = refusal_code(&err, PimErrorCode::Backend);
            PimError::new(code, err.to_string())
        })?;

        let undecoded = |_| {
            let text = "Cannot decode a line of the LIST response";
            (None, PimError::new(PimErrorCode::MailboxUnreadable, text))
        };
        let mut errors = Vec::from_iter(listing.skipped.iter().map(undecoded));
        let mut mailboxes = Vec::new();

        for (mailbox, _, attrs) in listing.data {
            if attrs.contains(&FlagNameAttribute::Noselect) {
                continue;
            }

            let (id, role) = match &mailbox {
                ImapMailbox::Inbox => (String::from("Inbox"), Some(PimMailboxRole::Inbox)),
                ImapMailbox::Other(other) => {
                    let id = String::from_utf8_lossy(other.inner().as_ref()).into();
                    let role = attrs.iter().find_map(|attr| {
                        match PimMailboxRole::known(&attr.to_string())? {
                            PimMailboxRole::Subscribed => None,
                            role => Some(role),
                        }
                    });
                    (id, role)
                }
            };

            let (mut total, mut unread) = (None, None);

            if counts {
                let names = vec![StatusDataItemName::Messages, StatusDataItemName::Unseen];
                let status = imap_mailbox_status(io, session.handle, mailbox, names);
                match session.run(status).await {
                    Err(err) => {
                        if err.status().is_none() {
                            return Err(backend(err.to_string()));
                        }
                        let code = match refusal_code(&err, PimErrorCode::MailboxUnreadable) {
                            PimErrorCode::MailboxNotFound => PimErrorCode::MailboxNotFound,
                            _ => PimErrorCode::MailboxUnreadable,
                        };
                        let text = String::from("Cannot count the messages");
                        let sources = vec![err.to_string()];
                        errors.push((
                            Some(id.clone()),
                            PimError {
                                code,
                                text,
                                sources,
                            },
                        ));
                    }
                    Ok(status) if status.data.is_empty() && !status.skipped.is_empty() => {
                        let text = "Cannot decode the STATUS response";
                        let err = PimError::new(PimErrorCode::MailboxUnreadable, text);
                        errors.push((Some(id.clone()), err));
                    }
                    Ok(status) => {
                        for item in status.data {
                            match item {
                                StatusDataItem::Messages(n) => total = Some(n.into()),
                                StatusDataItem::Unseen(n) => unread = Some(n.into()),
                                _ => {}
                            }
                        }
                    }
                }
            }

            let name = id.clone();
            mailboxes.push(PimMailbox {
                id,
                name,
                role,
                total,
                unread,
            });
        }

        Ok(PimMailboxes { mailboxes, errors })
    }
}

impl<V: ImapRunIo + Yields<ProcessExec>> PimEnvelopeList<V> for ImapBackend {
    /// `SELECT`s the mailbox, a role other than the inbox read off the
    /// listing, then `FETCH`es the page counted back from its `EXISTS`,
    /// the most recent first, `BODYSTRUCTURE` only with `attachment`. A
    /// `FETCH` line that does not decode, whole or in part, is an item
    /// error, in the order of the envelopes.
    async fn envelope_list(
        &mut self,
        io: Io<V>,
        mailbox: &str,
        page: u32,
        size: Option<u32>,
        attachment: bool,
    ) -> Result<PimEnvelopes> {
        let mailbox = self.resolve(io, mailbox).await?;
        let session = self.session(io).await?;
        let invalid = |_| backend(format!("Invalid IMAP mailbox `{mailbox}`"));
        let selected = ImapMailbox::try_from(mailbox.clone()).map_err(invalid)?;
        let select = imap_mailbox_select(io, session.handle, selected, Default::default());
        let exists = match session.run(select).await {
            Ok(selected) => selected.into_data("SELECT").exists,
            Err(err) => return Err(refused(io, session, &mailbox, err).await),
        };

        let total = exists.map(u64::from);
        let (envelopes, mut errors) = (Vec::new(), Vec::new());
        let Some(window) = imap_messages_window(exists.unwrap_or(0), Some(page), size) else {
            let more = false;
            return Ok(PimEnvelopes {
                envelopes,
                more,
                total,
                errors,
            });
        };

        let count = total.unwrap_or(0);
        let more = size.is_some_and(|size| u64::from(page) * u64::from(size) < count);
        let invalid = |_| backend(format!("Invalid IMAP sequence-set window `{window}`"));
        let set = SequenceSet::try_from(window.as_str()).map_err(invalid)?;
        let mut names = vec![
            MessageDataItemName::Uid,
            MessageDataItemName::Flags,
            MessageDataItemName::Envelope,
            MessageDataItemName::Rfc822Size,
        ];
        if attachment {
            names.push(MessageDataItemName::BodyStructure);
        }

        let names = MacroOrMessageDataItemNames::MessageDataItemNames(names);
        let fetch = imap_message_fetch(io, session.handle, set, names, Default::default());
        let output = session.run(fetch).await;
        let output = output
            .map_err(|err| PimError::caused(refusal_code(&err, PimErrorCode::Backend), &err))?;
        let (partial, skipped) = (output.partial.clone(), output.skipped.len());
        let mut data = output.into_data("FETCH");

        for line in partial {
            let uid = line.uid.or_else(|| {
                let items = data.get(&line.seq)?;
                items.as_ref().iter().find_map(|item| match item {
                    MessageDataItem::Uid(uid) => Some(*uid),
                    _ => None,
                })
            });
            if uid.is_none() {
                data.remove(&line.seq);
            }
            let names = Vec::from_iter(line.failed.iter().map(|item| item.name.as_str()));
            let text = format!("Cannot decode {} of the FETCH response", names.join(", "));
            let err = PimError::new(PimErrorCode::MessageUnreadable, text);
            errors.push((uid.map(|uid| uid.to_string()), err));
        }

        for _ in 0..skipped {
            let text = "Cannot decode a line of the FETCH response";
            errors.push((None, PimError::new(PimErrorCode::MessageUnreadable, text)));
        }

        let envelopes = data.into_iter().rev();
        let envelopes = envelopes.map(|(seq, items)| envelope(seq.get(), items.into_inner()));
        let envelopes = Vec::from_iter(envelopes);
        errors.sort_by_key(|(id, _)| {
            let id = id.as_deref();
            let place = envelopes
                .iter()
                .position(|envelope| Some(envelope.id.as_str()) == id);
            place.unwrap_or(usize::MAX)
        });

        Ok(PimEnvelopes {
            envelopes,
            more,
            total,
            errors,
        })
    }
}

impl<V: ImapRunIo + Yields<ProcessExec>> PimMessageAdd<V> for ImapBackend {
    /// `APPEND`s the message with `flags` to the mailbox, a role other
    /// than the inbox read off the listing; its id the UID `APPENDUID`
    /// names, else the one a search on its `Message-ID` finds. A refused
    /// `APPEND` reads as a refused `SELECT`.
    async fn message_add(
        &mut self,
        io: Io<V>,
        mailbox: &str,
        message: &[u8],
        flags: &[PimFlag],
    ) -> Result<Option<String>> {
        let mailbox = self.resolve(io, mailbox).await?;
        let session = self.session(io).await?;
        let invalid = |_| backend(format!("Invalid IMAP mailbox `{mailbox}`"));
        let target = ImapMailbox::try_from(mailbox.clone()).map_err(invalid)?;
        let ids = MimeCst::parse(message).root.header::<MESSAGE_ID>();
        let id = ids.and_then(|ids| ids.into_iter().find(|id| !id.is_empty()));
        let flags = flags.iter().map(|flag| match flag.iana {
            Some(PimFlagIana::Seen) => Flag::Seen,
            Some(PimFlagIana::Answered) => Flag::Answered,
            Some(PimFlagIana::Flagged) => Flag::Flagged,
            Some(PimFlagIana::Draft) => Flag::Draft,
            Some(PimFlagIana::Deleted) => Flag::Deleted,
            _ => imap_messages_keyword(&flag.raw),
        });
        let opts = ImapMessageAppendOptions {
            flags: flags.collect(),
            ..Default::default()
        };

        match imap_message_add(io, session, target, message, id.as_deref(), opts).await {
            Ok(uid) => Ok(uid.map(|uid| uid.to_string())),
            Err(err) => Err(refused(io, session, &mailbox, err).await),
        }
    }
}

impl ImapBackend {
    /// The mailbox a name stands for: a role other than the inbox read
    /// off the listing (the mailbox of that id, else the one carrying the
    /// role, else the name as is), any other name as is.
    async fn resolve<V: ImapRunIo + Yields<ProcessExec>>(
        &mut self,
        io: Io<V>,
        mailbox: &str,
    ) -> Result<String> {
        let role = match PimMailboxRole::known(mailbox) {
            Some(role) if role != PimMailboxRole::Inbox => role,
            _ => return Ok(mailbox.to_string()),
        };

        let listed = self.mailbox_list(io, false).await?.mailboxes;
        if listed.iter().any(|listed| listed.id == mailbox) {
            return Ok(mailbox.to_string());
        }

        let ids = listed
            .into_iter()
            .filter(|listed| listed.role == Some(role));
        match Vec::from_iter(ids.map(|listed| listed.id)).as_slice() {
            [] => Ok(mailbox.to_string()),
            [id] => Ok(id.clone()),
            ids => Err(backend(format!(
                "Several mailboxes carry the `{role}` role ({}): pass the mailbox id, or set \
                `mailbox.alias.{role}` in your configuration",
                ids.join(", "),
                role = role.name(),
            ))),
        }
    }
}

/// A refused `SELECT` or `APPEND`: `mailbox-not-found` on `NONEXISTENT` or
/// `TRYCREATE`, or on a plain `NO` for a mailbox the server does not
/// list, the refusal kept as the first cause.
async fn refused<V: ImapRunIo>(
    io: Io<V>,
    session: &mut ImapSession,
    mailbox: &str,
    err: ImapClientError,
) -> PimError {
    let missing = match err.status() {
        Some(status) if status.kind == StatusKind::No => match &status.code {
            Some(code) => imap_mailboxes_code_missing(code),
            None => imap_mailboxes_names(io, session).await.is_ok_and(|rows| {
                !rows
                    .iter()
                    .any(|(listed, _)| imap_mailboxes_same(listed, mailbox))
            }),
        },
        _ => false,
    };

    if !missing {
        return PimError::caused(refusal_code(&err, PimErrorCode::Backend), &err);
    }

    let mut err = PimError::caused(PimErrorCode::MailboxNotFound, &err);
    let text = mem::replace(&mut err.text, format!("IMAP mailbox `{mailbox}` not found"));
    err.sources.insert(0, text);
    err
}

/// The code of a command the server refused, by the response code it
/// gave, `otherwise` without one: `mailbox-not-found` on `TRYCREATE` or
/// `NONEXISTENT`, `permission-denied` on `NOPERM`, `quota-exceeded` on
/// `OVERQUOTA` (RFC 5530 section 3).
fn refusal_code(err: &ImapClientError, otherwise: PimErrorCode) -> PimErrorCode {
    match err.status().and_then(|status| status.code.as_ref()) {
        Some(code) if imap_mailboxes_code_missing(code) => PimErrorCode::MailboxNotFound,
        Some(Code::Other(code)) if code.inner().eq_ignore_ascii_case(b"NOPERM") => {
            PimErrorCode::PermissionDenied
        }
        Some(Code::OverQuota) => PimErrorCode::QuotaExceeded,
        _ => otherwise,
    }
}

/// The envelope of one `FETCH` row, its id the UID, else the sequence
/// number `seq`; its header strings decoded as a message's are.
fn envelope(seq: u32, items: Vec<MessageDataItem<'static>>) -> PimEnvelope {
    let mut envelope = PimEnvelope {
        id: seq.to_string(),
        ..Default::default()
    };

    for item in items {
        match item {
            MessageDataItem::Uid(uid) => envelope.id = uid.to_string(),
            MessageDataItem::Flags(flags) => {
                let flags = flags.into_iter().filter_map(|flag| match flag {
                    FlagFetch::Flag(flag) => Some(PimFlag::from_raw(flag.to_string())),
                    FlagFetch::Recent => None,
                });
                envelope.flags = pim_flags(flags);
            }
            MessageDataItem::Envelope(env) => {
                let subject = env.subject.into_option();
                envelope.subject = subject.map(|subject| pim_header_decode(subject.as_ref()));
                let date = env.date.into_option();
                envelope.date = date.and_then(|date| rfc2822(&latin(date.as_ref())));
                let id = env.message_id.into_option();
                envelope.message_id = id.and_then(|id| pim_message_id(&latin(id.as_ref())));
                let ids = env.in_reply_to.into_option();
                envelope.in_reply_to =
                    ids.map_or_else(Vec::new, |ids| message_ids(&latin(ids.as_ref())));
                envelope.from = addresses(&env.from);
                envelope.to = addresses(&env.to);
            }
            MessageDataItem::Rfc822Size(size) => envelope.size = Some(size.into()),
            MessageDataItem::BodyStructure(body) => {
                envelope.has_attachment = Some(has_attachment(&body, false));
            }
            _ => {}
        }
    }

    envelope
}

/// The addresses of an `ENVELOPE` list, the markers of a group (a `NIL`
/// host, RFC 3501 section 7.4.2) left out; a name decoded as a header is.
fn addresses(list: &[Address<'_>]) -> Vec<PimAddress> {
    let part = |part: &Option<IString>| {
        let part = part
            .as_ref()
            .map(|part| String::from_utf8_lossy(part.as_ref()));
        part.unwrap_or_default().into_owned()
    };
    let addresses = list.iter().filter(|address| address.host.0.is_some());
    let addresses = addresses.map(|address| {
        let name = address.name.0.as_ref();
        let name = name.map(|name| pim_header_decode(name.as_ref()));
        let (mailbox, host) = (part(&address.mailbox.0), part(&address.host.0));
        let email = match !mailbox.is_empty() && !host.is_empty() {
            true => format!("{mailbox}@{host}"),
            false => mailbox,
        };
        let name = name.filter(|name| !name.is_empty());
        PimAddress { name, email }
    });
    addresses.collect()
}

/// Whether a part of a body structure, or one under it, marks the message
/// as holding an attachment.
fn has_attachment(body: &BodyStructure<'_>, protocol: bool) -> bool {
    let (body, extension) = match body {
        BodyStructure::Single {
            body,
            extension_data,
        } => (body, extension_data),
        BodyStructure::Multi {
            bodies, subtype, ..
        } => {
            let mut parts = bodies.as_ref().iter().enumerate();
            return parts.any(|(index, body)| {
                let protocol = pim_part_is_protocol(subtype.as_ref(), index + 1);
                has_attachment(body, protocol)
            });
        }
    };

    let mime = match &body.specific {
        SpecificFields::Basic { r#type, subtype } => {
            pim_media_type(r#type.as_ref(), subtype.as_ref())
        }
        SpecificFields::Message { .. } => String::from("message/rfc822"),
        SpecificFields::Text { .. } => String::from("text/plain"),
    };
    let extension = extension.as_ref().and_then(|ext| ext.tail.as_ref());
    let disposition = extension.and_then(|tail| tail.disposition.as_ref());
    let disposition = disposition.map(|(kind, _)| kind.as_ref());
    let content_id = body.basic.id.0.is_some();
    pim_part_marks_attachment(&mime, disposition, content_id, protocol)
}

/// An RFC 2822 date, read again without its day of week when chrono
/// refuses it, as many senders get it wrong.
fn rfc2822(raw: &str) -> Option<DateTime<FixedOffset>> {
    let raw = raw.trim();
    let bare = match raw.split_once(", ") {
        Some((day, rest)) if day.len() == 3 && day.bytes().all(|b| b.is_ascii_alphabetic()) => rest,
        _ => raw,
    };
    let date = DateTime::parse_from_rfc2822(raw);
    date.or_else(|_| DateTime::parse_from_rfc2822(bare)).ok()
}

/// The bare ids of an `In-Reply-To:` value, read off the angle brackets,
/// else split on blanks.
fn message_ids(raw: &str) -> Vec<String> {
    match raw.contains('<') {
        true => {
            let ids = raw.split('<').filter_map(|rest| rest.split_once('>'));
            ids.filter_map(|(id, _)| pim_message_id(id)).collect()
        }
        false => raw.split_whitespace().filter_map(pim_message_id).collect(),
    }
}

/// Bytes as UTF-8, else as Latin-1.
fn latin(bytes: &[u8]) -> String {
    match str::from_utf8(bytes) {
        Ok(text) => String::from(text),
        Err(_) => bytes.iter().map(|byte| char::from(*byte)).collect(),
    }
}

/// A failure the server gave no reason for, under `backend`.
fn backend(text: String) -> PimError {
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
    use io_imap::{
        client::ImapSession,
        session::{ImapSessionOpenOptions, ImapSessionTransport},
    };
    use io_net::{NetAnswer, NetOutput, NetYield};
    use io_process::{ProcessExec, ProcessOutput};
    use io_random::RandomBytes;
    use secrecy::SecretString;

    use crate::{
        imap::{ImapBackend, ImapConfig},
        pim::{
            PimEnvelopeList, PimEnvelopes, PimFlag, PimFlagIana, PimMailboxList, PimMailboxes,
            PimMessageAdd, PimSasl, PimSaslUser, PimSecret, PimSecretMemo, Result,
        },
    };

    vocab! {
        Test, TestYield, TestOutput {
            Net(group io_net::net_group),
            Random(RandomBytes),
            Exec(ProcessExec),
        }
    }

    const IO: Io<Test> = Io::new();

    /// An inbox, a container and a sent mailbox, listed under tag `A1`.
    const LIST: &[u8] = b"* LIST () \"/\" INBOX\r\n\
        * LIST (\\Noselect) \"/\" Folders\r\n\
        * LIST (\\HasNoChildren \\Sent) \"/\" \"Sent Messages\"\r\n\
        A1 OK done\r\n";

    /// A greeting offering PLAIN with SASL-IR.
    const GREETING: &[u8] = b"* OK [CAPABILITY IMAP4rev1 AUTH=PLAIN SASL-IR] ready\r\n";

    /// The host, by hand: each read answered with the next of `reads`
    /// then with the end of the stream, each tag drawn `A1`, `A2` and so
    /// on from one call to the next, each secret command printing
    /// `s3cret`; it keeps what the client wrote and its other asks.
    #[derive(Default)]
    struct Hand<'a> {
        reads: VecDeque<&'a [u8]>,
        written: String,
        asked: Vec<String>,
        tags: u64,
    }

    impl<'a> Hand<'a> {
        fn new(reads: &[&'a [u8]]) -> Self {
            let reads = reads.iter().copied().collect();
            Self {
                reads,
                ..Default::default()
            }
        }

        fn pump<T>(&mut self, coroutine: impl Future<Output = T>) -> T {
            let coroutine = pin!(coroutine);
            let mut buffer = ReadBuffer::new(1024, 64 * 1024);
            let mut pump = Pump::<Test, _, _>::new(coroutine, &mut buffer);

            loop {
                let (request, mut answer) = match pump.resume() {
                    PumpState::Yielded { request, answer } => (request, answer),
                    PumpState::Complete(output) => return output,
                };

                match request {
                    TestYield::Random(_) => {
                        self.tags += 1;
                        let tag = Ok(self.tags.to_be_bytes().to_vec());
                        answer.reply(TestOutput::Random(tag));
                    }
                    TestYield::Exec(command) => {
                        self.asked.push(format!("exec {:?}", command.argv));
                        let stdout = b"s3cret\n".to_vec();
                        let status = Some(0);
                        let output = ProcessOutput {
                            status,
                            stdout,
                            stderr: Vec::new(),
                        };
                        answer.reply(TestOutput::Exec(output));
                    }
                    TestYield::Net(NetYield::Connect(to)) => {
                        self.asked.push(format!("connect {:?}", to.endpoint));
                        let output = NetOutput::Connect(Ok(Handle(0)));
                        answer.reply(TestOutput::Net(output));
                    }
                    TestYield::Net(NetYield::TlsUpgrade(params)) => {
                        let (host, alpn) = (params.host, params.alpn);
                        self.asked.push(format!("tls {host} {alpn:?}"));
                        let output = NetOutput::TlsUpgrade(Ok(()));
                        answer.reply(TestOutput::Net(output));
                    }
                    TestYield::Net(NetYield::Close(handle)) => {
                        self.asked.push(format!("close {handle:?}"));
                        answer.reply(TestOutput::Net(NetOutput::Close(Ok(()))));
                    }
                    TestYield::Net(NetYield::Write(params)) => {
                        self.written += &String::from_utf8(params.bytes).unwrap();
                        answer.reply(TestOutput::Net(NetOutput::Write(Ok(()))));
                    }
                    TestYield::Net(NetYield::Read(params)) => {
                        let chunk = self.reads.pop_front().unwrap_or_default();
                        let spare = answer.spare(params.handle).unwrap();
                        spare[..chunk.len()].copy_from_slice(chunk);
                        answer.filled(params.handle, chunk.len());
                    }
                    _ => panic!("unexpected request"),
                }
            }
        }
    }

    /// A backend on `transport`, signing in with `sasl`, no session open.
    fn backend(transport: ImapSessionTransport, sasl: Option<PimSasl>) -> ImapBackend {
        let session = ImapSessionOpenOptions::default();
        let config = ImapConfig {
            transport,
            session,
            sasl,
        };
        ImapBackend {
            config,
            session: None,
        }
    }

    /// Implicit TLS to `imap.example.org`.
    fn tls() -> ImapSessionTransport {
        let host = String::from("imap.example.org");
        ImapSessionTransport::Tls { host, port: 993 }
    }

    /// PLAIN as `alice`, the password printed by `pass show imap` and
    /// kept in `memo`.
    fn plain(memo: &Arc<PimSecretMemo>) -> Option<PimSasl> {
        let argv = vec![
            String::from("pass"),
            String::from("show"),
            String::from("imap"),
        ];
        let secret = PimSecret::Command {
            argv,
            memo: memo.clone(),
        };
        let username = String::from("alice");
        let user = PimSaslUser { username, secret };
        Some(PimSasl::Plain {
            authzid: None,
            user,
        })
    }

    /// Lists over an open session, each read answered with the next of
    /// `reads`; gives the listing and what the client wrote.
    fn list(counts: bool, reads: &[&[u8]]) -> (Result<PimMailboxes>, String) {
        let mut backend = backend(tls(), None);
        backend.session = Some(ImapSession::new(Handle(0)));
        let mut hand = Hand::new(reads);
        let listing = hand.pump(backend.mailbox_list(IO, counts));
        (listing, hand.written)
    }

    /// The first call opens the session (secret, connection, sign-in),
    /// the second runs on it.
    #[test]
    fn a_session_opens_once_and_is_kept() {
        let mut backend = backend(tls(), plain(&Arc::default()));
        let mut hand = Hand::new(&[
            GREETING,
            b"A1 OK [CAPABILITY IMAP4rev1] signed in\r\n",
            b"* LIST () \"/\" INBOX\r\nA2 OK done\r\n",
            b"* LIST () \"/\" INBOX\r\nA3 OK done\r\n",
        ]);

        hand.pump(backend.mailbox_list(IO, false)).unwrap();
        hand.pump(backend.mailbox_list(IO, false)).unwrap();

        let expected = [
            r#"exec ["pass", "show", "imap"]"#,
            r#"connect Tls { host: "imap.example.org", port: 993, alpn: [] }"#,
        ];
        assert_eq!(hand.asked, expected);
    }

    /// A command losing the session fails its call; the next call closes
    /// the lost stream and opens another session.
    #[test]
    fn a_lost_session_is_closed_and_opened_again() {
        let mut backend = backend(tls(), None);
        backend.session = Some(ImapSession::new(Handle(0)));
        let mut hand = Hand::new(&[
            b"",
            b"* PREAUTH [CAPABILITY IMAP4rev1] ready\r\n",
            b"* LIST () \"/\" INBOX\r\nA2 OK done\r\n",
        ]);

        assert!(hand.pump(backend.mailbox_list(IO, false)).is_err());
        let listing = hand.pump(backend.mailbox_list(IO, false)).unwrap();

        assert_eq!(listing.mailboxes.len(), 1);
        let expected = [
            "close Handle(0)",
            r#"connect Tls { host: "imap.example.org", port: 993, alpn: [] }"#,
        ];
        assert_eq!(hand.asked, expected);
    }

    /// Two backends sharing the memo of an account run its secret
    /// command once.
    #[test]
    fn backends_sharing_a_memo_run_the_secret_command_once() {
        let memo = Arc::default();
        let mut hand = Hand::new(&[
            GREETING,
            b"A1 OK [CAPABILITY IMAP4rev1] signed in\r\n",
            b"A2 OK done\r\n",
            GREETING,
            b"A3 OK [CAPABILITY IMAP4rev1] signed in\r\n",
            b"A4 OK done\r\n",
        ]);

        for _ in 0..2 {
            let mut backend = backend(tls(), plain(&memo));
            hand.pump(backend.mailbox_list(IO, false)).unwrap();
        }

        let execs = hand.asked.iter().filter(|ask| ask.starts_with("exec"));
        assert_eq!(execs.count(), 1);
    }

    /// A sign-in the server refuses closes its stream and forgets the
    /// secret: the next call runs the command again.
    #[test]
    fn a_refused_secret_is_forgotten() {
        let mut backend = backend(tls(), plain(&Arc::default()));
        let mut hand = Hand::new(&[
            GREETING,
            b"A1 NO [AUTHENTICATIONFAILED] invalid credentials\r\n",
            GREETING,
            b"A2 OK [CAPABILITY IMAP4rev1] signed in\r\n",
            b"A3 OK done\r\n",
        ]);

        let err = hand.pump(backend.mailbox_list(IO, false)).err().unwrap();
        assert_eq!(err.code.name(), "session");
        hand.pump(backend.mailbox_list(IO, false)).unwrap();

        let asked: Vec<_> = hand.asked.iter().map(|ask| &ask[..5]).collect();
        let expected = ["exec ", "conne", "close", "exec ", "conne"];
        assert_eq!(asked, expected);
    }

    /// STARTTLS upgrades a cleartext connection with the configured ALPN,
    /// and PLAIN goes inline when SASL-IR is forced, though the server
    /// does not advertise it.
    #[test]
    fn the_transport_and_session_options_reach_the_wire() {
        let host = String::from("imap.example.org");
        let transport = ImapSessionTransport::Tcp { host, port: 143 };
        let user = PimSaslUser {
            username: String::from("alice"),
            secret: PimSecret::Raw(SecretString::from("s3cret")),
        };
        let sasl = PimSasl::Plain {
            authzid: None,
            user,
        };
        let mut backend = backend(transport, Some(sasl));
        backend.config.session = ImapSessionOpenOptions {
            starttls: true,
            sasl_ir: Some(true),
            alpn: vec![String::from("imap")],
            ..Default::default()
        };
        let mut hand = Hand::new(&[
            b"* OK ready\r\n",
            b"A1 OK begin TLS\r\n",
            b"* CAPABILITY IMAP4rev1 AUTH=PLAIN\r\nA2 OK done\r\n",
            b"A3 OK [CAPABILITY IMAP4rev1] signed in\r\n",
            b"A4 OK done\r\n",
        ]);

        hand.pump(backend.mailbox_list(IO, false)).unwrap();

        let expected = [
            r#"connect Tcp { host: "imap.example.org", port: 143 }"#,
            r#"tls imap.example.org ["imap"]"#,
        ];
        assert_eq!(hand.asked, expected);
        assert!(hand.written.starts_with("A1 STARTTLS\r\nA2 CAPABILITY\r\n"));
        assert!(
            hand.written
                .contains("A3 AUTHENTICATE PLAIN AGFsaWNlAHMzY3JldA==\r\n")
        );
    }

    /// Over a local socket, the SASL mechanism is skipped: no secret, no
    /// `AUTHENTICATE`.
    #[test]
    fn a_unix_socket_skips_sasl() {
        let transport = ImapSessionTransport::Unix(String::from("/run/imap.sock"));
        let mut backend = backend(transport, plain(&Arc::default()));
        let mut hand = Hand::new(&[GREETING, b"A1 OK done\r\n"]);

        hand.pump(backend.mailbox_list(IO, false)).unwrap();

        assert_eq!(hand.asked, [r#"connect Unix("/run/imap.sock")"#]);
        assert!(hand.written.starts_with("A1 LIST"));
    }

    /// The id, name, role, unread and total count of each mailbox.
    fn rows(listing: &PimMailboxes) -> Vec<(&str, &str, String, Option<u64>, Option<u64>)> {
        let rows = listing.mailboxes.iter().map(|m| {
            let role = format!("{:?}", m.role);
            (m.id.as_str(), m.name.as_str(), role, m.unread, m.total)
        });
        rows.collect()
    }

    /// The id, code, text and source of each item error, one at most.
    fn errors(listing: &PimMailboxes) -> Vec<(Option<&str>, &str, &str, Option<&str>)> {
        let errors = listing.errors.iter().map(|(id, err)| {
            assert!(err.sources.len() < 2);
            let source = err.sources.first().map(String::as_str);
            (id.as_deref(), err.code.name(), err.text.as_str(), source)
        });
        errors.collect()
    }

    /// A `\Noselect` container cannot hold messages: it is left out.
    #[test]
    fn a_container_is_left_out() {
        let listing = list(false, &[LIST]).0.unwrap();
        let ids: Vec<_> = listing.mailboxes.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["Inbox", "Sent Messages"]);
    }

    /// `INBOX` lists with id and name `Inbox`, and the role `inbox`.
    #[test]
    fn the_inbox_lists_as_inbox() {
        let listing = list(false, &[LIST]).0.unwrap();
        let role = String::from("Some(Inbox)");
        assert_eq!(rows(&listing)[0], ("Inbox", "Inbox", role, None, None));
    }

    /// The role is the first known special-use attribute of the row,
    /// `\Subscribed` not being one.
    #[test]
    fn the_role_is_the_first_special_use_attribute() {
        let reads: [&[u8]; 1] = [
            b"* LIST (\\Subscribed \\HasNoChildren \\Junk) \"/\" Spam\r\n\
            * LIST (\\Sent \\Drafts) \"/\" Out\r\n\
            * LIST (\\Subscribed) \"/\" Lists\r\n\
            A1 OK done\r\n",
        ];
        let listing = list(false, &reads).0.unwrap();
        let roles: Vec<_> = rows(&listing).into_iter().map(|row| row.2).collect();
        assert_eq!(roles, ["Some(Junk)", "Some(Sent)", "None"]);
    }

    /// Counts are asked only with `counts`, with one `STATUS` per
    /// mailbox: `MESSAGES` the total, `UNSEEN` the unread.
    #[test]
    fn counts_are_asked_only_with_counts() {
        let (listing, written) = list(false, &[LIST]);
        assert!(!written.contains("STATUS"));
        let counts: Vec<_> = rows(&listing.unwrap())
            .into_iter()
            .map(|r| (r.3, r.4))
            .collect();
        assert_eq!(counts, [(None, None), (None, None)]);

        let reads: [&[u8]; 3] = [
            LIST,
            b"* STATUS INBOX (MESSAGES 3 UNSEEN 1)\r\nA2 OK done\r\n",
            b"* STATUS \"Sent Messages\" (MESSAGES 7 UNSEEN 0)\r\nA3 OK done\r\n",
        ];
        let (listing, written) = list(true, &reads);
        assert!(written.contains("A2 STATUS INBOX (MESSAGES UNSEEN)\r\n"));
        assert!(written.contains("A3 STATUS \"Sent Messages\" (MESSAGES UNSEEN)\r\n"));
        let counts: Vec<_> = rows(&listing.unwrap())
            .into_iter()
            .map(|r| (r.3, r.4))
            .collect();
        assert_eq!(counts, [(Some(1), Some(3)), (Some(0), Some(7))]);
    }

    /// A refused `STATUS` is an item error beside the mailbox listed
    /// without counts: `mailbox-not-found` on `TRYCREATE` or
    /// `NONEXISTENT`, `mailbox-unreadable` otherwise.
    #[test]
    fn a_refused_status_is_an_item_error() {
        let reads: [&[u8]; 4] = [
            b"* LIST () \"/\" INBOX\r\n* LIST () \"/\" Gone\r\n\
                * LIST () \"/\" Locked\r\nA1 OK done\r\n",
            b"A2 NO [TRYCREATE] moved\r\n",
            b"A3 NO [NONEXISTENT] gone\r\n",
            b"A4 NO denied\r\n",
        ];
        let listing = list(true, &reads).0.unwrap();
        assert_eq!(listing.mailboxes.len(), 3);
        assert!(listing.mailboxes.iter().all(|m| m.total.is_none()));

        let errors = errors(&listing)
            .into_iter()
            .map(|(id, code, text, source)| {
                assert_eq!(text, "Cannot count the messages");
                (id.unwrap(), code, source.unwrap())
            });
        let expected = [
            ("Inbox", "mailbox-not-found", "IMAP STATUS failed: NO moved"),
            ("Gone", "mailbox-not-found", "IMAP STATUS failed: NO gone"),
            (
                "Locked",
                "mailbox-unreadable",
                "IMAP STATUS failed: NO denied",
            ),
        ];
        assert_eq!(Vec::from_iter(errors), expected);
    }

    /// A `STATUS` that never completes fails the whole listing.
    #[test]
    fn a_status_without_completion_fails_the_listing() {
        let err = list(true, &[LIST]).0.err().unwrap();
        assert_eq!(
            (err.code.name(), err.text.as_str()),
            ("backend", "IMAP STATUS failed")
        );
    }

    /// A `STATUS` response that does not decode is an item error, the
    /// mailbox listed without counts.
    #[test]
    fn an_undecodable_status_is_an_item_error() {
        let reads: [&[u8]; 2] = [
            b"* LIST () \"/\" INBOX\r\nA1 OK done\r\n",
            b"* STATUS INBOX (MESSAGES x)\r\nA2 OK done\r\n",
        ];
        let listing = list(true, &reads).0.unwrap();
        assert_eq!(rows(&listing)[0].3, None);
        let text = "Cannot decode the STATUS response";
        let expected = [(Some("Inbox"), "mailbox-unreadable", text, None)];
        assert_eq!(errors(&listing), expected);
    }

    /// A `LIST` line that does not decode is an item error naming no
    /// mailbox, the others listed.
    #[test]
    fn an_undecodable_list_line_is_an_error_without_id() {
        let reads: [&[u8]; 1] = [b"* LIST (\\HasNoChildren \"/\" Broken\r\n\
            * LIST () \"/\" INBOX\r\nA1 OK done\r\n"];
        let listing = list(false, &reads).0.unwrap();
        assert_eq!(listing.mailboxes.len(), 1);
        let text = "Cannot decode a line of the LIST response";
        let expected = [(None, "mailbox-unreadable", text, None)];
        assert_eq!(errors(&listing), expected);
    }

    /// A `SELECT` of `INBOX` answering three messages.
    const SELECTED: &[u8] = b"* 3 EXISTS\r\nA1 OK [READ-WRITE] done\r\n";

    /// Lists the envelopes of `mailbox` over an open session, page `page`
    /// of `size`, each read answered with the next of `reads`; gives the
    /// listing and what the client wrote.
    fn envelopes(
        mailbox: &str,
        (page, size): (u32, Option<u32>),
        attachment: bool,
        reads: &[&[u8]],
    ) -> (Result<PimEnvelopes>, String) {
        let mut backend = backend(tls(), None);
        backend.session = Some(ImapSession::new(Handle(0)));
        let mut hand = Hand::new(reads);
        let list = backend.envelope_list(IO, mailbox, page, size, attachment);
        (hand.pump(list), hand.written)
    }

    /// The ids of the envelopes listed.
    fn ids(listing: &PimEnvelopes) -> Vec<&str> {
        Vec::from_iter(listing.envelopes.iter().map(|e| e.id.as_str()))
    }

    /// A listing selects the mailbox then fetches the page counted back
    /// from its `EXISTS`, the most recent first, beside its total; a page
    /// past the end fetches nothing, no page size fetches every message.
    #[test]
    fn a_listing_fetches_the_page_back_from_exists() {
        let fetched = b"* 2 FETCH (UID 20 FLAGS () RFC822.SIZE 4)\r\n\
            * 3 FETCH (UID 30 FLAGS (\\Seen) RFC822.SIZE 5)\r\nA2 OK done\r\n";
        let (listing, written) = envelopes("INBOX", (1, Some(2)), false, &[SELECTED, fetched]);
        let listing = listing.unwrap();
        assert_eq!(ids(&listing), ["30", "20"]);
        assert_eq!((listing.more, listing.total), (true, Some(3)));
        let expected = "A1 SELECT INBOX\r\nA2 FETCH 2:3 (UID FLAGS ENVELOPE RFC822.SIZE)\r\n";
        assert_eq!(written, expected);

        let (listing, written) = envelopes("INBOX", (3, Some(2)), false, &[SELECTED]);
        let listing = listing.unwrap();
        assert_eq!(
            (ids(&listing), listing.more, listing.total),
            (vec![], false, Some(3))
        );
        assert!(!written.contains("FETCH"));

        let fetched: &[u8] = b"* 1 FETCH (UID 10)\r\nA2 OK done\r\n";
        let (listing, written) = envelopes("INBOX", (3, Some(1)), false, &[SELECTED, fetched]);
        let listing = listing.unwrap();
        assert_eq!((ids(&listing), listing.more), (vec!["10"], false));
        assert!(written.contains("A2 FETCH 1 "), "{written}");

        let fetched: &[u8] = b"A2 OK done\r\n";
        let (_, written) = envelopes("INBOX", (2, None), false, &[SELECTED, fetched]);
        assert!(written.contains("A2 FETCH 1:* "));
    }

    /// An envelope reads its `FETCH` items: the header strings decoded
    /// as a message's, a date with a wrong day of week, the groups of a
    /// list left out, the flags each once in keyword order, `\Recent`
    /// dropped.
    #[test]
    fn an_envelope_reads_its_fetch_items() {
        let fetched = b"* 3 FETCH (UID 7 FLAGS (\\Recent $Junk \\Seen work \\seen) \
            RFC822.SIZE 42 ENVELOPE (\"Mon, 14 Nov 2026 12:00:00 +0000\" \
            \"=?UTF-8?Q?caf=C3?= =?UTF-8?Q?=A9?=\" \
            ((\"=?UTF-8?Q?Ren=C3=A9?=\" NIL \"rene\" \"x.org\")) NIL NIL \
            ((NIL NIL \"Team\" NIL)(NIL NIL \"b\" \"x.org\")(NIL NIL NIL NIL)) \
            NIL NIL \"<p1@x.org> <p2@x.org>\" \"<m1@x.org>\"))\r\nA2 OK done\r\n";
        let (listing, _) = envelopes("INBOX", (1, Some(1)), false, &[SELECTED, fetched]);
        let listing = listing.unwrap();
        let envelope = &listing.envelopes[0];

        assert_eq!(envelope.id, "7");
        assert_eq!(envelope.subject.as_deref(), Some("caf\u{e9}"));
        let date = envelope.date.map(|date| date.to_rfc3339());
        assert_eq!(date.as_deref(), Some("2026-11-14T12:00:00+00:00"));
        assert_eq!(envelope.from[0].name.as_deref(), Some("Ren\u{e9}"));
        assert_eq!(envelope.from[0].email, "rene@x.org");
        let to = Vec::from_iter(
            envelope
                .to
                .iter()
                .map(|a| (a.name.clone(), a.email.as_str())),
        );
        assert_eq!(to, [(None, "b@x.org")]);
        assert_eq!(envelope.in_reply_to, ["p1@x.org", "p2@x.org"]);
        assert_eq!(envelope.message_id.as_deref(), Some("m1@x.org"));
        assert_eq!((envelope.size, envelope.has_attachment), (Some(42), None));
        let flags = envelope.flags.iter();
        let flags = Vec::from_iter(flags.map(|flag| (flag.raw.as_str(), flag.iana)));
        let seen = ("\\Seen", Some(PimFlagIana::Seen));
        assert_eq!(
            flags,
            [seen, ("$Junk", Some(PimFlagIana::Junk)), ("work", None)]
        );
    }

    /// `BODYSTRUCTURE` is asked only with `attachment`, an attached file
    /// marking the message, a signature or an inline image named by a
    /// `Content-ID` not.
    #[test]
    fn the_body_structure_tells_attachments_only_when_asked() {
        const TEXT: &str = r#"("text" "plain" NIL NIL NIL "7bit" 2 1 NIL NIL NIL NIL)"#;
        let pdf = r#"("application" "pdf" NIL NIL NIL "base64" 4 NIL ("attachment" NIL) NIL NIL)"#;
        let sig = r#"("application" "pgp-signature" NIL NIL NIL "7bit" 4 NIL ("attachment" NIL) NIL NIL)"#;
        let png = r#"("image" "png" NIL "<i>" NIL "base64" 4 NIL NIL NIL NIL)"#;
        let fetched = format!(
            "* 1 FETCH (UID 1 BODYSTRUCTURE ({TEXT}{pdf} \"mixed\"))\r\n\
            * 2 FETCH (UID 2 BODYSTRUCTURE ({TEXT}{sig} \"signed\"))\r\n\
            * 3 FETCH (UID 3 BODYSTRUCTURE ({TEXT}{png} \"related\"))\r\nA2 OK done\r\n"
        );
        let reads = [SELECTED, fetched.as_bytes()];

        let (listing, written) = envelopes("INBOX", (1, None), true, &reads);
        assert!(written.contains("(UID FLAGS ENVELOPE RFC822.SIZE BODYSTRUCTURE)"));
        let marks = listing
            .unwrap()
            .envelopes
            .into_iter()
            .map(|e| e.has_attachment);
        assert_eq!(
            Vec::from_iter(marks),
            [Some(false), Some(false), Some(true)]
        );

        let (_, written) = envelopes("INBOX", (1, None), false, &reads);
        assert!(!written.contains("BODYSTRUCTURE"));
    }

    /// A `FETCH` line decoded in part keeps its message beside an item
    /// error, unless its UID failed; a line that does not scan names no
    /// message; the errors follow the order of the envelopes.
    #[test]
    fn an_undecodable_fetch_line_is_an_item_error() {
        let fetched = b"* 1 FETCH (UID 10 FLAGS ())\r\n\
            * 2 FETCH (UID 20 BODYSTRUCTURE (\"x\"))\r\n\
            * 3 FETCH (UID 0 FLAGS ())\r\n\
            * 4 FETCH oops\r\n\
            * 5 FETCH (UID 50 RFC822.SIZE 99999999999)\r\nA2 OK done\r\n";
        let selected = b"* 5 EXISTS\r\nA1 OK done\r\n";
        let (listing, _) = envelopes("INBOX", (1, None), true, &[selected, fetched]);
        let listing = listing.unwrap();

        assert_eq!(ids(&listing), ["50", "20", "10"]);
        let errors = listing.errors.iter().map(|(id, err)| {
            assert_eq!(err.code.name(), "message-unreadable");
            (id.as_deref(), err.text.as_str())
        });
        let expected = [
            (
                Some("50"),
                "Cannot decode RFC822.SIZE of the FETCH response",
            ),
            (
                Some("20"),
                "Cannot decode BODYSTRUCTURE of the FETCH response",
            ),
            (None, "Cannot decode UID of the FETCH response"),
            (None, "Cannot decode a line of the FETCH response"),
        ];
        assert_eq!(Vec::from_iter(errors), expected);
    }

    /// A refused `SELECT` is `mailbox-not-found` on `TRYCREATE`, or on a
    /// plain `NO` for a mailbox the server does not list, the refusal
    /// kept as its cause; a plain `NO` for a listed mailbox stays as is.
    #[test]
    fn a_refused_select_of_an_unlisted_mailbox_is_not_found() {
        let error = |reads: &[&[u8]]| {
            let err = envelopes("Gone", (1, None), false, reads).0.err().unwrap();
            (err.code.name(), err.text, err.sources)
        };
        let source = |text: &str| vec![String::from(text)];
        let not_found = String::from("IMAP mailbox `Gone` not found");

        let trycreate = error(&[b"A1 NO [TRYCREATE] no such mailbox\r\n"]);
        let sources = source("IMAP SELECT failed: NO no such mailbox");
        assert_eq!(trycreate, ("mailbox-not-found", not_found.clone(), sources));

        let unlisted = error(&[
            b"A1 NO denied\r\n",
            b"* LIST () \"/\" INBOX\r\nA2 OK done\r\n",
        ]);
        let sources = source("IMAP SELECT failed: NO denied");
        assert_eq!(unlisted, ("mailbox-not-found", not_found, sources));

        let listed = error(&[
            b"A1 NO denied\r\n",
            b"* LIST () \"/\" Gone\r\nA2 OK done\r\n",
        ]);
        let text = String::from("IMAP SELECT failed: NO denied");
        assert_eq!(listed, ("backend", text, vec![]));
    }

    /// A role other than the inbox selects the mailbox carrying it, read
    /// off the listing; the inbox and a plain name select as given; a
    /// role two mailboxes carry is refused.
    #[test]
    fn a_role_selects_the_mailbox_carrying_it() {
        let listed: &[u8] = b"* LIST (\\Sent) \"/\" \"Sent Messages\"\r\nA1 OK done\r\n";
        let selected: &[u8] = b"* 0 EXISTS\r\nA2 OK done\r\n";
        let (listing, written) = envelopes("sent", (1, None), false, &[listed, selected]);
        assert!(listing.is_ok());
        assert!(
            written.ends_with("A2 SELECT \"Sent Messages\"\r\n"),
            "{written}"
        );

        let (_, written) = envelopes("inbox", (1, None), false, &[SELECTED]);
        assert!(written.starts_with("A1 SELECT INBOX\r\n"), "{written}");

        let twice: &[u8] =
            b"* LIST (\\Sent) \"/\" Sent\r\n* LIST (\\Sent) \"/\" Out\r\nA1 OK done\r\n";
        let err = envelopes("sent", (1, None), false, &[twice])
            .0
            .err()
            .unwrap();
        let text = "Several mailboxes carry the `sent` role (Sent, Out): pass the mailbox id, \
            or set `mailbox.alias.sent` in your configuration";
        assert_eq!(err.text, text);
    }

    /// A refusal naming `NOPERM` is `permission-denied` on `LIST`,
    /// `SELECT` and `FETCH`; a refused `STATUS` stays `mailbox-unreadable`,
    /// as Himalaya prints it.
    #[test]
    fn a_refusal_naming_noperm_is_permission_denied() {
        let noperm: &[u8] = b"A1 NO [NOPERM] denied\r\n";
        let listed = list(false, &[noperm]).0.err().unwrap();
        let selected = envelopes("INBOX", (1, None), false, &[noperm]);
        let fetched = b"A2 NO [NOPERM] denied\r\n";
        let fetched = envelopes("INBOX", (1, None), false, &[SELECTED, fetched]);
        let codes = [listed, selected.0.err().unwrap(), fetched.0.err().unwrap()];
        assert_eq!(codes.map(|err| err.code.name()), ["permission-denied"; 3]);

        let reads: [&[u8]; 2] = [
            b"* LIST () \"/\" INBOX\r\nA1 OK done\r\n",
            b"A2 NO [NOPERM] denied\r\n",
        ];
        let listing = list(true, &reads).0.unwrap();
        assert_eq!(errors(&listing)[0].1, "mailbox-unreadable");
    }

    /// A refusal naming `OVERQUOTA` is `quota-exceeded`: an `APPEND`
    /// over the quota.
    #[test]
    fn a_refusal_naming_overquota_is_quota_exceeded() {
        let (added, _) = add("Work", &[b"A1 NO [OVERQUOTA] full\r\n"]);
        assert_eq!(added.unwrap_err().code.name(), "quota-exceeded");
    }

    /// A message holding a `Message-ID`.
    const RAW: &[u8] = b"Message-ID: <m1@x.org>\r\nFrom: a@x.org\r\n\r\nhi\r\n";

    /// Adds `RAW` with `\Seen` to `mailbox` over an open session, each
    /// read answered with the next of `reads`; gives the id and what the
    /// client wrote.
    fn add(mailbox: &str, reads: &[&[u8]]) -> (Result<Option<String>>, String) {
        let mut backend = backend(tls(), None);
        backend.session = Some(ImapSession::new(Handle(0)));
        let mut hand = Hand::new(reads);
        let seen = [PimFlag::from_iana(PimFlagIana::Seen)];
        let added = hand.pump(backend.message_add(IO, mailbox, RAW, &seen));
        (added, hand.written)
    }

    /// A message is appended with its flags, its id the UID `APPENDUID`
    /// names, else the one a `UID SEARCH` on its `Message-ID` finds.
    #[test]
    fn a_message_is_appended_with_its_flags_and_its_uid() {
        let (id, written) = add("Work", &[b"+ go\r\n", b"A1 OK [APPENDUID 7 42] done\r\n"]);
        assert_eq!(id.unwrap().as_deref(), Some("42"));
        let append = format!("A1 APPEND Work (\\Seen) {{{}}}\r\n", RAW.len());
        assert!(written.starts_with(&append), "{written}");

        let reads: [&[u8]; 4] = [
            b"+ go\r\n",
            b"A1 OK done\r\n",
            b"* 1 EXISTS\r\nA2 OK done\r\n",
            b"* SEARCH 9\r\nA3 OK done\r\n",
        ];
        let (id, written) = add("Work", &reads);
        assert_eq!(id.unwrap().as_deref(), Some("9"));
        assert!(written.ends_with("A3 UID SEARCH HEADER Message-ID <m1@x.org>\r\n"));
    }

    /// A role other than the inbox appends to the mailbox carrying it; a
    /// refused `APPEND` with `TRYCREATE` is `mailbox-not-found`.
    #[test]
    fn an_append_goes_to_the_role_and_a_missing_mailbox_is_not_found() {
        let listed: &[u8] = b"* LIST (\\Sent) \"/\" \"Sent Messages\"\r\nA1 OK done\r\n";
        let reads = [listed, b"+ go\r\n", b"A2 OK [APPENDUID 1 3] done\r\n"];
        let (_, written) = add("sent", &reads);
        assert!(written.contains("A2 APPEND \"Sent Messages\" (\\Seen) {"));

        let (added, _) = add("Gone", &[b"A1 NO [TRYCREATE] no such mailbox\r\n"]);
        let err = added.unwrap_err();
        let text = String::from("IMAP mailbox `Gone` not found");
        assert_eq!((err.code.name(), err.text), ("mailbox-not-found", text));
    }
}
