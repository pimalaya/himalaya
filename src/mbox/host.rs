//! # mbox host
//!
//! The io-free host Himalaya runs io-mbox's coroutines on: pimalaya-stream's
//! [`FsHost`] for the filesystem, io-mbox's [`MboxLockHost`] for the
//! dotlocks and fcntl locks, and pimalaya-stream's [`TimeHost`] for the
//! clock and the sleeps between two attempts at a busy lock.
//!
//! Each run answers with hosts of its own, so nothing is held between two
//! runs and a run needs no more than `&self`. A run that fails removes the
//! dotlocks it created and closes the files it locked.
//!
//! The coroutines take paths, options and the wall clock: the adapter
//! resolves the names, fills the options from the account's configuration
//! and reads the clock with [`now`], as io-mbox's `MboxClientStd` does.

use std::{
    collections::BTreeSet,
    env,
    fs::{self, File},
    io::Read,
    pin::pin,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use io_free::{
    buffer::ReadBuffer,
    pump::{Pump, PumpState},
};
use io_mbox::{
    client::{IO, MboxClient, MboxClientError},
    coroutine::{Mbox as MboxVocab, MboxYield},
    format::MboxFormat,
    from_line::MboxFromLine,
    lock::{MboxLockOptions, host::MboxLockHost},
    mbox::{Mbox, list::mbox_list},
    path::MboxFsPath,
    scan::MboxScannerOptions,
    store::MboxStore,
};
use pimalaya_stream::{fs::FsHost, time::TimeHost};

/// How many bytes of a file tell whether it opens an mbox.
pub const HEAD_LEN: usize = 1024;

/// The size of the read buffer a run needs, which no mbox request uses.
const READ_BUFFER_SIZE: usize = 16;

/// The mbox files of one store over Himalaya's own host, beside the
/// options its writes and reads take.
#[derive(Clone, Debug, Default)]
pub struct MboxHost {
    /// Root, spool and layout.
    pub store: MboxStore,
    /// Format written by appends and undone by reads.
    pub format: MboxFormat,
    /// Locks taken by writes.
    pub lock: MboxLockOptions,
    /// Scanner options, `Content-Length` trusted for the mboxcl variants.
    pub scanner: MboxScannerOptions,
    /// Size of a read, 64 KiB when unset.
    pub chunk_size: Option<usize>,
}

impl MboxHost {
    /// A host over the store rooted at `root`, every option at its default.
    pub fn new(root: impl Into<MboxFsPath>) -> Self {
        Self {
            store: MboxStore {
                root: root.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// Runs a coroutine over io-mbox's vocabulary to completion, as
    /// [`MboxClient::run`] does, from a shared reference.
    pub fn pump<F, T, E>(&self, coroutine: F) -> Result<T, MboxClientError>
    where
        F: Future<Output = Result<T, E>>,
        MboxClientError: From<E>,
    {
        let coroutine = pin!(coroutine);
        let mut fs = FsHost::new();
        let mut locks = MboxLockHost::new();
        let time = TimeHost::new();
        let mut buffer = ReadBuffer::new(READ_BUFFER_SIZE, READ_BUFFER_SIZE);
        let mut pump = Pump::<MboxVocab, _, _>::new(coroutine, &mut buffer);

        let output = loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => match request {
                    MboxYield::Fs(ask) => fs.answer(ask, answer),
                    MboxYield::Locks(ask) => locks.answer(&mut fs, ask, answer),
                    MboxYield::Now(()) => time.answer_now(answer),
                    MboxYield::Sleep(duration) => time.answer_sleep(duration, answer),
                },
                PumpState::Complete(output) => break output,
            }
        };

        if output.is_err() {
            locks.abort(&mut fs);
        }

        Ok(output?)
    }

    /// The mailboxes of the store, leaving out a file below the root that
    /// does not open on a `From_` line and a spool that is a directory.
    ///
    /// A file that cannot be read is kept, for a read to name its error.
    pub fn mbox_list_readable(&self) -> Result<BTreeSet<Mbox>, MboxClientError> {
        let mut mboxes = self.pump(mbox_list(IO, &self.store))?;
        mboxes.retain(|mbox| match self.store.inbox.as_ref() == Some(&mbox.path) {
            true => !fs::metadata(mbox.path.as_str()).is_ok_and(|meta| meta.is_dir()),
            false => opens_mbox(&mbox.path),
        });
        Ok(mboxes)
    }
}

impl MboxClient for MboxHost {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, MboxClientError>
    where
        F: Future<Output = Result<T, E>>,
        MboxClientError: From<E>,
    {
        self.pump(coroutine)
    }
}

/// The wall clock a write takes, the time since the Unix epoch.
pub fn now() -> Duration {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default()
}

/// The directory of a rewrite's temporary file, none for beside the mbox,
/// and the fallback where that cannot be written to: the system's.
///
/// Without the fallback a spool the user cannot write beside could not be
/// rewritten at all; a copy back failing there names the file it kept.
pub fn temp_dirs() -> (Option<MboxFsPath>, Option<MboxFsPath>) {
    (None, Some(MboxFsPath::from(env::temp_dir())))
}

/// Whether the file at `path` opens an mbox, `true` when it cannot be
/// read.
fn opens_mbox(path: &MboxFsPath) -> bool {
    let Ok(file) = File::open(path.as_str()) else {
        return true;
    };

    let mut head = Vec::with_capacity(HEAD_LEN);

    match file.take(HEAD_LEN as u64).read_to_end(&mut head) {
        Ok(_) => MboxFromLine::opens_mbox(&head),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use io_mbox::{
        client::{IO, MboxClientError},
        lock::{MboxLockOptions, acquire::mbox_lock_acquire},
        path::MboxFsPath,
    };
    use tempfile::tempdir;

    use super::{MboxHost, now};

    /// A run failing after it took the locks leaves neither the dotlock
    /// nor the fcntl lock behind: the next write takes them at once.
    #[test]
    fn a_failed_run_releases_the_locks_it_took() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("box");
        fs::write(&path, b"").unwrap();
        let mbox = MboxFsPath::from(path.as_path());
        let host = MboxHost::new(dir.path());
        let opts = MboxLockOptions {
            timeout_secs: Some(0),
            ..Default::default()
        };

        let failing = async {
            mbox_lock_acquire(IO, &mbox, &opts, now()).await?;
            Err::<(), _>(MboxClientError::MessageNotFound(String::from("x")))
        };
        assert!(host.pump(failing).is_err());
        assert!(!Path::new(&format!("{}.lock", mbox.as_str())).exists());

        assert!(
            host.pump(mbox_lock_acquire(IO, &mbox, &opts, now()))
                .is_ok()
        );
    }
}
