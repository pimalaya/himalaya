//! # SMTP
//!
//! The `smtp` block converted into io-smtp's backend, with the network
//! settings of its profile, for the unified and the raw commands.

use std::net::Ipv4Addr;

use anyhow::{Result, anyhow};
use io_free::{buffer::ReadBuffers, run::Run};
use io_net_std::{
    NetProfileAddError,
    view::{NetProfileView, NetView},
};
use io_smtp::{
    client::SmtpSession,
    pim::SmtpPimBackend,
    send::SMTP_MAX_REPLY_LEN,
    session::{SmtpSessionOpenData, SmtpSessionOpenOptions, transport::SmtpSessionTransport},
};
use log::debug;
use url::Url;

use crate::{
    app::{App, secret::SecretHost},
    config::smtp::SmtpConfig,
    net::{self, NetBackend},
    pim::{
        BUFFER_SIZE,
        credential::{pim_sasl, secrets_lent},
    },
    secret,
    server::parse_server,
};

/// The most a read buffer of an SMTP session grows to, in octets.
pub const READ_LIMIT: usize = 2 * SMTP_MAX_REPLY_LEN;

/// Opens the session of an `smtp` block through its binding, for the raw
/// `smtp` commands and `account check`.
///
/// The account's `secrets` are lent to its App as [`secrets_lent`] does.
pub fn smtp_open(
    config: SmtpConfig,
    secrets: &mut SecretHost,
) -> Result<(App<'static>, SmtpSession, SmtpSessionOpenData)> {
    let (smtp, view) = smtp_backend(config, secrets)?;
    let mut app = App::open(view);
    app.buffers = ReadBuffers::new(BUFFER_SIZE, READ_LIMIT);
    let (session, data) = secrets_lent(&mut app, secrets, |app| app.run(|io| smtp.session(io)))?;
    Ok((app, session, data))
}

/// Parses an SMTP server string into a URL.
///
/// A full `smtp://` or `smtps://` URL, a bare authority or host taking
/// `smtps://`, or a `unix://` socket for a local proxy such as sirup.
pub fn parse_smtp_server(server: &str) -> Result<Url> {
    parse_server(server, "smtps", &["smtp", "smtps", "unix"])
}

/// The library configuration of an `smtp` block, greeting as 127.0.0.1,
/// with the network settings of its [`net::SMTP`] profile.
///
/// Its proxy password is resolved in the account's `secrets`, a command
/// the storage ran not run again, its SASL secret keyed there for the
/// session to ask, none over a unix socket.
fn smtp_backend(config: SmtpConfig, secrets: &mut SecretHost) -> Result<(SmtpPimBackend, NetView)> {
    let server = parse_smtp_server(&config.server)?;
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    secret::resolve(&mut secrets.resolver, password)?;

    let backend = NetBackend {
        profile: net::SMTP,
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], &secrets.resolver)?;

    let sasl = config.sasl.filter(|_| server.scheme() != "unix");
    let backend = SmtpPimBackend {
        transport: SmtpSessionTransport::from_url(&server)?,
        domain: Ipv4Addr::new(127, 0, 0, 1).into(),
        session: SmtpSessionOpenOptions {
            starttls: config.starttls,
            alpn: config.alpn,
            profile: net::SMTP,
            ..Default::default()
        },
        sasl: sasl.map(|sasl| pim_sasl(sasl, secrets)),
    };
    Ok((backend, view))
}

/// The [`net::SMTP`] profile of `view`, holding the view's deadlines it
/// sets none of, for the App of another session to add at the send.
fn smtp_profile(mut view: NetView) -> Result<NetProfileView> {
    let mut profile = view
        .profiles
        .remove(&net::SMTP)
        .ok_or_else(|| anyhow!("The SMTP network profile is missing"))?;

    profile.connect_timeout = profile.connect_timeout.or(view.connect_timeout);
    profile.read_timeout = profile.read_timeout.or(view.read_timeout);
    profile.write_timeout = profile.write_timeout.or(view.write_timeout);

    Ok(profile)
}

/// The binding of an `smtp` block for a send on the App of a storage
/// reading up to `limit` octets, its profile added to the App.
///
/// Its read buffers grow to what SMTP reads; its proxy password command
/// runs then, never when the storage opens.
pub fn smtp_sender(
    config: SmtpConfig,
    app: &mut App<'static>,
    limit: usize,
) -> Result<SmtpPimBackend> {
    let (smtp, view) = smtp_backend(config, &mut app.modules.secret)?;
    let profile = smtp_profile(view)?;
    if let Err(NetProfileAddError::Exists(_)) = app.modules.net.profile_add(net::SMTP, profile) {
        debug!("keep the SMTP profile an earlier send added");
    }
    app.buffers = ReadBuffers::new(BUFFER_SIZE, limit.max(READ_LIMIT));
    Ok(smtp)
}
