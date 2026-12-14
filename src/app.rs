//! # App
//!
//! Himalaya's catalogue: the std host of each domain every protocol runs
//! its coroutines on, and the filesystem module io-mbox's lock host
//! replaces when mbox is built.
//!
//! The net module comes with a network backend, the random one with IMAP,
//! SMTP or ManageSieve, which alone ask it.
//!
//! An [`App`] is built from the `NetView` of the backends it connects (see
//! `crate::net`), which it shares: a client owns one, its sessions being
//! handles into it. What reaches no network (the configuration loader, the
//! secret commands, the local stores) runs on [`App::local`].
//!
//! A send on the App of an IMAP session adds its SMTP profile then
//! (`NetHostStd::profile_add`), so the `smtp` proxy's password command runs
//! at the send, never when the session opens.

#[cfg(network)]
use std::sync::Arc;

#[cfg(network)]
use io_net_std::view::NetView;

#[cfg(any(feature = "imap", feature = "smtp", feature = "sieve"))]
io_free::app! {
    net: crate::app::net;
    env: io_env_std;
    fs: crate::app::fs;
    process: io_process_std;
    random: io_random_std;
    time: io_time_std;
}

#[cfg(all(
    network,
    not(any(feature = "imap", feature = "smtp", feature = "sieve"))
))]
io_free::app! {
    net: crate::app::net;
    env: io_env_std;
    fs: crate::app::fs;
    process: io_process_std;
    time: io_time_std;
}

#[cfg(not(network))]
io_free::app! {
    env: io_env_std;
    fs: crate::app::fs;
    process: io_process_std;
    time: io_time_std;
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

    /// The catalogue over `config`, the terminal lent.
    fn build(config: &AppConfig) -> Self {
        let mut app = Self::new(config);
        app.modules.process.terminal = true;
        app
    }
}

/// The net module: io-net-std's, a script beside it in the tests.
#[cfg(all(network, not(test)))]
pub use io_net_std as net;

/// The net module: io-net-std's, a script beside it in the tests.
#[cfg(all(network, test))]
pub use crate::http_script as net;

/// The filesystem module: io-mbox's lock host when mbox is built, which
/// answers the filesystem group too, io-fs-std's otherwise.
pub mod fs {
    #[cfg(not(feature = "mbox"))]
    pub use io_fs_std::{Module, Slot};
    #[cfg(feature = "mbox")]
    pub use io_mbox::lock::host::{Module, Slot};
}
