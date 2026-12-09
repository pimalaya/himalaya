//! # Secrets
//!
//! The credentials of a client, resolved once into pimalaya-config's
//! [`SecretResolver`] before its sessions open, then read from it without
//! I/O. A command several blocks name runs once.

use anyhow::{Result, anyhow};
use io_free::run::Run;
use io_free_hosts::net::view::NetView;
use pimalaya_config::secret::{Secret, SecretResolver};
use secrecy::SecretString;

use crate::app::App;

/// Resolves each of `secrets` into `resolver`, running a command it did
/// not run before on a catalogue of its own.
pub fn resolve<'s>(
    resolver: &mut SecretResolver,
    secrets: impl IntoIterator<Item = &'s Secret>,
) -> Result<()> {
    let view = NetView::default();
    let mut app = App::open(&view);

    for secret in secrets {
        app.run(|io| resolver.resolve(io, secret))?;
    }

    Ok(())
}

/// The value of `secret`, which [`resolve`] put in `resolver` before.
pub fn get(resolver: &SecretResolver, secret: &Secret) -> Result<SecretString> {
    resolver
        .get(secret)
        .ok_or_else(|| anyhow!("Secret command not resolved before the session"))
}
