//! # ManageSieve host
//!
//! The io-free host Himalaya runs io-managesieve's coroutines on:
//! pimalaya-stream's [`NetHost`] for the network, the handle of the
//! session's stream and the buffer its responses are read in.
//!
//! It implements io-managesieve's [`ManagesieveClient`], so the `sieve`
//! commands call the coroutines as methods. ManageSieve has no tags: once a
//! command fails mid-response, a late reply would answer the next one, so
//! the host refuses every command after such a failure.

use std::{pin::pin, time::Duration};

use io_free::{
    buffer::ReadBuffer,
    io::Io,
    net::{Handle, NetConnect, NetConnectTo, NetRead, NetTlsUpgrade},
    pump::{Pump, PumpState},
};
use io_managesieve::{
    client::{ManagesieveClient, ManagesieveClientError},
    coroutine::{Managesieve, ManagesieveOutput, ManagesieveYield},
    send::MAX_RESPONSE,
    session::{
        ManagesieveSessionOpenOptions, ManagesieveSessionTransport, managesieve_session_open,
    },
};
use io_sasl::mechanism::Sasl;
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use url::Url;

use crate::net::NET_TIMEOUT;

/// The size the read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size the read buffer may grow to, in octets: a response may reach
/// io-managesieve's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * MAX_RESPONSE;

/// One ManageSieve session over Himalaya's own host.
pub struct SieveHost {
    net: NetHost,
    buffer: ReadBuffer,
    handle: Handle,
    lost: bool,
}

impl SieveHost {
    /// Connects to `server` and opens the session.
    ///
    /// The session asks the ALPN protocols of `tls` when it names none of
    /// its own. A read asking no deadline, the connect, the TLS handshake
    /// and each write wait [`NET_TIMEOUT`] at most.
    pub fn connect(
        server: &Url,
        tls: Tls,
        proxy: Proxy,
        sasl: Option<Sasl>,
        session: ManagesieveSessionOpenOptions,
    ) -> Result<Self, ManagesieveClientError> {
        let timeout = Some(NET_TIMEOUT);
        Self::connect_with(server, tls, proxy, sasl, session, timeout)
    }

    /// Connects as [`SieveHost::connect`] does, every read, connect,
    /// handshake and write waiting `read_timeout` at most.
    fn connect_with(
        server: &Url,
        tls: Tls,
        proxy: Proxy,
        sasl: Option<Sasl>,
        mut session: ManagesieveSessionOpenOptions,
        read_timeout: Option<Duration>,
    ) -> Result<Self, ManagesieveClientError> {
        if session.alpn.is_empty() {
            session.alpn = tls.rustls.alpn.clone();
        }

        let transport = ManagesieveSessionTransport::from_url(server)?;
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

        let open = managesieve_session_open(Io::<Managesieve>::new(), &transport, sasl, session);
        let (handle, _) = host.run(open)?;
        host.handle = handle;

        Ok(host)
    }
}

impl ManagesieveClient for SieveHost {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, ManagesieveClientError>
    where
        F: Future<Output = Result<T, E>>,
        ManagesieveClientError: From<E>,
    {
        if self.lost {
            return Err(ManagesieveClientError::ConnectionLost);
        }

        let coroutine = pin!(coroutine);
        let mut pump = Pump::<Managesieve, _, _>::new(coroutine, &mut self.buffer);

        let output = loop {
            match pump.resume() {
                PumpState::Yielded {
                    request,
                    mut answer,
                } => match request {
                    ManagesieveYield::Connect(NetConnectTo { endpoint, profile }) => {
                        match self.net.connect(endpoint, profile) {
                            Ok(handle) => answer.reply(ManagesieveOutput::Connect(Ok(handle))),
                            Err(err) => answer.fail::<NetConnect>(err),
                        }
                    }
                    ManagesieveYield::TlsUpgrade((handle, name, alpn)) => {
                        match self.net.tls_upgrade(handle, &name, alpn) {
                            Ok(()) => answer.reply(ManagesieveOutput::TlsUpgrade(Ok(()))),
                            Err(err) => answer.fail::<NetTlsUpgrade>(err),
                        }
                    }
                    ManagesieveYield::Read((handle, timeout)) => {
                        let read = match answer.spare(handle) {
                            Ok(spare) => self.net.read(handle, spare, timeout),
                            Err(err) => Err(err.into()),
                        };

                        match read {
                            Ok(n) => answer.filled(handle, n),
                            Err(err) => answer.fail::<NetRead>(err),
                        }
                    }
                    ManagesieveYield::Write((handle, bytes)) => {
                        let written = self.net.write(handle, &bytes);
                        answer.reply(ManagesieveOutput::Write(written));
                    }
                },
                PumpState::Complete(output) => break output,
            }
        };

        let output = output.map_err(ManagesieveClientError::from);
        self.lost = output
            .as_ref()
            .is_err_and(ManagesieveClientError::is_connection_lost);
        output
    }

    fn handle(&self) -> Handle {
        self.handle
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use io_free::net::NetError;
    use io_managesieve::{
        client::{ManagesieveClient, ManagesieveClientError},
        rfc5804::{noop::ManagesieveNoopError, putscript::ManagesieveScriptPutError},
        send::ManagesieveCommandSendError,
        session::{ManagesieveSessionOpenError, ManagesieveSessionOpenOptions},
    };
    use pimalaya_stream::{proxy::Proxy, tls::Tls};
    use url::Url;

    use crate::sieve::host::SieveHost;

    /// The read timeout the deadline tests give the host.
    const DEADLINE: Duration = Duration::from_millis(200);

    /// Connects to `server` without authenticating, every read, connect,
    /// handshake and write waiting [`DEADLINE`] at most.
    fn connect(server: &str) -> Result<SieveHost, ManagesieveClientError> {
        let server = Url::parse(server).unwrap();
        let session = ManagesieveSessionOpenOptions::default();
        let tls = Tls::default();
        SieveHost::connect_with(&server, tls, Proxy::None, None, session, Some(DEADLINE))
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
            let server = format!("sieves://127.0.0.1:{port}");
            let _ = tx.send(connect(&server).map(|_| ()));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let err = res.expect("connect still blocked 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(
                err,
                ManagesieveClientError::SessionOpen(ManagesieveSessionOpenError::Net(
                    NetError::TimedOut
                ))
            ),
            "{err:?}"
        );
    }

    /// A server going silent after the greeting fails a command once the
    /// read timeout passed, and loses the connection.
    #[test]
    fn a_silent_peer_fails_the_read_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"OK\r\n").unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let mut host = connect(&format!("sieve://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let _ = tx.send((host.noop(None).map(|_| ()), host.noop(None).map(|_| ())));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (noop, next) = res.expect("NOOP still read 10 s after a 200 ms deadline");
        let err = noop.unwrap_err();

        assert!(
            matches!(
                err,
                ManagesieveClientError::Noop(ManagesieveNoopError::Send(
                    ManagesieveCommandSendError::Net(NetError::TimedOut)
                ))
            ),
            "{err:?}"
        );
        assert!(
            matches!(next, Err(ManagesieveClientError::ConnectionLost)),
            "{next:?}"
        );
    }

    /// A server that stops reading fails a large PUTSCRIPT once the read
    /// timeout passed, and loses the connection.
    #[test]
    fn a_peer_not_reading_fails_a_write_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"OK\r\n").unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let mut host = connect(&format!("sieve://127.0.0.1:{port}")).unwrap();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let put = host.put_script(String::from("big"), vec![b'#'; 64 << 20]);
            let _ = tx.send((put.map(|_| ()), host.noop(None).map(|_| ())));
        });

        let res = rx.recv_timeout(Duration::from_secs(10));
        let (put, next) = res.expect("PUTSCRIPT still writing 10 s after a 200 ms deadline");
        let err = put.unwrap_err();

        assert!(
            matches!(
                err,
                ManagesieveClientError::ScriptPut(ManagesieveScriptPutError::Send(
                    ManagesieveCommandSendError::Net(NetError::TimedOut)
                ))
            ),
            "{err:?}"
        );
        assert!(
            matches!(next, Err(ManagesieveClientError::ConnectionLost)),
            "{next:?}"
        );
    }

    /// A command failing mid-response loses the connection: the next one is
    /// refused unwritten, so no late reply can answer it.
    #[test]
    fn a_command_after_a_lost_connection_is_refused_unwritten() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"OK\r\n").unwrap();
            let mut noop = [0; 6];
            stream.read_exact(&mut noop).unwrap();
            stream.write_all(b"OK \"unterminated\r\n").unwrap();

            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).unwrap();
            rest
        });

        let server_url = Url::parse(&format!("sieve://127.0.0.1:{port}")).unwrap();
        let session = ManagesieveSessionOpenOptions::default();
        let mut host =
            SieveHost::connect(&server_url, Tls::default(), Proxy::None, None, session).unwrap();

        let err = host.noop(None).unwrap_err();
        assert!(err.is_connection_lost(), "{err:?}");

        let again = host.noop(None);
        assert!(
            matches!(again, Err(ManagesieveClientError::ConnectionLost)),
            "{again:?}"
        );

        drop(host);
        assert!(server.join().unwrap().is_empty());
    }
}
