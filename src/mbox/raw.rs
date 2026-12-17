//! # mbox raw
//!
//! [`MboxRaw`], what every mbox-specific subcommand works on: the store of
//! io-mbox's binding, the one the unified commands open, and the writes
//! the subcommands share, over io-mbox's commands.
//!
//! A message is addressed by its io-mbox content id, which no flag write
//! changes. Each write first syncs the file's index through the raw
//! commands' [`MboxCache`], as v3 did.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, anyhow, bail};
use io_free::run::Run;
use io_mbox::{
    client::{MboxRun, error::MboxClientError},
    entry::{
        MboxEntry,
        append::{MboxEntryAppendItem, MboxEntryAppendOptions},
        copy::MboxEntryCopyOptions,
        get::MboxEntryGetError,
        r#move::MboxEntryMoveOptions,
        update::{MboxEntryUpdateEdit, MboxEntryUpdateError, MboxEntryUpdateOptions},
    },
    flag::MboxFlags,
    index::{
        MboxIndex,
        sync::{MboxIndexSyncOptions, MboxIndexSyncOutcome},
    },
    path::MboxFsPath,
    pim::MboxPimBackend,
};
use pimalaya_cli::error::CodedError;

use crate::{
    app::App,
    error::{ErrorCode, message_not_found},
    mbox::cache::MboxCache,
    pim::report,
};

/// The edits a write makes, by entry id.
type UpdatePlan = BTreeMap<String, MboxEntryUpdateEdit>;

/// The mbox store a subcommand works on: the binding's, the App its
/// operations run on, and where the index caches live.
pub struct MboxRaw<'a> {
    /// The catalogue the operations run on.
    pub app: &'a mut App<'static>,
    /// The store and the options of its operations.
    pub pim: &'a mut MboxPimBackend,
    /// Where the per-file caches live, `None` when the platform has no
    /// cache directory.
    pub cache_dir: Option<PathBuf>,
}

impl MboxRaw<'_> {
    /// The mbox file a message command reads or writes, checked as the
    /// binding checks it.
    pub fn open(&mut self, mailbox: &str) -> Result<MboxFsPath> {
        let pim = &*self.pim;
        self.app.run(|io| pim.open(io, mailbox)).map_err(report)
    }

    /// Fails when the root is no directory, so a mistyped `mbox.root` does
    /// not list as an empty store.
    pub fn check_root(&self) -> Result<()> {
        let root = self.pim.session.store.root.as_str();
        if !Path::new(root).is_dir() {
            bail!("Mbox root `{root}` does not exist or is not a directory");
        }
        Ok(())
    }

    /// Loads the cache of the mbox at `path` and brings its index up to
    /// date, saving it back when the sync changed anything.
    ///
    /// `rebuild` ignores the cached index, for a write that found it stale.
    fn sync(&mut self, path: &MboxFsPath, rebuild: bool) -> Result<MboxCache> {
        let mut cache = MboxCache::load(self.cache_dir.as_deref(), path);
        let index = if rebuild { None } else { cache.index.take() };

        let session = &self.pim.session;
        let opts = MboxIndexSyncOptions {
            scanner: session.scanner.clone(),
            chunk_size: session.chunk_size,
        };
        let output = self.app.mbox_index_sync(path, index, &opts);
        let output = output.map_err(mbox_error)?;
        cache.index = Some(output.index);

        if output.outcome != MboxIndexSyncOutcome::Reused {
            cache.save(self.cache_dir.as_deref(), path);
        }

        Ok(cache)
    }

    /// Syncs the index of `path`, returning it beside the rest of the
    /// cache.
    fn index(&mut self, path: &MboxFsPath, rebuild: bool) -> Result<(MboxIndex, MboxCache)> {
        let mut cache = self.sync(path, rebuild)?;
        let index = cache.index.take().unwrap_or_default();
        Ok((index, cache))
    }

    /// Rewrites the flags of `ids` through `edit` in one locked rewrite; an
    /// unknown id fails the whole set before any write.
    pub fn edit_flags(
        &mut self,
        path: &MboxFsPath,
        ids: &[&str],
        edit: impl Fn(&MboxFlags) -> MboxFlags,
    ) -> Result<()> {
        self.update(path, |index| {
            require_all(index, ids, path)?;
            let edits = ids.iter().filter_map(|id| index.get(id)).map(|entry| {
                let flags = MboxEntryUpdateEdit::Flags(edit(&entry.flags));
                (entry.id.clone(), flags)
            });
            Ok(edits.collect())
        })
    }

    /// Appends `raw` to the mbox at `path` with `flags` under lock,
    /// returning its id.
    pub fn append(&mut self, path: &MboxFsPath, flags: MboxFlags, raw: Vec<u8>) -> Result<String> {
        let session = &self.pim.session;
        let item = MboxEntryAppendItem {
            contents: raw,
            flags,
            ..Default::default()
        };
        let opts = MboxEntryAppendOptions {
            format: session.format,
            lock: session.lock.clone(),
            scanner: session.scanner.clone(),
        };
        let appended = self.app.mbox_entry_append(path, &[item], &opts, now());
        let appended = appended.map_err(mbox_error)?;
        let id = self.appended_ids(path, &appended)?.into_iter().next();
        id.ok_or_else(|| anyhow!("Cannot find the message appended to {path}"))
    }

    /// The ids the synced index of `path` gives the messages `appended` to
    /// it, an append knowing the content id, not the copies before it.
    fn appended_ids(&mut self, path: &MboxFsPath, appended: &[MboxEntry]) -> Result<Vec<String>> {
        let (index, _) = self.index(path, false)?;
        let id = |appended: &MboxEntry| {
            let entry = index.entries.iter().find(|e| e.offset == appended.offset);
            let entry = entry.map(|entry| entry.id.clone());
            entry.ok_or_else(|| anyhow!("Cannot find the message appended to {path}"))
        };
        appended.iter().map(id).collect()
    }

    /// Appends `ids` of `from` to `to`, returning the ids of the copies in
    /// `to`, each message found once, none found writing nothing.
    pub fn copy_ids(&mut self, from: &str, to: &str, ids: &[&str]) -> Result<Vec<String>> {
        let source = self.open(from)?;
        let target = self.open(to)?;
        let (index, _) = self.index(&source, false)?;
        let entries = found(&index, ids);
        if entries.is_empty() {
            return Ok(Vec::new());
        }

        let session = &self.pim.session;
        let opts = MboxEntryCopyOptions {
            format: session.format,
            lock: session.lock.clone(),
            scanner: session.scanner.clone(),
            chunk_size: session.chunk_size,
        };
        let copied = self
            .app
            .mbox_entry_copy(&source, &target, &entries, &opts, now());
        let copied = copied.map_err(mbox_error)?;
        self.appended_ids(&target, &copied)
    }

    /// Copies then removes `ids` of `from` into `to`, returning the ids of
    /// the messages in `to`, each found once, none found writing nothing.
    ///
    /// A move onto `from` itself changes nothing, where io-mbox would
    /// append the copy then drop the original, moving it to the file's end.
    pub fn move_ids(&mut self, from: &str, to: &str, ids: &[&str]) -> Result<Vec<String>> {
        let source = self.open(from)?;
        let target = self.open(to)?;
        let (index, mut cache) = self.index(&source, false)?;
        let entries = found(&index, ids);
        if entries.is_empty() {
            return Ok(Vec::new());
        }

        if same_mbox(&source, &target) {
            return Ok(entries.into_iter().map(|entry| entry.id).collect());
        }

        let session = &self.pim.session;
        let opts = MboxEntryMoveOptions {
            format: session.format,
            lock: session.lock.clone(),
            scanner: session.scanner.clone(),
            chunk_size: session.chunk_size,
            temp_dir: session.temp_dir.clone(),
            temp_fallback_dir: session.temp_fallback_dir.clone(),
        };
        let index = Some(index);
        let moved = self
            .app
            .mbox_entry_move(&source, &target, &entries, index, &opts, now());
        let output = moved.map_err(mbox_error)?;

        cache.index = Some(output.index);
        cache.save(self.cache_dir.as_deref(), &source);
        self.appended_ids(&target, &output.entries)
    }

    /// Fails unless the mbox at `path` holds every id of `ids`, the raw
    /// commands acting on all of them or none.
    pub fn require_ids(&mut self, path: &MboxFsPath, ids: &[&str]) -> Result<()> {
        let (index, _) = self.index(path, false)?;
        require_all(&index, ids, path)
    }

    /// Applies `plan`'s edits to `path` under lock, caching the new index;
    /// no edit writes nothing.
    ///
    /// An update finding the index stale, another client having rewritten
    /// the file meanwhile, rebuilds it and starts over once.
    fn update(
        &mut self,
        path: &MboxFsPath,
        plan: impl Fn(&MboxIndex) -> Result<UpdatePlan>,
    ) -> Result<()> {
        match self.update_once(path, &plan, false) {
            Err(err) if err.downcast_ref().is_some_and(is_stale) => {
                self.update_once(path, &plan, true)
            }
            result => result,
        }
    }

    /// One pass of [`Self::update`], over the index rebuilt from scratch
    /// when `rebuild`, the file then being scanned whole under the lock.
    fn update_once(
        &mut self,
        path: &MboxFsPath,
        plan: &impl Fn(&MboxIndex) -> Result<UpdatePlan>,
        rebuild: bool,
    ) -> Result<()> {
        let (index, mut cache) = self.index(path, rebuild)?;
        let edits = plan(&index)?;
        if edits.is_empty() {
            return Ok(());
        }

        let session = &self.pim.session;
        let opts = MboxEntryUpdateOptions {
            lock: session.lock.clone(),
            scanner: session.scanner.clone(),
            chunk_size: session.chunk_size,
            temp_dir: session.temp_dir.clone(),
            temp_fallback_dir: session.temp_fallback_dir.clone(),
        };
        let index = (!rebuild).then_some(index);
        let updated = self
            .app
            .mbox_entry_update(path, &edits, index, &opts, now());
        let output = updated.map_err(mbox_error)?;

        cache.index = Some(output.index);
        cache.save(self.cache_dir.as_deref(), path);
        Ok(())
    }
}

/// The wall clock a write takes, the time since the Unix epoch.
fn now() -> Duration {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default()
}

/// An io-mbox failure, `store-busy` when a lock or a rewrite of another
/// program is worth a retry.
///
/// A dotlock the user may not create names the key that skips it.
fn mbox_error(err: MboxClientError) -> anyhow::Error {
    if err.lock_busy().is_some() {
        let text = format!("{err}; retry once it is released");
        return CodedError::new(ErrorCode::StoreBusy, text).into();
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

/// Whether `a` and `b` name one mbox file, however spelled (a name, an
/// absolute path, a link).
fn same_mbox(a: &MboxFsPath, b: &MboxFsPath) -> bool {
    if a == b {
        return true;
    }

    match (fs::canonicalize(a.as_str()), fs::canonicalize(b.as_str())) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Whether a read or an update failed on an entry another client moved.
fn is_stale(err: &MboxClientError) -> bool {
    matches!(
        err,
        MboxClientError::EntryGet(MboxEntryGetError::Stale(_))
            | MboxClientError::EntryUpdate(MboxEntryUpdateError::Stale(_))
    )
}

/// Fails with `message-not-found` unless `index` holds every id of
/// `ids`, naming each unknown one, before any write.
fn require_all(index: &MboxIndex, ids: &[&str], path: &MboxFsPath) -> Result<()> {
    let held = |id: &&str| index.get(id).is_some_and(|entry| !entry.pseudo);
    let mut missing: Vec<&str> = Vec::new();
    for id in ids {
        if !held(id) && !missing.contains(id) {
            missing.push(id);
        }
    }

    if !missing.is_empty() {
        let missing = missing.join("`, `");
        return Err(message_not_found(format!(
            "No message changed: `{missing}` not found in mbox {path}"
        )));
    }

    Ok(())
}

/// The entries of `index` among `ids`, each once, in the order given.
fn found(index: &MboxIndex, ids: &[&str]) -> Vec<MboxEntry> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::with_capacity(ids.len());

    for id in ids {
        if let Some(entry) = index.get(id).filter(|entry| !entry.pseudo)
            && seen.insert(entry.id.as_str())
        {
            found.push(entry.clone());
        }
    }

    found
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use io_free::run::Run;
    use io_mbox::{
        client::error::MboxClientError,
        entry::{
            append::MboxEntryAppendError, r#move::MboxEntryMoveError, update::MboxEntryUpdateError,
        },
        flag::MboxFlags,
        format::MboxFormat,
        index::sync::MboxIndexSyncError,
        lock::acquire::MboxLockAcquireError,
        path::MboxFsPath,
        pim::MboxPimBackend,
    };
    use io_pim::mail::mailbox::PimMailboxCreate;

    use super::{MboxRaw, mbox_error};
    use crate::{
        app::App,
        config::mbox::{MboxConfig, MboxFormatConfig, MboxLockConfig},
        error::ErrorCode,
    };

    const MESSAGE: &[u8] = b"From: a@x.org\nSubject: hi\nMessage-ID: <1@x>\n\nbody\n";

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

    /// Opens `mailbox` of the store `config` describes.
    fn open(config: MboxConfig, mailbox: &str) -> anyhow::Result<MboxFsPath> {
        let raw = &mut MboxRaw {
            app: &mut App::local(),
            pim: &mut MboxPimBackend::from(config),
            cache_dir: None,
        };
        raw.open(mailbox)
    }

    #[test]
    fn the_config_reaches_io_mbox() {
        let session = MboxPimBackend::from(config()).session;

        assert_eq!(session.format, MboxFormat::MboxCl2);
        assert!(session.scanner.content_length);
        assert!(session.store.thunderbird);
        assert!(session.lock.skip_dotlock && !session.lock.skip_fcntl);
        assert_eq!(session.lock.timeout_secs, Some(3));

        let path = session.mbox_resolve("a/b").unwrap();
        assert_eq!(path.as_str(), "/mail/a.sbd/b");
        assert_eq!(
            session.mbox_resolve("inbox").unwrap().as_str(),
            "/var/mail/me"
        );
    }

    #[test]
    fn mailboxes_open_by_name_or_path() {
        let root = tempfile::tempdir().unwrap();
        let config = || MboxConfig {
            root: root.path().join("mail"),
            inbox: None,
            ..config()
        };
        let err = open(config(), "INBOX").unwrap_err().to_string();
        assert!(err.contains("`mbox.inbox`"), "{err}");

        fs::create_dir(root.path().join("mail")).unwrap();
        fs::write(root.path().join("mail/inbox"), b"").unwrap();
        let path = open(config(), "inbox").unwrap();
        assert_eq!(Path::new(path.as_str()), root.path().join("mail/inbox"));

        let elsewhere = root.path().join("x.mbox");
        fs::write(&elsewhere, b"").unwrap();
        let path = open(config(), &elsewhere.to_string_lossy()).unwrap();
        assert_eq!(Path::new(path.as_str()), elsewhere);
    }

    #[test]
    fn a_spool_directory_names_the_key() {
        let root = tempfile::tempdir().unwrap();
        let config = MboxConfig {
            root: root.path().to_path_buf(),
            inbox: Some(root.path().to_path_buf()),
            ..config()
        };

        let err = open(config, "INBOX").unwrap_err().to_string();
        assert!(err.contains("is a directory"), "{err}");
    }

    #[test]
    fn copies_report_the_ids_they_get_in_the_target() {
        let root = tempfile::tempdir().unwrap();
        let mut pim = MboxPimBackend::from(MboxConfig {
            root: root.path().to_path_buf(),
            inbox: None,
            format: MboxFormatConfig::Mboxrd,
            thunderbird: false,
            lock: MboxLockConfig {
                dotlock: false,
                fcntl: true,
                timeout: Some(1),
            },
        });
        let app = &mut App::local();
        for name in ["A", "B"] {
            app.run(|io| pim.mailbox_create(io, name, None)).unwrap();
        }
        let raw = &mut MboxRaw {
            app,
            pim: &mut pim,
            cache_dir: None,
        };
        let add = |raw: &mut MboxRaw, mailbox: &str| {
            let path = raw.open(mailbox).unwrap();
            let flags = MboxFlags::default();
            raw.append(&path, flags, MESSAGE.to_vec()).unwrap()
        };
        let id = add(raw, "A");
        add(raw, "B");

        let ids = raw.copy_ids("A", "B", &[&id, &id]).unwrap();
        assert_eq!(ids, [format!("{id}-2")]);
        let ids = raw.move_ids("A", "B", &[&id, &id]).unwrap();
        assert_eq!(ids, [format!("{id}-3")]);
    }

    #[test]
    fn a_busy_lock_is_coded_and_a_denied_dotlock_names_the_key() {
        let busy = MboxLockAcquireError::DotlockBusy(MboxFsPath::new("/m/a.lock"));
        let err = MboxEntryAppendError::Lock(busy);
        let err = mbox_error(MboxClientError::EntryAppend(err));
        let err = err.context("Add message");
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::StoreBusy));

        let denied = MboxLockAcquireError::DotlockDenied(MboxFsPath::new("/m/a.lock"));
        let err = MboxEntryAppendError::Lock(denied);
        let err = mbox_error(MboxClientError::EntryAppend(err));
        let text = err.to_string();
        assert!(text.contains("mbox.lock.dotlock = false"), "{text}");
    }

    /// A write finding its mbox replaced while locked, and a sync finding it
    /// rewritten on every pass, are worth a retry, so coded `store-busy`.
    #[test]
    fn a_replaced_or_changing_mbox_is_coded_busy() {
        let path = MboxFsPath::new("/m/a");
        let replaced = MboxEntryUpdateError::Replaced(path.clone());
        let changing = MboxIndexSyncError::Changing(path.clone());
        let errs = [
            MboxClientError::EntryAppend(MboxEntryAppendError::Replaced(path.clone())),
            MboxClientError::EntryMove(MboxEntryMoveError::Update(replaced)),
            MboxClientError::IndexSync(MboxIndexSyncError::Changing(path)),
            MboxClientError::EntryUpdate(MboxEntryUpdateError::Sync(changing)),
        ];

        for err in errs {
            let err = mbox_error(err);
            let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
            assert_eq!(code, Some(ErrorCode::StoreBusy), "{err}");
            assert!(err.to_string().contains("retry"), "{err}");
        }
    }
}
