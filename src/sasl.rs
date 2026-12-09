//! # SASL
//!
//! Turns the `[*.sasl]` configuration into the runtime [`Sasl`]
//! credentials IMAP, SMTP and ManageSieve authenticate with.

use anyhow::Result;
use io_sasl::{
    login::SaslLoginCreds, mechanism::Sasl, rfc4505::anonymous::SaslAnonymousCreds,
    rfc4616::plain::SaslPlainCreds, rfc5801::SaslGs2ChannelBinding, rfc5802::SaslScramCreds,
    rfc7628::oauthbearer::SaslOauthbearerCreds, xoauth2::SaslXoauth2Creds,
};
use pimalaya_config::secret::{Secret, SecretResolver};
use rand::{RngExt, distr::Alphanumeric, rng};

use crate::{config::sasl::SaslConfig, secret};

impl SaslConfig {
    /// The credential the mechanism sends, `None` for ANONYMOUS.
    pub fn secret(&self) -> Option<&Secret> {
        match self {
            SaslConfig::Anonymous(_) => None,
            SaslConfig::Login(c) => Some(&c.password),
            SaslConfig::Plain(c) => Some(&c.passwd),
            SaslConfig::Oauthbearer(c) => Some(&c.token),
            SaslConfig::Xoauth2(c) => Some(&c.token),
            SaslConfig::ScramSha256(c) => Some(&c.password),
        }
    }

    /// Resolves the configuration into a runtime [`Sasl`].
    ///
    /// The host and port, from the live server URL, feed the OAUTHBEARER
    /// GS2 header. The credential comes from `secrets`, which resolved
    /// [`Self::secret`] before.
    pub fn try_into_sasl(
        self,
        host: impl ToString,
        port: u16,
        secrets: &SecretResolver,
    ) -> Result<Sasl> {
        Ok(match self {
            SaslConfig::Anonymous(c) => Sasl::Anonymous(SaslAnonymousCreds { message: c.message }),
            SaslConfig::Login(c) => Sasl::Login(SaslLoginCreds {
                username: c.username,
                password: secret::get(secrets, &c.password)?,
            }),
            SaslConfig::Plain(c) => Sasl::Plain(SaslPlainCreds {
                authzid: c.authzid,
                authcid: c.authcid,
                passwd: secret::get(secrets, &c.passwd)?,
            }),
            SaslConfig::Oauthbearer(c) => Sasl::Oauthbearer(SaslOauthbearerCreds {
                username: c.username,
                host: host.to_string(),
                port,
                token: secret::get(secrets, &c.token)?,
            }),
            SaslConfig::Xoauth2(c) => Sasl::Xoauth2(SaslXoauth2Creds {
                username: c.username,
                token: secret::get(secrets, &c.token)?,
            }),
            SaslConfig::ScramSha256(c) => Sasl::ScramSha256(SaslScramCreds {
                username: c.username,
                password: secret::get(secrets, &c.password)?,
                nonce: client_nonce(),
                channel_binding: SaslGs2ChannelBinding::Unsupported,
            }),
        })
    }
}

/// A SCRAM-SHA-256 client nonce: 24 alphanumeric octets, printable ASCII
/// without a comma as RFC 5802 asks, drawn from the thread's generator.
///
/// io-imap and io-smtp take the nonce as an input and draw none, so the
/// application does.
fn client_nonce() -> Vec<u8> {
    rng().sample_iter(Alphanumeric).take(24).collect()
}
