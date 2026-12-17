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
//! The secret module comes with a network backend: a binding asks it for
//! a secret when its session opens.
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
    #[cfg(network)]
    secret: crate::app::secret;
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

/// The secret module: answers a binding asking for a secret of the account
/// and telling of one a server refused.
///
/// The account's secrets are set on the `App`'s module when its bindings
/// are configured, each under the key the binding names it by.
#[cfg(network)]
pub mod secret {
    use io_free::{
        app::{self, Serve},
        buffer::HostBuffers,
        pump::Answer,
        run::Run,
        vocab::Yields,
    };
    use io_pim::{
        error::{PimError, PimErrorCode},
        secret::{
            PimSecretForget, PimSecretGet, PimSecretIo, PimSecretKey, PimSecretSlot,
            PimSecretVocab, PimSecretYield,
        },
    };
    use pimalaya_config::secret::{Secret, SecretResolver};
    use secrecy::SecretString;

    use crate::app::App;

    /// The secrets of an account, by key, and the values of the commands
    /// run, which its backends share.
    #[derive(Default)]
    pub struct SecretHost {
        /// The secrets, each at the index its key holds.
        pub secrets: Vec<Secret>,
        /// The values of the commands run.
        pub resolver: SecretResolver,
    }

    impl SecretHost {
        /// The key a binding names `secret` by.
        pub fn key(&mut self, secret: Secret) -> PimSecretKey {
            let key = PimSecretKey(self.secrets.len() as u32);
            self.secrets.push(secret);
            key
        }

        /// The value of the secret of `key`: a command run on a catalogue
        /// of its own, unless the resolver keeps its value.
        fn get(&mut self, key: PimSecretKey) -> Result<SecretString, PimError> {
            let Some(secret) = self.secrets.get(key.0 as usize) else {
                let text = format!("No secret of key {}", key.0);
                return Err(PimError::new(PimErrorCode::Secret, text));
            };

            let resolver = &mut self.resolver;
            let resolved = App::local().run(|io| resolver.resolve(io, secret));
            resolved.map_err(|err| PimError::new(PimErrorCode::Secret, err))
        }
    }

    /// Built from nothing, holding no secret.
    impl app::Module<'_> for SecretHost {
        type Vocab = PimSecretVocab;
        type View = ();

        fn new((): ()) -> Self {
            Self::default()
        }
    }

    /// Serves [`PimSecretGet`] with the resolver, and [`PimSecretForget`]
    /// by dropping the value it keeps.
    impl<V: PimSecretIo> Serve<PimSecretVocab, V> for SecretHost {
        fn serve<B: HostBuffers>(&mut self, ask: PimSecretYield, answer: Answer<'_, V, B>) {
            match ask {
                PimSecretYield::Get(key) => {
                    let reply = self.get(key);
                    answer.reply(<V as Yields<PimSecretGet>>::reply(reply));
                }
                PimSecretYield::Forget(key) => {
                    if let Some(secret) = self.secrets.get(key.0 as usize) {
                        self.resolver.forget(secret);
                    }
                    answer.reply(<V as Yields<PimSecretForget>>::reply(()));
                }
            }
        }
    }

    /// The module `app!` reads.
    pub type Module<'a> = SecretHost;

    /// Its slot.
    pub type Slot = PimSecretSlot;

    #[cfg(test)]
    mod tests {
        use std::fs;

        use io_free::run::Run;
        use io_pim::{
            error::Result,
            secret::{PimSecretForget, PimSecretGet, PimSecretKey},
        };
        use pimalaya_config::{command::CommandConfig, secret::Secret};
        use secrecy::{ExposeSecret, SecretString};

        use super::SecretHost;
        use crate::app::App;

        /// The value the App answers for `key`, asked as a binding asks it.
        fn get(app: &mut App<'static>, key: PimSecretKey) -> Result<SecretString> {
            app.run(|io| io.r#yield::<PimSecretGet, _, _>(key, |value| value))
        }

        /// A command runs once for every key naming it, again once a
        /// server refused it; a literal runs nothing.
        #[test]
        fn a_command_runs_once_until_forgotten() {
            let dir = tempfile::tempdir().unwrap();
            let runs = dir.path().join("runs");
            let line = format!("echo run >> '{}'; echo FAKE4242", runs.display());
            let command = Secret::Command(CommandConfig::Shell(line));

            let mut host = SecretHost::default();
            let (imap, smtp) = (host.key(command.clone()), host.key(command));
            let raw = host.key(Secret::Raw(SecretString::from("raw")));
            let mut app = App::local();
            app.modules.secret = host;

            for (key, value) in [(imap, "FAKE4242"), (smtp, "FAKE4242"), (raw, "raw")] {
                assert_eq!(get(&mut app, key).unwrap().expose_secret(), value);
            }
            assert_eq!(fs::read_to_string(&runs).unwrap().lines().count(), 1);

            app.run(|io| io.r#yield::<PimSecretForget, _, _>(smtp, |()| ()));
            assert_eq!(get(&mut app, imap).unwrap().expose_secret(), "FAKE4242");
            assert_eq!(get(&mut app, raw).unwrap().expose_secret(), "raw");
            assert_eq!(fs::read_to_string(&runs).unwrap().lines().count(), 2);
        }

        /// A failed command is a secret error naming the command, and a key
        /// the host never gave one.
        #[test]
        fn a_failed_command_and_an_unknown_key_are_secret_errors() {
            let mut host = SecretHost::default();
            let failing = host.key(Secret::Command(CommandConfig::Shell("exit 3".into())));
            let mut app = App::local();
            app.modules.secret = host;

            for key in [failing, PimSecretKey(7)] {
                let err = get(&mut app, key).unwrap_err();
                assert_eq!("secret", err.code.name());
            }
            let err = get(&mut app, failing).unwrap_err();
            assert!(
                err.text.starts_with("Secret command error: "),
                "{}",
                err.text
            );
        }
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
