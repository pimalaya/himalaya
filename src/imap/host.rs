//! # IMAP host
//!
//! The io-free host Himalaya runs io-imap's coroutines on: pimalaya-stream's
//! [`NetHost`] for the network, the handle of the session's stream, the
//! buffer its responses are read in, and the generator of its command tags.
//!
//! It implements io-imap's [`ImapClient`], so the adapter calls the commands
//! as methods. The session connects with network profile 0, the `imap`
//! block's settings; a send runs on the same host (see [`crate::pim`]),
//! filing its copy on this session.
//!
//! Once a command fails mid-response, the late untagged data would land in
//! the next command's result, so the host refuses every command after such
//! a failure, a copy a send lost the connection filing included.

use std::{pin::pin, time::Duration};

use io_free::{
    buffer::ReadBuffers,
    io::Io,
    net::Handle,
    pump::{Pump, PumpState},
};
use io_imap::{
    client::{ImapClient, ImapClientError},
    coroutine::{Imap, ImapOutput, ImapYield},
    send::IMAP_MAX_MESSAGE_LEN,
    session::{ImapSessionOpenOptions, ImapSessionTransport, imap_session_open},
    types::{core::TagGenerator, response::Capability},
};
use io_sasl::mechanism::Sasl;
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use url::Url;

use crate::net::NET_TIMEOUT;

/// The size the read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size the read buffer may grow to, in octets: a response may reach
/// io-imap's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * IMAP_MAX_MESSAGE_LEN;

/// One IMAP session over Himalaya's own host.
pub struct ImapHost {
    pub(crate) net: NetHost,
    pub(crate) buffers: ReadBuffers,
    pub(crate) tags: TagGenerator,
    #[cfg(feature = "smtp")]
    pub(crate) transport: ImapSessionTransport,
    handle: Handle,
    /// Whether a command lost the connection, refusing every later one.
    pub(crate) lost: bool,
}

impl ImapHost {
    /// Connects to `server` and opens the session, returning the host
    /// beside the capabilities the session ended on.
    ///
    /// The session asks the ALPN protocols of `tls` when it names none of
    /// its own. A read asking no deadline, the connect, the TLS handshake
    /// and each write wait [`NET_TIMEOUT`] at most.
    pub fn connect(
        server: &Url,
        tls: Tls,
        proxy: Proxy,
        sasl: Option<Sasl>,
        session: ImapSessionOpenOptions,
    ) -> Result<(Self, Vec<Capability<'static>>), ImapClientError> {
        let timeout = Some(NET_TIMEOUT);
        Self::connect_with(server, tls, proxy, sasl, session, timeout)
    }

    /// Connects as [`ImapHost::connect`] does, every read, connect,
    /// handshake and write waiting `read_timeout` at most.
    fn connect_with(
        server: &Url,
        tls: Tls,
        proxy: Proxy,
        sasl: Option<Sasl>,
        mut session: ImapSessionOpenOptions,
        read_timeout: Option<Duration>,
    ) -> Result<(Self, Vec<Capability<'static>>), ImapClientError> {
        if session.alpn.is_empty() {
            session.alpn = tls.rustls.alpn.clone();
        }

        let transport = ImapSessionTransport::from_url(server)?;
        let mut net = NetHost::new(tls, proxy);
        net.set_read_timeout(read_timeout);
        net.set_connect_timeout(read_timeout);
        net.set_write_timeout(read_timeout);

        let mut host = Self {
            net,
            buffers: ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
            tags: TagGenerator::new(),
            #[cfg(feature = "smtp")]
            transport: transport.clone(),
            handle: Handle(0),
            lost: false,
        };

        let open = imap_session_open(Io::<Imap>::new(), &transport, sasl, session);
        let (handle, data) = host.run(open)?;
        host.handle = handle;

        Ok((host, data.capability))
    }
}

impl ImapClient for ImapHost {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, ImapClientError>
    where
        F: Future<Output = Result<T, E>>,
        ImapClientError: From<E>,
    {
        if self.lost {
            return Err(ImapClientError::ConnectionLost);
        }

        let coroutine = pin!(coroutine);
        let mut pump = Pump::<Imap, _, _>::new(coroutine, &mut self.buffers);

        let output = loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => match request {
                    ImapYield::Tag(()) => answer.reply(ImapOutput::Tag(self.tags.generate())),
                    ImapYield::Net(ask) => self.net.answer(ask, answer),
                },
                PumpState::Complete(output) => break output,
            }
        };

        let output = output.map_err(ImapClientError::from);
        self.lost = output
            .as_ref()
            .is_err_and(ImapClientError::is_connection_lost);
        output
    }

    fn handle(&self) -> Handle {
        self.handle
    }
}

#[cfg(test)]
mod tests {
    use std::{
        error::Error,
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use io_free::net::NetError;
    use io_imap::{
        client::{ImapClient, ImapClientError},
        rfc3501::append::ImapMessageAppendOptions,
        send::{ImapCommandError, ImapCommandFailure, ImapSendError},
        session::{ImapSessionOpenError, ImapSessionOpenOptions},
        types::mailbox::Mailbox,
    };
    use pimalaya_stream::{proxy::Proxy, tls::Tls};
    use url::Url;

    use crate::imap::host::ImapHost;

    /// The read timeout the deadline tests give the host.
    const DEADLINE: Duration = Duration::from_millis(200);

    /// Connects to `server` without authenticating, every read, connect,
    /// handshake and write waiting [`DEADLINE`] at most.
    fn connect(server: &str) -> Result<ImapHost, ImapClientError> {
        let server = Url::parse(server).unwrap();
        let session = ImapSessionOpenOptions::default();
        let opened = ImapHost::connect_with(
            &server,
            Tls::default(),
            Proxy::None,
            None,
            session,
            Some(DEADLINE),
        );

        opened.map(|(host, _)| host)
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
            let server = format!("imaps://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("connect still blocked 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(
                err,
                ImapClientError::SessionOpen(ImapSessionOpenError::Net(NetError::TimedOut))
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
            let server = format!("imap://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("greeting still read 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(timed_out(&err), "{err:?}");
    }

    /// Whether `err` or one of its sources is a deadline passed.
    fn timed_out(err: &(dyn Error + 'static)) -> bool {
        let mut source = Some(err);

        while let Some(err) = source {
            if matches!(err.downcast_ref(), Some(NetError::TimedOut)) {
                return true;
            }

            source = err.source();
        }

        false
    }

    /// A server that stops reading fails a large APPEND once the read
    /// timeout passed.
    #[test]
    fn a_peer_not_reading_fails_a_write_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(b"* PREAUTH [CAPABILITY IMAP4rev1] ready\r\n")
                .unwrap();
            let mut line = String::new();
            BufReader::new(&mut stream).read_line(&mut line).unwrap();
            stream.write_all(b"+ go\r\n").unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let mut host = connect(&format!("imap://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let mailbox = Mailbox::try_from("INBOX").unwrap();
            let message = vec![b'x'; 64 << 20];
            let opts = ImapMessageAppendOptions::default();
            let _ = tx.send(host.append(mailbox, &message, opts).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("APPEND still writing 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(
                err,
                ImapClientError::Command(ImapCommandError {
                    command: "APPEND",
                    failure: ImapCommandFailure::Send(ImapSendError::Net(NetError::TimedOut)),
                })
            ),
            "{err:?}"
        );
    }

    /// A command failing mid-response loses the connection: the next one
    /// is refused unwritten, so the late response cannot answer it.
    #[test]
    fn a_command_after_a_lost_connection_is_refused_unwritten() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (late, send_late) = mpsc::channel::<()>();
        let (done, rest) = mpsc::channel();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(b"* PREAUTH [CAPABILITY IMAP4rev1] ready\r\n")
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let tag = line.split(' ').next().unwrap().to_owned();

            let _ = send_late.recv();
            let reply = format!("* LIST () \"/\" Ghost\r\n{tag} OK done\r\n");
            stream.write_all(reply.as_bytes()).unwrap();

            let mut bytes = Vec::new();
            let _ = reader.read_to_end(&mut bytes);
            let _ = done.send(bytes);
        });

        let mut host = connect(&format!("imap://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let _ = tx.send((host.noop().map(|_| ()), host));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (noop, mut host) = res.expect("NOOP still read 10 s after a 200 ms deadline");
        let err = noop.unwrap_err();
        assert!(err.is_connection_lost(), "{err:?}");

        late.send(()).unwrap();
        thread::sleep(Duration::from_millis(100));

        let again = host.noop().map(|_| ());
        assert!(
            matches!(again, Err(ImapClientError::ConnectionLost)),
            "{again:?}"
        );

        drop(host);
        let rest = rest.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(rest.is_empty(), "{}", String::from_utf8_lossy(&rest));
    }
}
