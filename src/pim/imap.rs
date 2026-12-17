//! # IMAP
//!
//! The `imap` block converted into io-imap's backend, with the App on its
//! network settings, for the unified and the raw commands.

use anyhow::Result;
use io_free::{buffer::ReadBuffers, run::Run};
use io_imap::{
    pim::{ImapPimBackend, ImapPimConfig},
    send::IMAP_MAX_MESSAGE_LEN,
    session::{ImapSessionOpenOptions, ImapSessionTransport},
};
use io_net::connect::NetProfile;
use url::Url;

use crate::{
    app::{App, secret::SecretHost},
    config::imap::ImapConfig,
    imap::id::resolve_auto_id_params,
    net::{self, NetBackend},
    pim::{
        BUFFER_SIZE,
        credential::{pim_sasl, secrets_lent},
    },
    secret,
    server::parse_server,
};

/// The most a read buffer of an IMAP session grows to, in octets.
pub const READ_LIMIT: usize = 2 * IMAP_MAX_MESSAGE_LEN;

/// The library configuration of an `imap` block, with the App on its
/// network settings.
///
/// The proxy password is resolved up front in the account's `secrets`,
/// the SASL secret keyed there for the session to ask, none over a unix
/// socket.
pub fn imap_backend(
    config: ImapConfig,
    secrets: &mut SecretHost,
) -> Result<(ImapPimBackend, App<'static>)> {
    let server = parse_imap_server(&config.server)?;
    let sasl = config.sasl.filter(|_| server.scheme() != "unix");
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    secret::resolve(&mut secrets.resolver, password)?;

    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], &secrets.resolver)?;

    let auto_id = resolve_auto_id_params(&config.id)?;
    let config = ImapPimConfig {
        sasl: sasl.map(|sasl| pim_sasl(sasl, secrets)),
        transport: ImapSessionTransport::from_url(&server)?,
        session: ImapSessionOpenOptions {
            starttls: config.starttls,
            auto_id,
            sasl_ir: config.sasl_ir,
            alpn: config.alpn,
            ..Default::default()
        },
        sort_fallback: config.sort.fallback,
    };

    let session = None;
    Ok((ImapPimBackend { config, session }, App::open(view)))
}

/// Opens the session of an `imap` block through its binding, for the raw
/// `imap` commands and `account check`.
///
/// The account's `secrets` are lent to its App as [`secrets_lent`] does.
pub fn imap_open(
    config: ImapConfig,
    secrets: &mut SecretHost,
) -> Result<(ImapPimBackend, App<'static>)> {
    let (mut imap, mut app) = imap_backend(config, secrets)?;
    app.buffers = ReadBuffers::new(BUFFER_SIZE, READ_LIMIT);
    secrets_lent(&mut app, secrets, |app| {
        app.run(|io| imap.session(io)).map(drop)
    })?;
    Ok((imap, app))
}

/// Parses an IMAP server string into a URL: a full `imap://` or `imaps://`
/// URL, a bare authority or host taking `imaps://`, or a `unix://` socket.
pub fn parse_imap_server(server: &str) -> Result<Url> {
    parse_server(server, "imaps", &["imap", "imaps", "unix"])
}
