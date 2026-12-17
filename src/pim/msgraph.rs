//! # Microsoft Graph
//!
//! The `msgraph` block converted into io-msgraph's backend, with the App
//! on its network settings, for the unified and the raw commands.

use anyhow::Result;
use io_free::{buffer::ReadBuffers, run::Run};
use io_http::rfc9112::read_headers::HTTP_DEFAULT_MAX_HEADERS_LEN;
use io_msgraph::pim::{MsgraphPimBackend, MsgraphPimConfig};
use io_net::connect::NetProfile;

use crate::{
    app::{App, secret::SecretHost},
    config::msgraph::MsgraphConfig,
    net::{self, NetBackend},
    pim::{BUFFER_SIZE, credential::secrets_lent},
    secret,
};

/// The most a read buffer of a Graph session grows to, in octets.
pub const READ_LIMIT: usize = 16 * HTTP_DEFAULT_MAX_HEADERS_LEN;

/// The library configuration of an `msgraph` block, with the App on its
/// network settings.
///
/// The proxy password is resolved up front in the account's `secrets`,
/// the token keyed there for the session to ask.
pub fn msgraph_backend(
    config: MsgraphConfig,
    secrets: &mut SecretHost,
) -> Result<(MsgraphPimBackend, App<'static>)> {
    let password = config.proxy.as_ref().and_then(|p| p.password.as_ref());
    secret::resolve(&mut secrets.resolver, password)?;

    let backend = NetBackend {
        profile: NetProfile::default(),
        tls: &config.tls,
        proxy: config.proxy.as_ref(),
    };
    let view = net::view([backend], &secrets.resolver)?;

    let config = MsgraphPimConfig {
        token: secrets.key(config.auth.token),
        user_id: config.user_id,
        alpn: config.alpn,
    };
    let (session, sent) = (None, None);
    Ok((
        MsgraphPimBackend {
            config,
            session,
            sent,
        },
        App::open(view),
    ))
}

/// Builds the session of an `msgraph` block through its binding, no
/// request sent, for the raw `msgraph` commands and `account check`.
///
/// The account's `secrets` are lent to its App as [`secrets_lent`] does.
pub fn msgraph_open(
    config: MsgraphConfig,
    secrets: &mut SecretHost,
) -> Result<(MsgraphPimBackend, App<'static>)> {
    let (mut msgraph, mut app) = msgraph_backend(config, secrets)?;
    app.buffers = ReadBuffers::new(BUFFER_SIZE, READ_LIMIT);
    secrets_lent(&mut app, secrets, |app| {
        app.run(|io| msgraph.session(io)).map(drop)
    })?;
    Ok((msgraph, app))
}
