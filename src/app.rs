//! # App
//!
//! Himalaya's catalogue: the std host of each domain every protocol runs
//! its coroutines on, and the filesystem module io-mbox's lock host
//! replaces when mbox is built.
//!
//! The net module comes with a network backend, the random one with IMAP,
//! SMTP or ManageSieve, which alone ask it, the search one with Maildir or
//! mbox, whose envelope search asks it whether each message is a hit.
//!
//! An [`App`] is built from the `NetView` of the backends it connects (see
//! `crate::net`), which it shares: a client owns one, its sessions being
//! handles into it. What reaches no network (the configuration loader, the
//! secret commands, the local stores) runs on [`App::local`].
//!
//! A send on the App of a storage adds its SMTP profile then
//! (`NetHostStd::profile_add`), so the `smtp` proxy's password command runs
//! at the send, never when the storage opens.

#[cfg(network)]
use std::sync::Arc;

use io_free::app;
#[cfg(network)]
use io_net_std::view::NetView;

app! {
    #[cfg(network)]
    net: crate::app::net;
    env: io_env_std;
    fs: crate::app::fs;
    process: io_process_std;
    #[cfg(any(feature = "imap", feature = "smtp", feature = "sieve"))]
    random: io_random_std;
    #[cfg(any(feature = "maildir", feature = "mbox"))]
    search: crate::app::search;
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

/// The net module: io-net-std's.
#[cfg(network)]
pub use io_net_std as net;

/// The search module: tells the Maildir and mbox bindings whether a raw
/// message is a hit of the query of the envelope search running.
///
/// The query is set on the `App`'s module before the run.
#[cfg(any(feature = "maildir", feature = "mbox"))]
pub mod search {
    use std::sync::Arc;

    use io_free::{
        app::{self, Serve},
        buffer::HostBuffers,
        pump::Answer,
        vocab::Yields,
    };
    use io_pim::mail::search::{PimSearchMatch, PimSearchMatchParams};

    use crate::unified::email::search::query::SearchEmailsQuery;

    /// Answers [`PimSearchMatch`] with io-pimdir's evaluator of the query,
    /// every message a hit without one.
    #[derive(Default)]
    pub struct SearchHost {
        /// The query of the envelope search running.
        pub query: Option<Arc<SearchEmailsQuery>>,
    }

    /// Built from nothing, holding no query.
    impl app::Module<'_> for SearchHost {
        type Vocab = PimSearchMatch;
        type View = ();

        fn new((): ()) -> Self {
            Self::default()
        }
    }

    /// Serves [`PimSearchMatch`] with [`SearchEmailsQuery::matches`].
    impl<V: Yields<PimSearchMatch>> Serve<PimSearchMatch, V> for SearchHost {
        fn serve<B: HostBuffers>(&mut self, ask: PimSearchMatchParams, answer: Answer<'_, V, B>) {
            let query = self.query.as_deref();
            let hit = query.is_none_or(|query| query.matches(&ask.raw, &ask.flags));
            answer.reply(V::reply(hit));
        }
    }

    /// The module `app!` reads.
    pub type Module<'a> = SearchHost;

    /// Its slot.
    pub type Slot = PimSearchMatch;
}

/// The filesystem module: io-mbox's lock host when mbox is built, which
/// answers the filesystem group too, io-fs-std's otherwise.
pub mod fs {
    #[cfg(not(feature = "mbox"))]
    pub use io_fs_std::{Module, Slot};
    #[cfg(feature = "mbox")]
    pub use io_mbox::lock::host::{Module, Slot};
}
