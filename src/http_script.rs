//! # HTTP script
//!
//! The net module of the tests: the binary's own over real sockets, or a
//! network answering each request with the next scripted response, for
//! the tests running the Gmail, Graph and JMAP backends through io-http's
//! real layer without a network.

use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};

#[cfg(all(feature = "imap", feature = "smtp"))]
use io_free::net::connect::NetProfile;
use io_free::{
    app::{self, Serve},
    buffer::HostBuffers,
    env::EnvGet,
    io::Io,
    net::{
        Handle, Net, NetClose, NetIo, NetOpenIo, NetWrite, NetYield,
        connect::NetConnect,
        datagram::DatagramIo,
        tls::{NetTlsAccept, NetTlsUpgrade},
    },
    pump::Answer,
    slot,
    vocab::{Vocab, Yields},
};
use io_free_hosts::net::{std::NetHostStd, view::NetView};
#[cfg(all(feature = "imap", feature = "smtp"))]
use io_free_hosts::net::{std::NetProfileAddError, view::NetProfileView};

/// The net module of the tests.
pub enum NetModule {
    /// The binary's own, over real sockets.
    Std(Box<NetHostStd>),
    /// A script answering canned responses.
    Script(Script),
}

impl NetModule {
    /// Adds `profile` to the binary's module, as
    /// [`NetHostStd::profile_add`] does; a script takes any.
    #[cfg(all(feature = "imap", feature = "smtp"))]
    pub fn profile_add(
        &mut self,
        profile: NetProfile,
        settings: NetProfileView,
    ) -> Result<(), NetProfileAddError> {
        match self {
            Self::Std(host) => host.profile_add(profile, settings),
            Self::Script(_) => Ok(()),
        }
    }
}

/// Built over real sockets; a test swaps a script in.
impl app::Module<'_> for NetModule {
    type Vocab = Net;
    type View = Arc<NetView>;

    fn new(view: Arc<NetView>) -> Self {
        Self::Std(Box::new(NetHostStd::new(view)))
    }
}

impl<V> Serve<Net, V> for NetModule
where
    V: NetIo + NetOpenIo + DatagramIo + Yields<NetTlsAccept> + Yields<EnvGet>,
{
    fn serve<B: HostBuffers>(&mut self, ask: NetYield, answer: Answer<'_, V, B>) {
        match self {
            Self::Std(host) => host.serve(ask, answer),
            Self::Script(script) => script.answer(ask, answer),
        }
    }

    fn front(
        &self,
        io: Io<V>,
        ask: NetYield,
    ) -> Result<impl Future<Output = <V as Vocab>::Output<'static>> + use<V>, NetYield> {
        match self {
            Self::Std(host) => <NetHostStd as Serve<Net, V>>::front(host, io, ask),
            Self::Script(_) => Err(ask),
        }
    }
}

/// The module `app!` reads.
pub type Module<'a> = NetModule;

/// Its slot.
pub type Slot = slot::Net;

/// A network answering each request with the next scripted response,
/// keeping the requests written to it.
pub struct Script {
    responses: VecDeque<Vec<u8>>,
    response: VecDeque<u8>,
    requests: Arc<Mutex<Vec<String>>>,
    answered: bool,
    connects: u32,
}

impl Script {
    /// A network answering `responses` in order, beside the requests
    /// written to it, one string each.
    pub fn new(responses: Vec<Vec<u8>>) -> (Self, Arc<Mutex<Vec<String>>>) {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let script = Self {
            responses: responses.into(),
            response: VecDeque::new(),
            requests: requests.clone(),
            answered: true,
            connects: 0,
        };

        (script, requests)
    }

    /// Answers one network request: a connection opens, a write is kept.
    ///
    /// A read takes what is left of the response to the last request, the
    /// end of the stream once none is.
    fn answer<V, B>(&mut self, ask: NetYield, mut answer: Answer<'_, V, B>)
    where
        V: NetIo,
        B: HostBuffers,
    {
        match ask {
            NetYield::Connect(_) => {
                let handle = Handle(self.connects);
                self.connects += 1;
                answer.reply(<V as Yields<NetConnect>>::reply(Ok(handle)));
            }
            NetYield::TlsUpgrade(_) => answer.reply(<V as Yields<NetTlsUpgrade>>::reply(Ok(()))),
            NetYield::Write(params) => {
                let mut requests = self.requests.lock().unwrap();

                if self.answered {
                    requests.push(String::new());
                    self.answered = false;
                }

                let request = requests.last_mut().unwrap();
                request.push_str(&String::from_utf8_lossy(&params.bytes));
                answer.reply(<V as Yields<NetWrite>>::reply(Ok(())));
            }
            NetYield::Close(handle) => {
                answer.buffers().remove(handle);
                answer.reply(<V as Yields<NetClose>>::reply(Ok(())));
            }
            NetYield::Read(params) => {
                let handle = params.handle;

                if !self.answered {
                    let response = self.responses.pop_front().unwrap_or_default();
                    self.response = response.into();
                    self.answered = true;
                }

                loop {
                    let spare = answer.spare(handle).expect("read buffer full");
                    let n = spare.len().min(self.response.len());

                    for (byte, read) in spare.iter_mut().zip(self.response.drain(..n)) {
                        *byte = read;
                    }

                    if self.response.is_empty() {
                        answer.filled(handle, n);
                        break;
                    }

                    answer.buffers().filled(handle, n);
                }
            }
            _ => unreachable!("the script serves streams only"),
        }
    }
}

/// A 200 response carrying `body` as `content_type`.
pub fn ok(content_type: &str, body: &str) -> Vec<u8> {
    let len = body.len();
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}");
    format!("{head}\r\nContent-Length: {len}\r\n\r\n{body}").into_bytes()
}

/// A response of status `code` carrying the JSON `body`, as a provider
/// refusing a request answers.
pub fn refused(code: u16, body: &str) -> Vec<u8> {
    let len = body.len();
    let head = format!("HTTP/1.1 {code} Refused\r\nContent-Type: application/json");
    format!("{head}\r\nContent-Length: {len}\r\n\r\n{body}").into_bytes()
}
