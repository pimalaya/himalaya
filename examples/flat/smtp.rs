//! The SMTP binding, as io-smtp would hold it: it depends on the contract
//! and on the io-* crates only.

use io_free::{buffer::Handle, io::Io, vocab::Yields};
use io_net::NetAsk;
use io_process::ProcessExec;
use io_smtp::{
    client::SmtpRunIo,
    message::{SmtpMessageSendError, smtp_message_send},
    rfc5321::{
        ehlo_domain::SmtpEhloDomain,
        mailbox::SmtpMailbox,
        path::{SmtpForwardPath, SmtpReversePath},
        quit::smtp_quit,
    },
    rfc7628::auth_oauthbearer::SmtpAuthOauthbearerError,
    rfc7677::auth_scram_sha_256::SmtpAuthScramSha256Error,
    sasl::{
        auth_login::SmtpAuthLoginError, auth_plain::SmtpAuthPlainError,
        auth_xoauth2::SmtpAuthXoauth2Error,
    },
    send::{SmtpCommandError, SmtpCommandFailure},
    session::{
        SmtpSessionOpenOptions, error::SmtpSessionOpenError, smtp_session_connect,
        smtp_session_start, transport::SmtpSessionTransport,
    },
};
use mime::{
    header::marker::{BCC, CC, FROM, TO},
    tree::cst::MimeCst,
    value::address::MimeAddressList,
};

use crate::pim::{PimError, PimErrorCode, PimSasl, PimSubmit, Result};

/// The SMTP account, a plain library structure: where to connect, the
/// domain the client greets with, the session options (STARTTLS, ALPN,
/// the network profile) and the SASL mechanism, skipped over a local
/// socket. It keeps no session: each submission opens its own.
pub struct SmtpBackend {
    pub transport: SmtpSessionTransport,
    pub domain: SmtpEhloDomain<'static>,
    pub session: SmtpSessionOpenOptions,
    pub sasl: Option<PimSasl>,
}

impl<V: SmtpRunIo + Yields<ProcessExec>> PimSubmit<V> for SmtpBackend {
    /// The envelope read off the header, refused before any I/O when SMTP
    /// cannot carry it; then a session opened, the message sent without
    /// its `Bcc:` field, `QUIT` and the stream closed. A failed send
    /// closes the stream at once; a refused recipient is coded.
    async fn submit(&mut self, io: Io<V>, message: &[u8]) -> Result<()> {
        let (from, rcpts) = envelope(message)?;
        let from = SmtpReversePath::SmtpMailbox(mailbox(&from)?);
        let mut to = Vec::with_capacity(rcpts.len());
        for rcpt in &rcpts {
            to.push(SmtpForwardPath::from(mailbox(rcpt)?));
        }

        let handle = self.open(io).await?;
        let opts = Default::default();

        if let Err(err) = smtp_message_send(io, handle, &from, &to, message, &opts).await {
            let _ = io.close(handle).await;
            return Err(sent(err));
        }

        let _ = smtp_quit(io, handle).await;
        let _ = io.close(handle).await;
        Ok(())
    }
}

impl SmtpBackend {
    /// A session opened and authenticated. A start failing closes its
    /// stream, and forgets the secret the server refused.
    async fn open<V: SmtpRunIo + Yields<ProcessExec>>(&self, io: Io<V>) -> Result<Handle> {
        let sasl = match (&self.transport, &self.sasl) {
            (SmtpSessionTransport::Unix(_), _) | (_, None) => None,
            (
                SmtpSessionTransport::Tcp { host, port } | SmtpSessionTransport::Tls { host, port },
                Some(sasl),
            ) => Some(sasl.creds(io, host, *port).await?),
        };

        let session = |err: SmtpSessionOpenError| PimError::caused(PimErrorCode::Session, &err);
        let handle = smtp_session_connect(io, &self.transport, &self.session)
            .await
            .map_err(session)?;
        let (transport, domain) = (&self.transport, &self.domain);
        let started = smtp_session_start(io, handle, transport, domain, sasl, &self.session).await;

        let Err(err) = started else {
            return Ok(handle);
        };

        let _ = io.close(handle).await;

        let refused = matches!(
            &err,
            SmtpSessionOpenError::AuthLogin(SmtpAuthLoginError::Rejected { .. })
                | SmtpSessionOpenError::AuthPlain(SmtpAuthPlainError::Rejected { .. })
                | SmtpSessionOpenError::AuthOauthbearer(
                    SmtpAuthOauthbearerError::Rejected { .. }
                        | SmtpAuthOauthbearerError::RejectedWithError { .. }
                )
                | SmtpSessionOpenError::AuthXoauth2(
                    SmtpAuthXoauth2Error::Rejected { .. }
                        | SmtpAuthXoauth2Error::RejectedWithError { .. }
                )
                | SmtpSessionOpenError::AuthScramSha256(SmtpAuthScramSha256Error::Rejected { .. })
        );

        if refused && let Some(user) = self.sasl.as_ref().and_then(PimSasl::user) {
            user.secret.forget();
        }

        Err(session(err))
    }
}

/// The envelope of a message: its first `From:` address, and every `To:`,
/// `Cc:` and `Bcc:` one in header order, bare; a message lacking either
/// is refused.
fn envelope(message: &[u8]) -> Result<(String, Vec<String>)> {
    let message = MimeCst::parse(message);
    let root = &message.root;
    let invalid = |text| PimError::new(PimErrorCode::MessageInvalid, text);
    let addresses = |list: MimeAddressList| {
        let addresses = list
            .mailboxes()
            .filter_map(|mailbox| mailbox.address.clone());
        Vec::from_iter(addresses.filter(|address| !address.is_empty()))
    };

    let from = root.header::<FROM>().map(addresses).unwrap_or_default();
    let from = from.into_iter().next();
    let from = from.ok_or_else(|| invalid("No `From:` header found in raw message"))?;

    let lists = [
        root.header::<TO>(),
        root.header::<CC>(),
        root.header::<BCC>(),
    ];
    let rcpts = Vec::from_iter(lists.into_iter().flatten().flat_map(addresses));

    match rcpts.is_empty() {
        true => Err(invalid(
            "No `To:` / `Cc:` / `Bcc:` recipients found in raw message",
        )),
        false => Ok((from, rcpts)),
    }
}

/// An envelope address as an SMTP mailbox (RFC 5321 section 4.1.2),
/// refused when SMTP cannot carry it.
fn mailbox(address: &str) -> Result<SmtpMailbox<'_>> {
    SmtpMailbox::try_from(address).map_err(|err| {
        let address = address.escape_debug();
        let text = format!("Invalid email address `{address}` in envelope: {err}");
        PimError::new(PimErrorCode::MessageInvalid, text)
    })
}

/// The failure of a send: a recipient the server refused under
/// `recipient-refused`, its reply text made safe to print (each control
/// or bidi character replaced); any other under `backend`.
fn sent(err: SmtpMessageSendError) -> PimError {
    let SmtpMessageSendError::RcptTo {
        forward_path,
        error:
            SmtpCommandError {
                failure: SmtpCommandFailure::Rejected { code, message },
                ..
            },
    } = &err
    else {
        return PimError::caused(PimErrorCode::Backend, &err);
    };

    let unsafe_char =
        |c: char| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let message = message.trim_end().replace(unsafe_char, "\u{fffd}");
    let text = format!("SMTP server refused recipient {forward_path}: {code} {message}");
    PimError::new(PimErrorCode::RecipientRefused, text)
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, net::Ipv4Addr, pin::pin, sync::Arc};

    use io_free::{
        buffer::{Handle, ReadBuffer},
        io::Io,
        pump::{Pump, PumpState},
        vocab,
    };
    use io_net::{NetAnswer, NetOutput, NetYield};
    use io_process::{ProcessExec, ProcessOutput};
    use io_random::RandomBytes;
    use io_smtp::session::transport::SmtpSessionTransport;

    use crate::{
        pim::{PimSasl, PimSaslUser, PimSecret, PimSecretMemo, PimSubmit, Result},
        smtp::SmtpBackend,
    };

    vocab! {
        Test, TestYield, TestOutput {
            Net(group io_net::net_group),
            Random(RandomBytes),
            Exec(ProcessExec),
        }
    }

    const IO: Io<Test> = Io::new();

    /// A message from Alice to Bob and Carol, its blind copy to Dave.
    const MESSAGE: &[u8] = b"From: Alice <alice@x.org>\r\nTo: bob@x.org\r\n\
        Cc: Carol <carol@x.org>\r\nBcc: dave@x.org\r\nSubject: hi\r\n\r\nHello\r\n";

    /// The replies of a session opening with PLAIN, then of a message to
    /// three recipients accepted, then of `QUIT`.
    const ACCEPTED: [&[u8]; 10] = [
        b"220 localhost ready\r\n",
        b"250-localhost\r\n250 AUTH PLAIN\r\n",
        b"235 2.7.0 accepted\r\n",
        b"250 ok\r\n",
        b"250 ok\r\n",
        b"250 ok\r\n",
        b"250 ok\r\n",
        b"354 go\r\n",
        b"250 queued\r\n",
        b"221 bye\r\n",
    ];

    /// The host, by hand: each read answered with the next of `reads`,
    /// each secret command printing `s3cret`; it keeps what the client
    /// wrote and its other asks.
    #[derive(Default)]
    struct Hand<'a> {
        reads: VecDeque<&'a [u8]>,
        written: String,
        asked: Vec<String>,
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
                        let output = NetOutput::Connect(Ok(Handle(0)));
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

        /// The command lines written, the message between `DATA` and its
        /// dot left out.
        fn commands(&self) -> Vec<&str> {
            let mut data = false;
            let lines = self.written.split("\r\n").filter(|line| {
                let command = !data && !line.is_empty();
                data = (data && *line != ".") || *line == "DATA";
                command
            });
            lines.collect()
        }
    }

    /// PLAIN as `alice`, the password printed by `pass show smtp` and kept
    /// in `memo`.
    fn plain(memo: &Arc<PimSecretMemo>) -> PimSasl {
        let argv = vec![
            String::from("pass"),
            String::from("show"),
            String::from("smtp"),
        ];
        let memo = memo.clone();
        let user = PimSaslUser {
            username: String::from("alice"),
            secret: PimSecret::Command { argv, memo },
        };
        PimSasl::Plain {
            authzid: None,
            user,
        }
    }

    /// A backend on `transport`, signing in with `sasl`, greeting as
    /// 127.0.0.1.
    fn backend(transport: SmtpSessionTransport, sasl: Option<PimSasl>) -> SmtpBackend {
        SmtpBackend {
            transport,
            domain: Ipv4Addr::new(127, 0, 0, 1).into(),
            session: Default::default(),
            sasl,
        }
    }

    /// Plain TCP to `smtp.example.org`.
    fn tcp() -> SmtpSessionTransport {
        let host = String::from("smtp.example.org");
        SmtpSessionTransport::Tcp { host, port: 25 }
    }

    /// Submits `message` on a new backend signing in with PLAIN, each read
    /// answered with the next of `reads`; gives the outcome and the hand.
    fn submit<'a>(message: &[u8], reads: &[&'a [u8]]) -> (Result<()>, Hand<'a>) {
        let mut backend = backend(tcp(), Some(plain(&Arc::default())));
        let mut hand = Hand::new(reads);
        (hand.pump(backend.submit(IO, message)), hand)
    }

    /// Each submission opens its own session, sends the envelope read off
    /// the header (`Bcc:` recipients included) and the message without
    /// its `Bcc:` field, then quits and closes it; the account's memo
    /// keeps the secret, its command run once.
    #[test]
    fn each_submission_opens_sends_and_quits_its_own_session() {
        let mut backend = backend(tcp(), Some(plain(&Arc::default())));
        let mut hand = Hand::new(&[&ACCEPTED[..], &ACCEPTED[..]].concat());

        hand.pump(backend.submit(IO, MESSAGE)).unwrap();
        hand.pump(backend.submit(IO, MESSAGE)).unwrap();

        let session = [
            "EHLO [127.0.0.1]",
            "AUTH PLAIN AGFsaWNlAHMzY3JldA==",
            "MAIL FROM:<alice@x.org>",
            "RCPT TO:<bob@x.org>",
            "RCPT TO:<carol@x.org>",
            "RCPT TO:<dave@x.org>",
            "DATA",
            "QUIT",
        ];
        assert_eq!(hand.commands(), [session, session].concat());
        assert!(!hand.written.contains("Bcc"), "{}", hand.written);
        let connect = r#"connect Tcp { host: "smtp.example.org", port: 25 }"#;
        let exec = r#"exec ["pass", "show", "smtp"]"#;
        let once = [exec, connect, "close Handle(0)"];
        let twice = [connect, "close Handle(0)"];
        assert_eq!(hand.asked, [&once[..], &twice[..]].concat());
    }

    /// A message without a `From:` address, without a recipient, or with
    /// an address SMTP cannot carry is refused before any I/O.
    #[test]
    fn an_envelope_smtp_cannot_carry_is_refused_before_any_io() {
        let cases: [(&[u8], &str); 3] = [
            (
                b"To: b@x.org\r\n\r\nhi\r\n",
                "No `From:` header found in raw message",
            ),
            (
                b"From: a@x.org\r\nSubject: x\r\n\r\nhi\r\n",
                "No `To:` / `Cc:` / `Bcc:` recipients found in raw message",
            ),
            (
                b"From: alice\r\nTo: b@x.org\r\n\r\nhi\r\n",
                "Invalid email address `alice` in envelope: Invalid SMTP mailbox: missing at sign",
            ),
        ];

        for (message, text) in cases {
            let (sent, hand) = submit(message, &[]);
            let err = sent.unwrap_err();
            assert_eq!(
                (err.code.name(), err.text.as_str()),
                ("message-invalid", text)
            );
            assert!(hand.asked.is_empty() && hand.written.is_empty());
        }
    }

    /// A refused recipient fails the send under `recipient-refused`, its
    /// reply text made safe to print (a bidi override replaced, the trailing
    /// blank trimmed); the session is reset and closed, not quit. A
    /// refused `DATA` fails it under `backend`.
    #[test]
    fn a_refused_send_closes_its_session_without_quit() {
        let mut reads = ACCEPTED[..4].to_vec();
        reads.extend([
            b"550 No such\xe2\x80\xaeuser \r\n".as_slice(),
            b"250 ok\r\n",
        ]);
        let (sent, hand) = submit(MESSAGE, &reads);

        let err = sent.unwrap_err();
        let text = "SMTP server refused recipient <bob@x.org>: 550 No such\u{fffd}user";
        assert_eq!(
            (err.code.name(), err.text.as_str()),
            ("recipient-refused", text)
        );
        assert_eq!(hand.commands().last(), Some(&"RSET"));
        assert_eq!(
            hand.asked.last().map(String::as_str),
            Some("close Handle(0)")
        );

        let mut reads = ACCEPTED[..8].to_vec();
        reads.extend([b"554 5.6.0 refused\r\n".as_slice(), b"250 ok\r\n"]);
        let (sent, hand) = submit(MESSAGE, &reads);

        let err = sent.unwrap_err();
        let text = "SMTP DATA body failed: rejected 554 5.6.0 refused";
        assert_eq!((err.code.name(), err.text.as_str()), ("backend", text));
        assert!(!hand.commands().contains(&"QUIT"));
        assert_eq!(
            hand.asked.last().map(String::as_str),
            Some("close Handle(0)")
        );
    }

    /// A sign-in the server refuses closes its stream and forgets the
    /// secret: the next submission runs the command again.
    #[test]
    fn a_refused_secret_is_forgotten() {
        let memo = Arc::default();
        let mut backend = backend(tcp(), Some(plain(&memo)));
        let mut reads = ACCEPTED[..2].to_vec();
        reads.push(b"535 5.7.8 credentials invalid\r\n");
        reads.extend(ACCEPTED);
        let mut hand = Hand::new(&reads);

        let err = hand.pump(backend.submit(IO, MESSAGE)).unwrap_err();
        assert_eq!(err.code.name(), "session");
        assert!(memo.lock().unwrap().is_empty());
        hand.pump(backend.submit(IO, MESSAGE)).unwrap();

        let asked = Vec::from_iter(hand.asked.iter().map(|ask| &ask[..5]));
        let expected = ["exec ", "conne", "close", "exec ", "conne", "close"];
        assert_eq!(asked, expected);
    }

    /// Over a local socket, the SASL mechanism is skipped: no secret, no
    /// `AUTH`.
    #[test]
    fn a_unix_socket_skips_sasl() {
        let transport = SmtpSessionTransport::Unix(String::from("/run/smtp.sock"));
        let mut backend = backend(transport, Some(plain(&Arc::default())));
        let mut reads = vec![ACCEPTED[0], b"250 localhost\r\n"];
        reads.extend(&ACCEPTED[3..]);
        let mut hand = Hand::new(&reads);

        hand.pump(backend.submit(IO, MESSAGE)).unwrap();

        assert_eq!(hand.asked[0], r#"connect Unix("/run/smtp.sock")"#);
        assert_eq!(
            hand.commands()[..2],
            ["EHLO [127.0.0.1]", "MAIL FROM:<alice@x.org>"]
        );
    }
}
