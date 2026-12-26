//! # App
//!
//! Himalaya's catalogue: the std host of each domain every protocol runs
//! its coroutines on, and the filesystem module io-mbox's lock host
//! replaces when mbox is built.
//!
//! The net module comes with a network backend, the random one with IMAP,
//! SMTP or ManageSieve, which alone ask it.
//!
//! An [`App`] is built from the `NetView` of the backends it connects
//! (`crate::config::net`), which it shares: a client owns one, its
//! sessions being handles into it.
//!
//! What reaches no network (the configuration loader, the secret
//! commands, the local stores) runs on [`App::local`].

#[cfg(network)]
use std::sync::Arc;

use io_free::{app, buffer::ReadBuffers};
#[cfg(network)]
use io_net_std::view::NetView;

app! {
    #[cfg(network)]
    net: io_net_std;
    env: io_env_std;
    fs: crate::app::fs;
    process: io_process_std;
    #[cfg(any(feature = "imap", feature = "smtp", feature = "sieve"))]
    random: io_random_std;
    time: io_time_std;
}

/// The size each read buffer starts at, in octets.
pub const BUFFER_SIZE: usize = 16 * 1024;

/// The most a read buffer grows to, in octets: what the most demanding
/// backend of the build reads at once.
pub const READ_LIMIT: usize = {
    let limit = BUFFER_SIZE;
    #[cfg(any(feature = "jmap", feature = "gmail", feature = "msgraph"))]
    let limit = max(
        limit,
        16 * io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN,
    );
    #[cfg(feature = "smtp")]
    let limit = max(limit, 2 * io_smtp::send::SMTP_MAX_REPLY_LEN);
    #[cfg(feature = "imap")]
    let limit = max(limit, 2 * io_imap::send::IMAP_MAX_MESSAGE_LEN);
    #[cfg(feature = "sieve")]
    let limit = max(limit, 2 * io_managesieve::send::MAX_RESPONSE);
    limit
};

/// The greater of `a` and `b`, in a const.
#[allow(dead_code)]
const fn max(a: usize, b: usize) -> usize {
    if a > b { a } else { b }
}

/// The configuration an [`App`] is built from: the shared network
/// settings, the only view a module takes.
#[cfg(network)]
#[derive(Default)]
struct AppConfig(Arc<NetView>);

/// The configuration an [`App`] is built from: none, no module taking a
/// view.
#[cfg(not(network))]
type AppConfig = ();

#[cfg(network)]
impl AsRef<Arc<NetView>> for AppConfig {
    fn as_ref(&self) -> &Arc<NetView> {
        &self.0
    }
}

impl App<'static> {
    /// The catalogue over `view`, lending the terminal to a secret command
    /// so that it can prompt.
    #[cfg(network)]
    pub fn open(view: NetView) -> Self {
        Self::build(&AppConfig(Arc::new(view)))
    }

    /// The catalogue of what reaches no network, lending the terminal to a
    /// secret command so that it can prompt.
    pub fn local() -> Self {
        Self::build(&AppConfig::default())
    }

    /// The catalogue over `config`, the terminal lent, its read buffers
    /// growing to [`READ_LIMIT`].
    fn build(config: &AppConfig) -> Self {
        let mut app = Self::new(config);
        app.modules.process.terminal = true;
        app.buffers = ReadBuffers::new(BUFFER_SIZE, READ_LIMIT);
        app
    }
}

/// The filesystem module: io-mbox's lock host when mbox is built, which
/// answers the filesystem group too, io-fs-std's otherwise.
pub mod fs {
    #[cfg(not(feature = "mbox"))]
    pub use io_fs_std::{Module, Slot};
    #[cfg(feature = "mbox")]
    pub use io_mbox::lock::host::{Module, Slot};
}
