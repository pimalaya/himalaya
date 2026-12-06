//! # HTTP script
//!
//! A network answering each request with the next scripted response, for
//! the tests running the Gmail, Graph and JMAP backends through
//! Himalaya's HTTP host and io-http's real layer, without a network.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use io_free::{
    buffer::HostBuffers,
    net::{Handle, Net, NetOutput, NetYield},
    pump::Answer,
};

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
    pub fn answer<B: HostBuffers>(&mut self, ask: NetYield, mut answer: Answer<'_, Net, B>) {
        match ask {
            NetYield::Connect(_) => {
                let handle = Handle(self.connects);
                self.connects += 1;
                answer.reply(NetOutput::Connect(Ok(handle)));
            }
            NetYield::TlsUpgrade(_) => answer.reply(NetOutput::TlsUpgrade(Ok(()))),
            NetYield::Write((_, bytes)) => {
                let mut requests = self.requests.lock().unwrap();

                if self.answered {
                    requests.push(String::new());
                    self.answered = false;
                }

                let request = requests.last_mut().unwrap();
                request.push_str(&String::from_utf8_lossy(&bytes));
                answer.reply(NetOutput::Write(Ok(())));
            }
            NetYield::Close(handle) => {
                answer.buffers().remove(handle);
                answer.reply(NetOutput::Close(Ok(())));
            }
            NetYield::Read((handle, _)) => {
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
