//! # mbox client
//!
//! The client every mbox-specific subcommand receives: Himalaya's
//! [`App`], whose filesystem module is io-mbox's lock host, and the
//! [`MboxSession`] of the configured store its commands run with, plus the
//! index sync both the subcommands and the unified adapter go through.
//!
//! The dispatch layer builds it up front and hands it down, the merged
//! [`Account`] riding along as a sibling argument.

use std::{
    env,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, anyhow, bail};
use io_mbox::{
    client::{MboxRun, MboxSession, error::MboxClientError},
    format::MboxFormat,
    from_line::MboxFromLine,
    index::sync::{MboxIndexSyncOptions, MboxIndexSyncOutcome},
    lock::MboxLockOptions,
    path::{MboxFsPath, MboxPath},
    pim::MboxPimBackend,
    store::{INBOX, SBD},
};
use pimalaya_cli::error::CodedError;

use crate::{
    account::context::Account,
    app::App,
    config::{
        AccountConfig, Config,
        mbox::{MboxConfig, MboxFormatConfig},
    },
    error::{ErrorCode, mailbox_not_found},
    mbox::cache::MboxCache,
};

/// How many bytes of a file tell whether it opens an mbox.
const HEAD_LEN: usize = 1024;

impl From<MboxFormatConfig> for MboxFormat {
    fn from(format: MboxFormatConfig) -> Self {
        match format {
            MboxFormatConfig::Mboxo => Self::MboxO,
            MboxFormatConfig::Mboxrd => Self::MboxRd,
            MboxFormatConfig::Mboxcl => Self::MboxCl,
            MboxFormatConfig::Mboxcl2 => Self::MboxCl2,
        }
    }
}

/// An mbox client rooted at the configured directory.
pub struct MboxClient {
    /// The catalogue the commands run on.
    pub app: App<'static>,
    /// The store and the options of its operations.
    pub session: MboxSession,
    /// Where the per-file caches live, `None` when the platform has no
    /// cache directory.
    pub cache_dir: Option<PathBuf>,
}

impl MboxClient {
    /// Builds a client rooted at the configured directory, with the
    /// session [`mbox_session`] gives.
    pub fn new(config: MboxConfig) -> Self {
        let session = mbox_session(config);
        let app = App::local();
        let cache_dir = dirs::cache_dir().map(|dir| dir.join("himalaya").join("mbox"));

        Self {
            app,
            session,
            cache_dir,
        }
    }

    /// The store as io-mbox's backend of the PIM contract, an absolute path
    /// taken as [`Self::resolve_mbox`] takes it.
    pub fn pim(&self) -> MboxPimBackend {
        let (session, absolute) = (self.session.clone(), !crate::mcp::paths_closed());
        MboxPimBackend { session, absolute }
    }

    /// Resolves a mailbox argument to its file.
    ///
    /// An absolute path opens as is, as `mail -f` does, but not under MCP,
    /// where no tool reaches outside `mbox.root`. `INBOX` is the spool,
    /// `mailbox-not-found` naming `mbox.inbox` when it is none.
    pub fn resolve_mbox(&self, mailbox: &str) -> Result<MboxFsPath> {
        let path = Path::new(mailbox);
        if path.is_absolute() {
            if crate::mcp::paths_closed() {
                bail!(
                    "Invalid mailbox `{mailbox}`: a tool takes a mailbox of `mbox.root` by name, not a path"
                );
            }
            return Ok(MboxFsPath::from(path));
        }

        let resolved = self.resolve_name(mailbox)?;
        if mailbox.eq_ignore_ascii_case(INBOX) {
            match &self.session.store.inbox {
                Some(spool) if Path::new(spool.as_str()).is_dir() => {
                    bail!("Mbox spool `{spool}` is a directory: set `mbox.inbox` to the spool file")
                }
                None if !Path::new(resolved.as_str()).exists() => {
                    return Err(mailbox_not_found(format!(
                        "No `mbox.inbox` spool is set, so there is no `{mailbox}`: pass another mailbox, or set `mbox.inbox`"
                    )));
                }
                _ => {}
            }
        }

        Ok(resolved)
    }

    /// Resolves a name through the store, which refuses one that is empty
    /// or holds a NUL, a `.` or `..` level, or a `.lock` or `.msf` one.
    pub fn resolve_name(&self, name: &str) -> Result<MboxFsPath> {
        let path = self.session.store.resolve(&MboxPath::from(name));
        path.ok_or_else(|| MboxClientError::InvalidName(name.to_string()).into())
    }

    /// Resolves a mailbox argument to the mbox file a message command
    /// reads or writes, see [`Self::resolve_mbox`].
    ///
    /// A missing file is `mailbox-not-found`; a directory or a file not
    /// opening on `From_` is refused before any lock; an unreadable file
    /// goes through, for the command to name the error.
    pub fn open_mbox(&self, mailbox: &str) -> Result<MboxFsPath> {
        let path = self.resolve_mbox(mailbox)?;

        match fs::metadata(path.as_str()) {
            Ok(meta) if meta.is_dir() => {
                bail!("Cannot open `{mailbox}`: it is a directory holding mailboxes, not an mbox")
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(mailbox_not_found(format!(
                    "Mbox mailbox `{mailbox}` not found"
                )));
            }
            Err(_) => return Ok(path),
        }

        let mut head = Vec::with_capacity(HEAD_LEN);
        if let Ok(file) = File::open(path.as_str())
            && file.take(HEAD_LEN as u64).read_to_end(&mut head).is_ok()
            && !MboxFromLine::opens_mbox(&head)
        {
            bail!(
                "Cannot open `{mailbox}`: {path} is not an mbox, it does not open on a From_ line"
            );
        }

        Ok(path)
    }

    /// Fails when the root is no directory, so a mistyped `mbox.root` does
    /// not list as an empty store.
    pub fn check_root(&self) -> Result<()> {
        let root = self.session.store.root.as_str();
        if !Path::new(root).is_dir() {
            bail!("Mbox root `{root}` does not exist or is not a directory");
        }
        Ok(())
    }

    /// Loads the cache of the mbox at `path` and brings its index up to
    /// date, saving it back when the sync changed anything.
    ///
    /// `rebuild` ignores the cached index, for a read that found it stale.
    pub fn sync(&mut self, path: &MboxFsPath, rebuild: bool) -> Result<MboxCache> {
        let mut cache = MboxCache::load(self.cache_dir.as_deref(), path);
        let index = if rebuild { None } else { cache.index.take() };

        let opts = MboxIndexSyncOptions {
            scanner: self.session.scanner.clone(),
            chunk_size: self.session.chunk_size,
        };
        let output = self.app.mbox_index_sync(path, index, &opts);
        let output = output.map_err(mbox_error)?;
        cache.index = Some(output.index);

        if output.outcome != MboxIndexSyncOutcome::Reused {
            cache.save(self.cache_dir.as_deref(), path);
        }

        Ok(cache)
    }
}

/// Opens the mbox client of an already-resolved account, returning it
/// beside the merged [`Account`].
///
/// Bails when the account declares no `[mbox]` block.
pub fn build_mbox_client(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, MboxClient)> {
    let mbox_config = account_config
        .mbox
        .take()
        .ok_or_else(|| anyhow!("Mbox config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    Ok((account, MboxClient::new(mbox_config)))
}

/// The session of the store rooted at the configured directory, with the
/// configured spool, format and locks.
///
/// A rewrite's temporary file goes beside the mbox, or in the system's
/// directory where that cannot be written to: without the fallback a
/// spool the user cannot write beside could not be rewritten at all.
pub fn mbox_session(config: MboxConfig) -> MboxSession {
    let mut session = MboxSession::new(config.root.as_path());
    session.store.inbox = config.inbox.as_deref().map(Into::into);
    session.store.thunderbird = config.thunderbird;
    session.format = config.format.into();
    session.scanner.content_length = session.format.has_content_length();
    session.lock = MboxLockOptions {
        skip_dotlock: !config.lock.dotlock,
        skip_fcntl: !config.lock.fcntl,
        timeout_secs: config.lock.timeout,
        stale_secs: None,
    };
    session.temp_fallback_dir = Some(MboxFsPath::from(env::temp_dir()));
    session
}

/// The wall clock a write takes, the time since the Unix epoch.
pub fn now() -> Duration {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default()
}

/// An io-mbox failure, `store-busy` when a lock or a rewrite of another
/// program is worth a retry.
///
/// A dotlock the user may not create names the key that skips it.
pub fn mbox_error(err: MboxClientError) -> anyhow::Error {
    if err.lock_busy().is_some() {
        return CodedError::new(
            ErrorCode::StoreBusy,
            format!("{err}; retry once it is released"),
        )
        .into();
    }

    if err.mbox_replaced().is_some() {
        return CodedError::new(ErrorCode::StoreBusy, format!("{err}; retry")).into();
    }

    if err.mbox_changing().is_some() {
        return CodedError::new(ErrorCode::StoreBusy, err.to_string()).into();
    }

    if let Some(path) = err.dotlock_denied() {
        return anyhow!(
            "Cannot create dotlock {path}: permission denied; set `mbox.lock.dotlock = false` to rely on fcntl locks alone"
        );
    }

    err.into()
}

/// Suffixes of the side files of other tools, which a listing hides.
const SIDE_FILE_SUFFIXES: [&str; 3] = [".lock", ".lck", ".msf"];

/// Rejects an mbox name empty, absolute or with a `..`, which would escape
/// the root, or one a listing hides.
///
/// Hidden is a level starting with `.`, ending in a dotlock or Thunderbird
/// summary suffix, or in `.sbd` when `thunderbird`.
pub fn validate_mbox_name(name: &str, thunderbird: bool) -> Result<()> {
    let path = Path::new(name);

    if name.is_empty() {
        bail!("Mbox name must not be empty");
    }

    if path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!("Invalid mbox name `{name}`: it must be relative and must not contain `..`");
    }

    for level in name.split('/') {
        if thunderbird && level.ends_with(SBD) {
            bail!(
                "Invalid mbox name `{name}`: `{level}` ends in `{SBD}`, the folder suffix of the Thunderbird layout, which holds the children of a mailbox"
            );
        }

        let side = SIDE_FILE_SUFFIXES
            .iter()
            .any(|suffix| level.ends_with(suffix));
        if level.starts_with('.') || side {
            bail!(
                "Invalid mbox name `{name}`: `{level}` names a hidden file or the side file of another tool, which no listing shows"
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use io_mbox::index::sync::MboxIndexSyncError;

    use super::*;
    use crate::config::mbox::MboxLockConfig;

    fn config() -> MboxConfig {
        MboxConfig {
            root: PathBuf::from("/mail"),
            inbox: Some(PathBuf::from("/var/mail/me")),
            format: MboxFormatConfig::Mboxcl2,
            thunderbird: true,
            lock: MboxLockConfig {
                dotlock: false,
                fcntl: true,
                timeout: Some(3),
            },
        }
    }

    #[test]
    fn the_config_reaches_io_mbox() {
        let client = MboxClient::new(config());

        assert_eq!(client.session.format, MboxFormat::MboxCl2);
        assert!(client.session.scanner.content_length);
        assert!(client.session.store.thunderbird);
        assert!(client.session.lock.skip_dotlock && !client.session.lock.skip_fcntl);
        assert_eq!(client.session.lock.timeout_secs, Some(3));
    }

    #[test]
    fn mailboxes_resolve_by_name_or_path() {
        let client = MboxClient::new(config());

        assert_eq!(
            client.resolve_mbox("inbox").unwrap().as_str(),
            "/var/mail/me"
        );
        assert_eq!(
            client.resolve_mbox("a/b").unwrap().as_str(),
            "/mail/a.sbd/b"
        );
        assert_eq!(
            client.resolve_mbox("/tmp/x.mbox").unwrap().as_str(),
            "/tmp/x.mbox"
        );
    }

    #[test]
    fn inbox_without_a_spool_names_the_key() {
        let root = tempfile::tempdir().unwrap();
        let client = MboxClient::new(MboxConfig {
            root: root.path().to_path_buf(),
            inbox: None,
            ..config()
        });

        let err = client.resolve_mbox("INBOX").unwrap_err().to_string();
        assert!(err.contains("`mbox.inbox`"), "{err}");

        std::fs::write(root.path().join("inbox"), b"").unwrap();
        let path = client.resolve_mbox("inbox").unwrap();
        assert_eq!(Path::new(path.as_str()), root.path().join("inbox"));
    }

    #[test]
    fn a_spool_directory_names_the_key() {
        let root = tempfile::tempdir().unwrap();
        let client = MboxClient::new(MboxConfig {
            root: root.path().to_path_buf(),
            inbox: Some(root.path().to_path_buf()),
            ..config()
        });

        let err = client.resolve_mbox("INBOX").unwrap_err().to_string();
        assert!(err.contains("is a directory"), "{err}");
    }

    #[test]
    fn a_busy_lock_is_coded_and_a_denied_dotlock_names_the_key() {
        use io_mbox::{entry::append::MboxEntryAppendError, lock::acquire::MboxLockAcquireError};

        let busy = MboxLockAcquireError::DotlockBusy(MboxFsPath::new("/m/a.lock"));
        let err = mbox_error(MboxClientError::EntryAppend(MboxEntryAppendError::Lock(
            busy,
        )));
        let err = err.context("Add message");
        assert_eq!(
            pimalaya_cli::error::code_of::<ErrorCode>(&err),
            Some(ErrorCode::StoreBusy)
        );

        let denied = MboxLockAcquireError::DotlockDenied(MboxFsPath::new("/m/a.lock"));
        let err = mbox_error(MboxClientError::EntryAppend(MboxEntryAppendError::Lock(
            denied,
        )));
        assert!(
            err.to_string().contains("mbox.lock.dotlock = false"),
            "{err}"
        );
    }

    /// A write finding its mbox replaced while locked, and a sync finding it
    /// rewritten on every pass, are worth a retry, so coded `store-busy`.
    #[test]
    fn a_replaced_or_changing_mbox_is_coded_busy() {
        use io_mbox::entry::{
            append::MboxEntryAppendError, r#move::MboxEntryMoveError, update::MboxEntryUpdateError,
        };

        let path = MboxFsPath::new("/m/a");
        let errs = [
            MboxClientError::EntryAppend(MboxEntryAppendError::Replaced(path.clone())),
            MboxClientError::EntryMove(MboxEntryMoveError::Update(MboxEntryUpdateError::Replaced(
                path.clone(),
            ))),
            MboxClientError::IndexSync(MboxIndexSyncError::Changing(path.clone())),
            MboxClientError::EntryUpdate(MboxEntryUpdateError::Sync(MboxIndexSyncError::Changing(
                path,
            ))),
        ];

        for err in errs {
            let err = mbox_error(err);
            let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
            assert_eq!(code, Some(ErrorCode::StoreBusy), "{err}");
            assert!(err.to_string().contains("retry"), "{err}");
        }
    }

    #[test]
    fn names_stay_under_the_root() {
        assert!(validate_mbox_name("archive", false).is_ok());
        assert!(validate_mbox_name("lists/rust", false).is_ok());
        assert!(validate_mbox_name("", false).is_err());
        assert!(validate_mbox_name("/etc/passwd", false).is_err());
        assert!(validate_mbox_name("a/../../b", false).is_err());
    }

    #[test]
    fn names_a_listing_hides_are_refused() {
        for name in [".hidden", "a/.b", "Y.msf", "Z.lock", "Z.lck"] {
            assert!(validate_mbox_name(name, false).is_err(), "{name}");
        }
        assert!(validate_mbox_name("X.sbd", false).is_ok());
        let err = validate_mbox_name("X.sbd", true).unwrap_err().to_string();
        assert!(
            err.contains("folder suffix of the Thunderbird layout"),
            "{err}"
        );
        assert!(validate_mbox_name("a.sbd/b", true).is_err());
        assert!(validate_mbox_name("a/b", true).is_ok());
    }
}
