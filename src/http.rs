//! # HTTP host
//!
//! The io-free host Himalaya runs the coroutines of io-jmap, io-gmail and
//! io-msgraph on: io-http's [`HttpLayer`] answering their [`Http`]
//! requests over pimalaya-stream's [`NetHost`], with the read buffers.
//!
//! The layer keeps one connection per origin, so a blob or a batch on
//! another host than the API's needs no client of its own.
//!
//! Each backend hands the host the context its client trait reads (the
//! credential, the session, the mailbox owner) and implements that trait
//! over [`HttpHost::pump`], so its adapter calls the methods as before.
//!
//! The host follows no redirect itself: a 3xx comes back to the coroutine
//! unchanged, and a redirect the coroutine may follow is decided as the
//! coroutine proposes, the layer answering `HttpRedirectDecide`.

use std::{
    future::Future,
    pin::{Pin, pin},
    time::Duration,
};

use io_free::{
    buffer::{ReadBuffer, ReadBuffers},
    io::Io,
    net::Net,
    pump::{Pump, PumpState},
};
use io_http::{
    coroutine::Http, layer::HttpLayer, rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN,
};
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};

#[cfg(test)]
use crate::http_script::Script;
use crate::net::NET_TIMEOUT;

/// The size the read buffers start at, in octets.
const READ_BUFFER_SIZE: usize = 16 * 1024;

/// The size a read buffer may grow to, in octets: past the largest head.
///
/// A head too long fails in its coroutine before the buffer is full; a
/// body moves out as it is read and never needs it.
const READ_BUFFER_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// The network vocabulary token the layer runs with.
const NET: Io<Net> = Io::new();

/// The HTTP connections of one backend over Himalaya's own host, beside
/// the `context` its client trait reads.
pub struct HttpHost<C> {
    net: HttpNet,
    buffers: ReadBuffers,
    layer: HttpLayer,
    /// What the backend's client trait reads: its credential, its session
    /// or its mailbox owner.
    pub context: C,
}

/// What answers the network requests of the layer.
enum HttpNet {
    /// pimalaya-stream's host, over real sockets.
    Host(NetHost),
    /// A script answering canned responses, for the tests.
    #[cfg(test)]
    Script(Script),
}

impl<C> HttpHost<C> {
    /// A host opening its connections with `tls` and `proxy` as the
    /// requests need them, offering the ALPN protocols of `tls`.
    ///
    /// It offers `http/1.1` when `tls` names none. A read asking no
    /// deadline, the connect, the TLS handshake and each write wait
    /// [`NET_TIMEOUT`] at most. Nothing is sent yet.
    pub fn new(tls: Tls, proxy: Proxy, context: C) -> Self {
        Self::with_timeout(tls, proxy, context, Some(NET_TIMEOUT))
    }

    /// A host as [`HttpHost::new`] builds it, every read, connect,
    /// handshake and write waiting `read_timeout` at most.
    fn with_timeout(tls: Tls, proxy: Proxy, context: C, read_timeout: Option<Duration>) -> Self {
        let mut layer = HttpLayer::default();
        if !tls.rustls.alpn.is_empty() {
            layer.alpn = tls.rustls.alpn.clone();
        }

        let mut net = NetHost::new(tls, proxy);
        net.set_read_timeout(read_timeout);
        net.set_connect_timeout(read_timeout);
        net.set_write_timeout(read_timeout);

        Self {
            net: HttpNet::Host(net),
            buffers: ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
            layer,
            context,
        }
    }

    /// A host whose network is `script`, its idle connections reused
    /// unchecked so that each read takes the next canned response.
    #[cfg(test)]
    pub(crate) fn scripted(script: Script, context: C) -> Self {
        let mut layer = HttpLayer::default();
        layer.probe = false;

        Self {
            net: HttpNet::Script(script),
            buffers: ReadBuffers::new(READ_BUFFER_SIZE, READ_BUFFER_LIMIT),
            layer,
            context,
        }
    }

    /// Runs a coroutine over [`Http`] to completion, each request
    /// answered by the layer over the network.
    ///
    /// The coroutine comes behind a trait object, so this loop compiles
    /// once per output type, not once per method.
    pub fn pump<O>(&mut self, coroutine: Pin<&mut dyn Future<Output = O>>) -> O {
        let Self {
            net,
            buffers,
            layer,
            ..
        } = self;

        let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBuffer::new(1, 1));

        loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => {
                    let reply = pin!(layer.answer(NET, request));
                    answer.reply(net.pump(buffers, reply));
                }
                PumpState::Complete(output) => break output,
            }
        }
    }
}

impl HttpNet {
    /// Runs a coroutine over the network requests to completion, a read
    /// asking no deadline waiting the host's read timeout.
    fn pump<O>(
        &mut self,
        buffers: &mut ReadBuffers,
        coroutine: Pin<&mut dyn Future<Output = O>>,
    ) -> O {
        let mut pump = Pump::<Net, _, _>::new(coroutine, buffers);

        loop {
            let (request, answer) = match pump.resume() {
                PumpState::Yielded { request, answer } => (request, answer),
                PumpState::Complete(output) => break output,
            };

            match self {
                Self::Host(host) => host.answer(request, answer),
                #[cfg(test)]
                Self::Script(script) => script.answer(request, answer),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpListener,
        pin::pin,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use io_free::{io::Io, net::NetError};
    use io_http::{
        coroutine::{
            Http, HttpRedirectDecideParams, HttpRedirectDecision, HttpSendError, HttpSendParams,
            http_redirect_decide, http_send,
        },
        rfc9110::{request::HttpRequest, status::HttpStatusCode},
    };
    use pimalaya_stream::{proxy::Proxy, tls::Tls};
    use url::Url;

    use crate::{http::HttpHost, http_script::Script};

    /// The read timeout the deadline tests give the host.
    const DEADLINE: Duration = Duration::from_millis(200);

    /// Sends `request` off the test's thread through a host waiting
    /// [`DEADLINE`] at most, `None` when it is still blocked 10 s later.
    fn send(request: HttpRequest) -> Option<Result<(), HttpSendError>> {
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let mut host = HttpHost::with_timeout(Tls::default(), Proxy::None, (), Some(DEADLINE));
            let params = HttpSendParams::new(request);
            let send = pin!(http_send(Io::<Http>::new(), params));
            let _ = tx.send(host.pump(send).map(|_| ()));
        });

        rx.recv_timeout(Duration::from_secs(10)).ok()
    }

    /// A 3xx comes back to the coroutine as its response, the host
    /// sending nothing more.
    #[test]
    fn a_redirect_comes_back_unfollowed() {
        let response = "HTTP/1.1 302 Found\r\nLocation: https://other.example/\r\n\
                        Content-Length: 0\r\n\r\n";
        let (script, requests) = Script::new(vec![response.as_bytes().to_vec()]);
        let mut host = HttpHost::scripted(script, ());

        let url = Url::parse("https://example.com/").unwrap();
        let params = HttpSendParams::new(HttpRequest::get(url));
        let output = host.pump(pin!(http_send(Io::<Http>::new(), params)));

        assert_eq!(output.unwrap().status, HttpStatusCode(302));
        assert_eq!(requests.lock().unwrap().len(), 1);
    }

    /// The host decides each redirect as the coroutine proposes, whatever
    /// the origin.
    #[test]
    fn a_redirect_is_decided_as_the_coroutine_proposes() {
        let (script, requests) = Script::new(Vec::new());
        let mut host = HttpHost::scripted(script, ());
        let proposals = [
            HttpRedirectDecision::Stop,
            HttpRedirectDecision::FollowWithoutAuth,
            HttpRedirectDecision::FollowWithAuth,
        ];

        for proposed in proposals {
            for same_origin in [true, false] {
                let params = HttpRedirectDecideParams {
                    status: HttpStatusCode(302),
                    method: String::from("GET"),
                    from: Url::parse("https://example.com/").unwrap(),
                    to: Url::parse("https://other.example/").unwrap(),
                    same_origin,
                    proposed,
                };
                let decide = pin!(http_redirect_decide(Io::<Http>::new(), params));
                assert_eq!(host.pump(decide), proposed);
            }
        }

        assert!(requests.lock().unwrap().is_empty());
    }

    /// A server accepting the connection and never answering the
    /// ClientHello fails the request once the read timeout passed.
    #[test]
    fn a_silent_tls_peer_fails_the_connect_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let url = Url::parse(&format!("https://127.0.0.1:{port}/")).unwrap();
        let res = send(HttpRequest::get(url));
        let err = res.expect("connect still blocked 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(err, HttpSendError::Connect(NetError::TimedOut)),
            "{err:?}"
        );
    }

    /// A server reading the head and never answering fails the request
    /// once the read timeout passed.
    #[test]
    fn a_silent_peer_fails_the_read_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        let res = send(HttpRequest::get(url));
        let err = res.expect("read still blocked 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(err, HttpSendError::Net(NetError::TimedOut)),
            "{err:?}"
        );
    }

    /// A server that stops reading fails a large upload once the read
    /// timeout passed.
    #[test]
    fn a_peer_not_reading_fails_a_write_at_the_read_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_secs(30));
        });

        let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        let request = HttpRequest {
            method: String::from("POST"),
            ..HttpRequest::get(url).body(vec![b'x'; 64 << 20])
        };
        let res = send(request);
        let err = res.expect("upload still writing 10 s after a 200 ms deadline");
        let err = err.unwrap_err();

        assert!(
            matches!(err, HttpSendError::Net(NetError::TimedOut)),
            "{err:?}"
        );
    }

    /// The ClientHello a host built on `tls` sends, read by a peer that
    /// answers nothing.
    fn client_hello(tls: Tls) -> Vec<u8> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let peer = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut hello = vec![0; 5];
            stream.read_exact(&mut hello).unwrap();
            let len = usize::from(u16::from_be_bytes([hello[3], hello[4]]));
            hello.resize(5 + len, 0);
            stream.read_exact(&mut hello[5..]).unwrap();
            hello
        });

        let url = Url::parse(&format!("https://127.0.0.1:{port}/")).unwrap();
        let mut host = HttpHost::with_timeout(tls, Proxy::None, (), Some(DEADLINE));
        let params = HttpSendParams::new(HttpRequest::get(url));
        let _ = host.pump(pin!(http_send(Io::<Http>::new(), params)));

        peer.join().unwrap()
    }

    /// Whether `hello` offers the ALPN protocol `id`, its length first.
    fn offers(hello: &[u8], id: &str) -> bool {
        let mut entry = vec![id.len() as u8];
        entry.extend_from_slice(id.as_bytes());
        hello.windows(entry.len()).any(|window| window == entry)
    }

    /// The host offers `http/1.1` by ALPN when the configuration names no
    /// protocol, and the configured ones alone otherwise.
    #[test]
    fn the_host_offers_http_1_1_unless_the_configuration_names_others() {
        let hello = client_hello(Tls::default());
        assert!(offers(&hello, "http/1.1"));

        let mut tls = Tls::default();
        tls.rustls.alpn = vec![String::from("h2")];
        let hello = client_hello(tls);
        assert!(offers(&hello, "h2"));
        assert!(!offers(&hello, "http/1.1"));
    }
}
