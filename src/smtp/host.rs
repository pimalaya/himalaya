//! # SMTP host
//!
//! The io-free host Himalaya runs io-smtp's coroutines on for the `smtp`
//! commands and `account check`: pimalaya-stream's [`NetHost`] for the
//! network, the handle of the session's stream and the buffer its replies
//! are read in.
//!
//! It implements io-smtp's [`SmtpClient`], so the commands call the
//! coroutines as methods. SMTP has no tags: once a command fails
//! mid-reply, a late reply would answer the next one, so the host refuses
//! every command after such a failure.

use std::{borrow::Cow, pin::pin, time::Duration};

use io_free::{
    buffer::ReadBuffer,
    io::Io,
    net::{Handle, NetConnect, NetConnectTo, NetRead, NetTlsUpgrade},
    pump::{Pump, PumpState},
};
use io_sasl::mechanism::Sasl;
use io_smtp::{
    client::{SmtpClient, SmtpClientError},
    coroutine::{Smtp, SmtpOutput, SmtpYield},
    rfc5321::SmtpEhloDomain,
    send::SMTP_MAX_REPLY_LEN,
    session::{SmtpSessionOpenOptions, SmtpSessionTransport, smtp_session_open},
};
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use url::Url;

use crate::net::NET_TIMEOUT;

/// The size the read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size the read buffer may grow to, in octets: a reply may reach
/// io-smtp's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * SMTP_MAX_REPLY_LEN;

/// One SMTP session over Himalaya's own host.
pub struct SmtpHost {
    net: NetHost,
    buffer: ReadBuffer,
    handle: Handle,
    lost: bool,
}

impl SmtpHost {
    /// Connects to `server`, greets it as `domain` and opens the session,
    /// returning the host beside the capability lines of the last EHLO.
    ///
    /// The session asks the ALPN protocols of `tls` when it names none of
    /// its own. A read asking no deadline, the connect, the TLS handshake
    /// and each write wait [`NET_TIMEOUT`] at most.
    pub fn connect(
        server: &Url,
        domain: SmtpEhloDomain<'_>,
        tls: Tls,
        proxy: Proxy,
        sasl: Option<Sasl>,
        session: SmtpSessionOpenOptions,
    ) -> Result<(Self, Vec<Cow<'static, str>>), SmtpClientError> {
        let timeout = Some(NET_TIMEOUT);
        Self::connect_with(server, domain, tls, proxy, sasl, session, timeout)
    }

    /// Connects as [`SmtpHost::connect`] does, every read, connect,
    /// handshake and write waiting `read_timeout` at most.
    fn connect_with(
        server: &Url,
        domain: SmtpEhloDomain<'_>,
        tls: Tls,
        proxy: Proxy,
        sasl: Option<Sasl>,
        mut session: SmtpSessionOpenOptions,
        read_timeout: Option<Duration>,
    ) -> Result<(Self, Vec<Cow<'static, str>>), SmtpClientError> {
        if session.alpn.is_empty() {
            session.alpn = tls.rustls.alpn.clone();
        }

        let transport = SmtpSessionTransport::from_url(server)?;
        let mut net = NetHost::new(tls, proxy);
        net.set_read_timeout(read_timeout);
        net.set_connect_timeout(read_timeout);
        net.set_write_timeout(read_timeout);

        let mut host = Self {
            net,
            buffer: ReadBuffer::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
            handle: Handle(0),
            lost: false,
        };

        let io = Io::<Smtp>::new();
        let open = smtp_session_open(io, &transport, &domain, sasl, &session);
        let (handle, data) = host.run(open)?;
        host.handle = handle;

        Ok((host, data.capabilities))
    }
}

impl SmtpClient for SmtpHost {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, SmtpClientError>
    where
        F: Future<Output = Result<T, E>>,
        SmtpClientError: From<E>,
    {
        if self.lost {
            return Err(SmtpClientError::ConnectionLost);
        }

        let coroutine = pin!(coroutine);
        let mut pump = Pump::<Smtp, _, _>::new(coroutine, &mut self.buffer);

        let output = loop {
            match pump.resume() {
                PumpState::Yielded {
                    request,
                    mut answer,
                } => match request {
                    SmtpYield::Connect(NetConnectTo { endpoint, profile }) => {
                        match self.net.connect(endpoint, profile) {
                            Ok(handle) => answer.reply(SmtpOutput::Connect(Ok(handle))),
                            Err(err) => answer.fail::<NetConnect>(err),
                        }
                    }
                    SmtpYield::TlsUpgrade((handle, name, alpn)) => {
                        match self.net.tls_upgrade(handle, &name, alpn) {
                            Ok(()) => answer.reply(SmtpOutput::TlsUpgrade(Ok(()))),
                            Err(err) => answer.fail::<NetTlsUpgrade>(err),
                        }
                    }
                    SmtpYield::Read((handle, timeout)) => {
                        let read = match answer.spare(handle) {
                            Ok(spare) => self.net.read(handle, spare, timeout),
                            Err(err) => Err(err.into()),
                        };

                        match read {
                            Ok(n) => answer.filled(handle, n),
                            Err(err) => answer.fail::<NetRead>(err),
                        }
                    }
                    SmtpYield::Write((handle, bytes)) => {
                        let written = self.net.write(handle, &bytes);
                        answer.reply(SmtpOutput::Write(written));
                    }
                },
                PumpState::Complete(output) => break output,
            }
        };

        let output = output.map_err(SmtpClientError::from);
        self.lost = output
            .as_ref()
            .is_err_and(SmtpClientError::is_connection_lost);
        output
    }

    fn handle(&self) -> Handle {
        self.handle
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use io_free::net::NetError;
    use io_smtp::{
        client::{SmtpClient, SmtpClientError},
        message::SmtpMessageSendOptions,
        rfc5321::{
            SmtpEhloDomain, SmtpForwardPath, SmtpMailbox, SmtpReversePath,
            greeting::SmtpGreetingGetError, noop::SmtpNoopError,
        },
        send::SmtpCommandSendError,
        session::{SmtpSessionOpenError, SmtpSessionOpenOptions},
    };
    use pimalaya_stream::{proxy::Proxy, tls::Tls};
    use url::Url;

    use crate::smtp::host::SmtpHost;

    /// The read timeout the deadline tests give the host.
    const DEADLINE: Duration = Duration::from_millis(200);

    /// Connects to `server` without authenticating, every read, connect,
    /// handshake and write waiting [`DEADLINE`] at most.
    fn connect(server: &str) -> Result<SmtpHost, SmtpClientError> {
        let server = Url::parse(server).unwrap();
        let domain = SmtpEhloDomain::try_from("localhost").unwrap();
        let session = SmtpSessionOpenOptions::default();
        let tls = Tls::default();
        let deadline = Some(DEADLINE);
        let opened =
            SmtpHost::connect_with(&server, domain, tls, Proxy::None, None, session, deadline);
        opened.map(|(host, _)| host)
    }

    /// Accepts one connection, greets it and answers its EHLO, then hands
    /// the stream to `then`.
    fn serve(then: impl FnOnce(std::net::TcpStream) + Send + 'static) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"220 localhost ESMTP\r\n").unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream).read_line(&mut line).unwrap();
            stream.write_all(b"250 localhost\r\n").unwrap();
            then(stream);
        });

        port
    }

    /// A server accepting the connection and never answering the
    /// ClientHello fails the connect once the read timeout passed.
    #[test]
    fn a_silent_tls_peer_fails_the_connect_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let server = format!("smtps://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("connect still blocked 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(
                err,
                SmtpClientError::SessionOpen(SmtpSessionOpenError::Net(NetError::TimedOut))
            ),
            "{err:?}"
        );
    }

    /// A server accepting the connection and never greeting fails the
    /// greeting's read once the read timeout passed.
    #[test]
    fn a_silent_peer_fails_the_read_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let server = format!("smtp://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("greeting still read 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(
                err,
                SmtpClientError::SessionOpen(SmtpSessionOpenError::Greeting(
                    SmtpGreetingGetError::Net(NetError::TimedOut)
                ))
            ),
            "{err:?}"
        );
    }

    /// A server that stops reading fails a large DATA once the read
    /// timeout passed, and loses the connection.
    #[test]
    fn a_peer_not_reading_fails_a_write_at_the_read_deadline() {
        let port = serve(|mut stream| {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();

            for reply in ["250 ok\r\n", "250 ok\r\n", "354 go\r\n"] {
                line.clear();
                reader.read_line(&mut line).unwrap();
                stream.write_all(reply.as_bytes()).unwrap();
            }

            thread::sleep(Duration::from_secs(30));
        });

        let mut host = connect(&format!("smtp://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let from = SmtpMailbox::try_from("alice@localhost").unwrap();
            let to = SmtpMailbox::try_from("bob@localhost").unwrap();
            let message = vec![b'x'; 64 << 20];
            let sent = host.send(
                SmtpReversePath::SmtpMailbox(from),
                vec![SmtpForwardPath::from(to)],
                &message,
                SmtpMessageSendOptions::default(),
            );
            let _ = tx.send((sent.map(|_| ()), host.noop().map(|_| ())));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (sent, next) = res.expect("DATA still writing 10 s after a 200 ms deadline");
        let err = sent.unwrap_err();

        assert!(err.is_connection_lost(), "{err:?}");
        assert!(
            matches!(next, Err(SmtpClientError::ConnectionLost)),
            "{next:?}"
        );
    }

    /// A command failing mid-reply loses the connection: the next one is
    /// refused unwritten, so the late reply cannot answer it.
    #[test]
    fn a_command_after_a_lost_connection_is_refused_unwritten() {
        let (late, send_late) = mpsc::channel::<()>();
        let (done, rest) = mpsc::channel();
        let port = serve(move |mut stream| {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "NOOP\r\n");

            let _ = send_late.recv();
            stream.write_all(b"250 late\r\n").unwrap();

            let mut bytes = Vec::new();
            let _ = reader.read_to_end(&mut bytes);
            let _ = done.send(bytes);
        });

        let mut host = connect(&format!("smtp://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let _ = tx.send((host.noop(), host));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (noop, mut host) = res.expect("NOOP still read 10 s after a 200 ms deadline");
        let err = noop.unwrap_err();
        assert!(
            matches!(
                err,
                SmtpClientError::Noop(SmtpNoopError::Send(SmtpCommandSendError::Net(
                    NetError::TimedOut
                )))
            ),
            "{err:?}"
        );

        late.send(()).unwrap();
        thread::sleep(Duration::from_millis(100));

        let again = host.noop();
        assert!(
            matches!(again, Err(SmtpClientError::ConnectionLost)),
            "{again:?}"
        );

        drop(host);
        let rest = rest.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(rest.is_empty(), "{}", String::from_utf8_lossy(&rest));
    }
}
