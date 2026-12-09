//! # Late profiles
//!
//! The net module of Himalaya's catalogue: io-free-hosts' own, beside a
//! second one holding the profiles added once the [`App`](crate::app::App)
//! is built.
//!
//! A send on the App of an IMAP session adds its SMTP profile at the send
//! (see [`NetHost::add_profiles`]), so the `smtp` proxy's password command
//! runs then, never when the session opens. The streams of that second
//! host carry [`LATE`] in their handle.

use std::{future::Future, sync::Arc};

use io_free::{
    app::{self, Serve},
    buffer::HostBuffers,
    env::EnvGet,
    io::Io,
    net::{
        Handle, Net, NetClose, NetIo, NetOpenIo, NetRead, NetWrite, NetYield,
        connect::{NetConnectTo, NetOpen},
        datagram::DatagramIo,
        tls::{NetTlsAccept, NetTlsUpgrade},
    },
    pump::Answer,
    slot,
    vocab::{Vocab, Yields},
};
use io_free_hosts::net::{std::NetHostStd, view::NetView};

/// The bit marking the handle of a stream of the late host.
pub const LATE: u32 = 1 << 31;

/// io-free-hosts' net module over the App's view, and the one over the
/// profiles added later, if any.
#[derive(Debug)]
pub struct NetHost {
    host: NetHostStd,
    late: Option<(Arc<NetView>, NetHostStd)>,
}

impl NetHost {
    /// Opens the streams of the profiles of `view` on a host of their
    /// own, replacing the one a call before built with its streams.
    #[cfg(all(feature = "imap", feature = "smtp"))]
    pub fn add_profiles(&mut self, view: NetView) {
        let view = Arc::new(view);
        let host = NetHostStd::new(Arc::clone(&view));
        self.late = Some((view, host));
    }

    /// The late host when it holds `profile`.
    fn late_profile(&self, to: &NetConnectTo) -> Option<&NetHostStd> {
        let (view, host) = self.late.as_ref()?;
        view.profiles.contains_key(&to.profile).then_some(host)
    }

    /// Whether the late host serves `ask`.
    fn is_late(&self, ask: &NetYield) -> bool {
        let handle = match ask {
            NetYield::Open(to) => return self.late_profile(to).is_some(),
            NetYield::TlsUpgrade(params) => params.handle,
            NetYield::Read(params) => params.handle,
            NetYield::Write(params) => params.handle,
            NetYield::Close(handle) => *handle,
            _ => return false,
        };

        self.late.is_some() && handle.0 & LATE != 0
    }
}

/// Builds the module from the App's view, adding no profile.
impl app::Module<'_> for NetHost {
    type Vocab = Net;
    type View = Arc<NetView>;

    fn new(view: Arc<NetView>) -> Self {
        Self {
            host: NetHostStd::new(view),
            late: None,
        }
    }
}

/// Serves the requests of a late profile's streams on the late host, its
/// handles marked, and every other on io-free-hosts' own.
impl<V> Serve<Net, V> for NetHost
where
    V: NetIo + NetOpenIo + DatagramIo + Yields<NetTlsAccept> + Yields<EnvGet>,
{
    fn serve<B: HostBuffers>(&mut self, ask: NetYield, mut answer: Answer<'_, V, B>) {
        if !self.is_late(&ask) {
            return self.host.serve(ask, answer);
        }

        let Some((_, late)) = self.late.as_mut() else {
            return self.host.serve(ask, answer);
        };

        let own = |handle: Handle| Handle(handle.0 & !LATE);

        match ask {
            NetYield::Open(NetConnectTo { endpoint, profile }) => {
                match late.connect(endpoint, profile) {
                    Ok(handle) => {
                        let handle = Handle(handle.0 | LATE);
                        answer.reply(<V as Yields<NetOpen>>::reply(Ok(handle)));
                    }
                    Err(err) => answer.fail::<NetOpen>(err),
                }
            }
            NetYield::TlsUpgrade(params) => {
                match late.tls_upgrade(own(params.handle), &params.host, params.alpn) {
                    Ok(()) => answer.reply(<V as Yields<NetTlsUpgrade>>::reply(Ok(()))),
                    Err(err) => answer.fail::<NetTlsUpgrade>(err),
                }
            }
            NetYield::Read(params) => {
                let read = match answer.spare(params.handle) {
                    Ok(spare) => late.read(own(params.handle), spare, params.timeout),
                    Err(err) => Err(err.into()),
                };

                match read {
                    Ok(n) => answer.filled(params.handle, n),
                    Err(err) => answer.fail::<NetRead>(err),
                }
            }
            NetYield::Write(params) => {
                let written = late.write(own(params.handle), &params.bytes);
                answer.reply(<V as Yields<NetWrite>>::reply(written));
            }
            NetYield::Close(handle) => {
                let closed = late.close(own(handle));
                answer.buffers().remove(handle);
                answer.reply(<V as Yields<NetClose>>::reply(closed));
            }
            ask => self.host.serve(ask, answer),
        }
    }

    fn front(
        &self,
        io: Io<V>,
        ask: NetYield,
    ) -> Result<impl Future<Output = <V as Vocab>::Output<'static>> + use<V>, NetYield> {
        let late = match &ask {
            NetYield::Connect(to) => self.late_profile(to),
            _ => None,
        };

        <NetHostStd as Serve<Net, V>>::front(late.unwrap_or(&self.host), io, ask)
    }
}

/// The module `app!` reads.
pub type Module<'a> = NetHost;

/// Its slot.
pub type Slot = slot::Net;
