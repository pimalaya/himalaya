//! # Credential
//!
//! The account's secrets as the network bindings take them: lent to the
//! App a session opens on, and keyed for a SASL mechanism to ask.

use std::mem;

use anyhow::Result;
use io_pim::error as pim;
#[cfg(any(feature = "imap", feature = "smtp"))]
use io_pim::sasl::{PimSasl, PimSaslUser};

#[cfg(any(feature = "imap", feature = "smtp"))]
use crate::config::sasl::SaslConfig;
use crate::{
    app::{App, secret::SecretHost},
    pim::report,
};

/// Runs `open` on `app` holding the account's `secrets`.
///
/// They stay with the App once it succeeds, for a session opened again to
/// ask, and come back when it fails, for the next backend of the account.
pub fn secrets_lent<T>(
    app: &mut App<'static>,
    secrets: &mut SecretHost,
    open: impl FnOnce(&mut App<'static>) -> pim::Result<T>,
) -> Result<T> {
    app.modules.secret = mem::take(secrets);
    let opened = open(app);
    if opened.is_err() {
        *secrets = mem::take(&mut app.modules.secret);
    }
    opened.map_err(report)
}

/// The contract's view of a `sasl` block, its secret keyed in the
/// account's `secrets`.
#[cfg(any(feature = "imap", feature = "smtp"))]
pub fn pim_sasl(sasl: SaslConfig, secrets: &mut SecretHost) -> PimSasl {
    let mut user = |username, secret| PimSaslUser {
        username,
        secret: secrets.key(secret),
    };

    match sasl {
        SaslConfig::Anonymous(c) => PimSasl::Anonymous(c.message),
        SaslConfig::Login(c) => PimSasl::Login(user(c.username, c.password)),
        SaslConfig::Plain(c) => PimSasl::Plain {
            authzid: c.authzid,
            user: user(c.authcid, c.passwd),
        },
        SaslConfig::Oauthbearer(c) => PimSasl::Oauthbearer(user(c.username, c.token)),
        SaslConfig::Xoauth2(c) => PimSasl::Xoauth2(user(c.username, c.token)),
        SaslConfig::ScramSha256(c) => PimSasl::ScramSha256(user(c.username, c.password)),
    }
}
