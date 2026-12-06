//! # Maildir host
//!
//! The io-free host Himalaya runs io-maildir's coroutines on:
//! pimalaya-stream's [`FsHost`] answering their filesystem requests, beside
//! the store and the keyword options the account configures.
//!
//! It implements io-maildir's [`MaildirClient`], so the adapter calls the
//! operations as methods. Each sync is flushed, so a delivery reported done
//! is on stable storage, and each operation writing a file of its own draws
//! fresh inputs for its unique name ([`MaildirUnique::draw`]).

use std::pin::pin;

use io_free::{
    buffer::ReadBuffer,
    fs::Fs,
    pump::{Pump, PumpState},
};
use io_maildir::{
    client::{MaildirClient, MaildirClientError},
    entry::MaildirUnique,
    maildir::SEPARATOR,
    options::MaildirOptions,
    path::MaildirFsPath,
    store::MaildirStore,
};
use pimalaya_stream::fs::FsHost;

/// The filesystem of one Maildir store over Himalaya's own host.
pub struct MaildirHost {
    /// Root, layout (fs or Maildir++) and info separator.
    pub store: MaildirStore,
    /// Where custom keywords live, and which headers a read strips.
    pub options: MaildirOptions,
    fs: FsHost,
}

impl MaildirHost {
    /// A host over the store rooted at `root`, in fs layout, keeping no
    /// keyword until `options` says otherwise.
    ///
    /// The info separator is the colon, and `;` on Windows, whose
    /// filesystems reserve the colon.
    pub fn new(root: impl Into<MaildirFsPath>) -> Self {
        let separator = if cfg!(windows) { ';' } else { SEPARATOR };

        Self {
            store: MaildirStore {
                root: root.into(),
                maildirpp: false,
                separator,
            },
            options: MaildirOptions::default(),
            fs: FsHost::new(),
        }
    }
}

impl MaildirClient for MaildirHost {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, MaildirClientError>
    where
        F: Future<Output = Result<T, E>>,
        MaildirClientError: From<E>,
    {
        let coroutine = pin!(coroutine);
        let mut buffer = ReadBuffer::new(1, 1);
        let mut pump = Pump::<Fs, _, _>::new(coroutine, &mut buffer);

        let output = loop {
            match pump.resume() {
                PumpState::Yielded { request, answer } => self.fs.answer(request, answer),
                PumpState::Complete(output) => break output,
            }
        };

        Ok(output?)
    }

    fn store(&self) -> &MaildirStore {
        &self.store
    }

    fn options(&self) -> &MaildirOptions {
        &self.options
    }

    fn unique(&mut self) -> MaildirUnique {
        MaildirUnique::draw()
    }
}
