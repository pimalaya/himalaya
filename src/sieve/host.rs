//! # ManageSieve host
//!
//! The io-free host Himalaya runs io-managesieve's coroutines on:
//! pimalaya-stream's [`NetHost`] for the network, the handle of the
//! session's stream and the buffer its responses are read in.
//!
//! It implements io-managesieve's [`ManagesieveClient`], so the `sieve`
//! commands call the coroutines as methods.

use std::{pin::pin, time::Duration};

use io_free::{
    buffer::ReadBuffer,
    io::Io,
    net::{Handle, NetConnect, NetConnectTo, NetRead, NetTlsUpgrade},
    pump::{Pump, PumpState},
};
use io_managesieve::{
    client::{MANAGESIEVE_READ_TIMEOUT, ManagesieveClient, ManagesieveClientError},
    coroutine::{Managesieve, ManagesieveOutput, ManagesieveYield},
    send::MAX_RESPONSE,
    session::{
        ManagesieveSessionOpenOptions, ManagesieveSessionTransport, managesieve_session_open,
    },
};
use io_sasl::mechanism::Sasl;
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use url::Url;

/// The size the read buffer starts at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size the read buffer may grow to, in octets: a response may reach
/// io-managesieve's bound with bytes of the next one behind it.
const READ_BUFFER_LIMIT: usize = 2 * MAX_RESPONSE;

/// One ManageSieve session over Himalaya's own host.
pub struct SieveHost {
    net: NetHost,
    buffer: ReadBuffer,
    read_timeout: Option<Duration>,
    handle: Handle,
}

impl SieveHost {
    /// Connects to `server` and opens the session.
    ///
    /// The session asks the ALPN protocols of `tls` when it names none of
    /// its own. A read waits [`MANAGESIEVE_READ_TIMEOUT`] at most when the
    /// command asked no deadline.
    pub fn connect(
        server: &Url,
        tls: Tls,
        proxy: Proxy,
        sasl: Option<Sasl>,
        mut session: ManagesieveSessionOpenOptions,
    ) -> Result<Self, ManagesieveClientError> {
        if session.alpn.is_empty() {
            session.alpn = tls.rustls.alpn.clone();
        }

        let transport = ManagesieveSessionTransport::from_url(server)?;

        let mut host = Self {
            net: NetHost::new(tls, proxy),
            buffer: ReadBuffer::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
            read_timeout: Some(MANAGESIEVE_READ_TIMEOUT),
            handle: Handle(0),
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
                        let timeout = timeout.or(self.read_timeout);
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

        Ok(output?)
    }

    fn handle(&self) -> Handle {
        self.handle
    }
}
