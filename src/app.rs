//! # App
//!
//! Himalaya's catalogue: the io-free-hosts modules every protocol runs
//! its coroutines on, io-imap's tag module when IMAP is built, and the
//! filesystem module io-mbox's lock host replaces when mbox is built.
//!
//! An [`App`] is built from the [`NetView`] of the backends it connects
//! (see [`crate::net`]), which it shares: a client owns one, its sessions
//! being handles into it.
//!
//! A send on the App of an IMAP session adds its SMTP profile then
//! (`NetHostStd::profile_add`), so the `smtp` proxy's password command runs
//! at the send, never when the session opens.

use std::sync::Arc;

use io_free_hosts::net::view::NetView;

#[cfg(feature = "imap")]
io_free::app! {
    net: crate::app::net;
    env: io_free_hosts::env::std;
    fs: crate::app::fs;
    process: io_free_hosts::process::std;
    random: io_free_hosts::random;
    time: io_free_hosts::time::std;
    tag: io_imap::tag;
}

#[cfg(not(feature = "imap"))]
io_free::app! {
    net: crate::app::net;
    env: io_free_hosts::env::std;
    fs: crate::app::fs;
    process: io_free_hosts::process::std;
    random: io_free_hosts::random;
    time: io_free_hosts::time::std;
}

/// The configuration an [`App`] is built from: the shared network
/// settings, the only view a module takes.
struct AppConfig(Arc<NetView>);

impl AsRef<Arc<NetView>> for AppConfig {
    fn as_ref(&self) -> &Arc<NetView> {
        &self.0
    }
}

impl App<'static> {
    /// The catalogue over `view`, lending the terminal to a secret command
    /// so that it can prompt.
    pub fn open(view: NetView) -> Self {
        let mut app = Self::new(&AppConfig(Arc::new(view)));
        app.modules.process.terminal = true;
        app
    }
}

/// The net module: io-free-hosts' own, a script beside it in the tests.
#[cfg(not(test))]
pub use io_free_hosts::net::std as net;

/// The net module: io-free-hosts' own, a script beside it in the tests.
#[cfg(test)]
pub use crate::http_script as net;

/// The filesystem module: io-mbox's lock host when mbox is built, which
/// answers the filesystem group too, io-free-hosts' own otherwise.
pub mod fs {
    #[cfg(not(feature = "mbox"))]
    pub use io_free_hosts::fs::std::{Module, Slot};
    #[cfg(feature = "mbox")]
    pub use io_mbox::lock::host::{Module, Slot};
}
