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

use std::{pin::pin, time::Duration};

use io_free::{
    buffer::ReadBuffers,
    io::Io,
    net::{Handle, NetConnect, NetConnectTo, NetRead, NetTlsUpgrade},
    pump::{Pump, PumpState},
};
use io_imap::{
    client::{IMAP_READ_TIMEOUT, ImapClient, ImapClientError},
    coroutine::{Imap, ImapOutput, ImapYield},
    send::IMAP_MAX_MESSAGE_LEN,
    session::{ImapSessionOpenOptions, ImapSessionTransport, imap_session_open},
    types::{core::TagGenerator, response::Capability},
};
use io_sasl::mechanism::Sasl;
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use url::Url;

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
    pub(crate) read_timeout: Option<Duration>,
    #[cfg(feature = "smtp")]
    pub(crate) transport: ImapSessionTransport,
    handle: Handle,
}

impl ImapHost {
    /// Connects to `server` and opens the session, returning the host
    /// beside the capabilities the session ended on.
    ///
    /// The session asks the ALPN protocols of `tls` when it names none of
    /// its own. A read waits [`IMAP_READ_TIMEOUT`] at most when the
    /// command asked no deadline.
    pub fn connect(
        server: &Url,
        tls: Tls,
        proxy: Proxy,
        sasl: Option<Sasl>,
        mut session: ImapSessionOpenOptions,
    ) -> Result<(Self, Vec<Capability<'static>>), ImapClientError> {
        if session.alpn.is_empty() {
            session.alpn = tls.rustls.alpn.clone();
        }

        let transport = ImapSessionTransport::from_url(server)?;

        let mut host = Self {
            net: NetHost::new(tls, proxy),
            buffers: ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
            tags: TagGenerator::new(),
            read_timeout: Some(IMAP_READ_TIMEOUT),
            #[cfg(feature = "smtp")]
            transport: transport.clone(),
            handle: Handle(0),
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
        let coroutine = pin!(coroutine);
        let mut pump = Pump::<Imap, _, _>::new(coroutine, &mut self.buffers);

        let output = loop {
            match pump.resume() {
                PumpState::Yielded {
                    request,
                    mut answer,
                } => match request {
                    ImapYield::Tag(()) => answer.reply(ImapOutput::Tag(self.tags.generate())),
                    ImapYield::Connect(NetConnectTo { endpoint, profile }) => {
                        match self.net.connect(endpoint, profile) {
                            Ok(handle) => answer.reply(ImapOutput::Connect(Ok(handle))),
                            Err(err) => answer.fail::<NetConnect>(err),
                        }
                    }
                    ImapYield::TlsUpgrade((handle, name, alpn)) => {
                        match self.net.tls_upgrade(handle, &name, alpn) {
                            Ok(()) => answer.reply(ImapOutput::TlsUpgrade(Ok(()))),
                            Err(err) => answer.fail::<NetTlsUpgrade>(err),
                        }
                    }
                    ImapYield::Read((handle, timeout)) => {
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
                    ImapYield::Write((handle, bytes)) => {
                        let written = self.net.write(handle, &bytes);
                        answer.reply(ImapOutput::Write(written));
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
