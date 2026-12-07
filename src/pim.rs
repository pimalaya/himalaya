//! # PIM host
//!
//! Himalaya's host for io-pim: its vocabulary, the secret sources and
//! backends it compiles in, the conversion of its configuration into
//! them, and the host answering their network requests, program runs and
//! random bytes.
//!
//! `mail.submit` goes through SMTP. With an IMAP store, the send runs on
//! the host of the storage's session and files its copy there through
//! `mail.message.add`, SMTP connecting with a network profile of its own.
//! The other stores keep their own path until they serve that capability.

#[cfg(not(feature = "imap"))]
use std::marker::PhantomData;
use std::{error::Error, fmt, future::Future, io, net::Ipv4Addr, pin::pin, sync::Arc};

use anyhow::Result;
use io_free::{
    buffer::ReadBuffers,
    net::NetProfile,
    process::ProcessExec,
    pump::{Pump, PumpState},
    random::RandomBytes,
    vocab,
};
#[cfg(feature = "imap")]
use io_imap::{
    client::{ImapClient as _, ImapClientError},
    coroutine::ImapTagNext,
    pim::{ImapPimBackend, ImapPimConfig},
    rfc3501::append::ImapMessageAppendError,
    session::ImapSessionOpenOptions,
    types::core::TagGenerator,
};
use io_pim::{
    error::{PimError, PimSource},
    mail::send::{PimMailSendCopy, PimMailSendOutput, PimMailSendParams, pim_mail_send},
    pim::Pim,
    pim_backend, pim_secret,
    secret::{
        PimSecretError,
        command::PimSecretCommand,
        memo::{PimSecretMemo, PimSecretMemoCommand},
        raw::PimSecretRaw,
    },
};
use io_smtp::{
    message::SmtpMessageSendError,
    pim::{SmtpPimAddressError, SmtpPimBackend, SmtpPimConfig, SmtpPimSasl},
    session::{SmtpSessionOpenOptions, SmtpSessionTransport},
};
use pimalaya_config::{
    command::CommandConfig,
    secret::{Secret, SecretError, SecretResolver},
};
use pimalaya_stream::{
    net::NetHost, process::ProcessHost, proxy::Proxy, random::RandomHost, tls::Tls,
};

#[cfg(feature = "imap")]
use crate::imap::host::ImapHost;
use crate::{
    config::{proxy::ProxyConfig, sasl::SaslConfig, smtp::SmtpConfig},
    net::NET_TIMEOUT,
    smtp::{backend::recipient_refused, client::parse_smtp_server},
    unified::email::submission::SubmissionEnvelope,
};

vocab! {
    HimalayaPim, HimalayaPimYield, HimalayaPimOutput {
        Net(group io_free::net_group),
        Exec(ProcessExec),
        Random(RandomBytes),
        #[cfg(feature = "imap")]
        Tag(ImapTagNext),
    }
}

pim_secret! {
    /// The secret sources Himalaya's configuration writes.
    pub enum HimalayaSecret {
        Raw(PimSecretRaw),
        Command(PimSecretMemoCommand),
    }
}

pim_backend! {
    /// The io-pim backends this build compiles in.
    pub enum HimalayaBackend {
        Smtp(SmtpPimBackend<HimalayaSecret, HimalayaPim>),
        #[cfg(feature = "imap")]
        Imap(ImapPimBackend<HimalayaSecret, HimalayaPim>),
    }
}

/// The network profile the `smtp` block connects with; the IMAP session
/// connects with the default one, the `imap` block's.
const SMTP_PROFILE: NetProfile = NetProfile(1);

/// The host of one account sending through its `smtp` block.
///
/// It holds the network it runs on, the program runner, and the memo of
/// its secret commands, shared with the resolver its other backends use.
pub struct PimHost<'r> {
    smtp: SmtpConfig,
    resolver: &'r mut SecretResolver,
    memo: Arc<PimSecretMemo>,
    commands: Vec<CommandConfig>,
    net: PimNet<'r>,
    process: ProcessHost,
}

/// The network a send runs on.
enum PimNet<'h> {
    /// Sockets of its own, the storage having no session to share.
    Own {
        net: NetHost,
        buffers: ReadBuffers,
        #[cfg(feature = "imap")]
        tags: TagGenerator,
        #[cfg(not(feature = "imap"))]
        host: PhantomData<&'h mut ()>,
    },
    /// The host of the IMAP session the storage opened.
    #[cfg(feature = "imap")]
    Imap(&'h mut ImapHost),
}

impl<'r> PimHost<'r> {
    /// Builds the host of an account sending through `smtp` on sockets of
    /// its own, its TLS and proxy taken from that block.
    ///
    /// A read asking no deadline, the connect, the TLS handshake and each
    /// write wait [`NET_TIMEOUT`] at most.
    pub fn new(smtp: SmtpConfig, resolver: &'r mut SecretResolver) -> Result<Self> {
        let mut net = NetHost::new(Tls::default(), Proxy::None);
        let (tls, proxy) = smtp_network(&smtp, resolver)?;
        net.set_profile(SMTP_PROFILE, tls, proxy);
        net.set_read_timeout(Some(NET_TIMEOUT));
        net.set_connect_timeout(Some(NET_TIMEOUT));
        net.set_write_timeout(Some(NET_TIMEOUT));

        let net = PimNet::Own {
            net,
            buffers: ReadBuffers::new(4096, 128 * 1024),
            #[cfg(feature = "imap")]
            tags: TagGenerator::new(),
            #[cfg(not(feature = "imap"))]
            host: PhantomData,
        };

        Ok(Self::with_net(smtp, resolver, net))
    }

    /// Builds the host of an account sending through `smtp` on the host
    /// of its IMAP session, which files the copy.
    ///
    /// The SMTP reads, connect, TLS handshake and writes then wait the
    /// session's [`NET_TIMEOUT`] at most (see [`ImapHost::connect`]).
    #[cfg(feature = "imap")]
    pub fn with_imap(
        smtp: SmtpConfig,
        resolver: &'r mut SecretResolver,
        imap: &'r mut ImapHost,
    ) -> Result<Self> {
        let (tls, proxy) = smtp_network(&smtp, resolver)?;
        imap.net.set_profile(SMTP_PROFILE, tls, proxy);
        Ok(Self::with_net(smtp, resolver, PimNet::Imap(imap)))
    }

    fn with_net(smtp: SmtpConfig, resolver: &'r mut SecretResolver, net: PimNet<'r>) -> Self {
        Self {
            smtp,
            resolver,
            memo: Arc::default(),
            commands: Vec::new(),
            net,
            process: ProcessHost { terminal: true },
        }
    }

    /// Submits `raw` through the `smtp` block, then ends the session.
    ///
    /// A credential command the account's other backends already ran is
    /// not run again, and one this send ran is handed back to them.
    pub fn send_message(&mut self, raw: &[u8]) -> Result<()> {
        let config = self.smtp_config()?;
        let mut backends = [HimalayaBackend::Smtp(SmtpPimBackend::new(config))];
        let params = submission(raw, None)?;

        self.send(&mut backends, &params).map(drop)
    }

    /// Submits `raw` through the `smtp` block, then adds its copy to
    /// `collection` with `flags` on the IMAP session the host belongs to.
    ///
    /// Fails when the submission fails or the session lost its connection
    /// before (nothing sent): a refused copy is [`PimMailSendOutput::Unfiled`],
    /// and one losing the connection leaves the session lost.
    #[cfg(feature = "imap")]
    pub fn send_and_file(
        &mut self,
        raw: &[u8],
        collection: String,
        flags: Vec<String>,
    ) -> Result<PimMailSendOutput> {
        let PimNet::Imap(imap) = &self.net else {
            anyhow::bail!("Cannot file a sent copy without an IMAP session");
        };

        if imap.lost {
            return Err(ImapClientError::ConnectionLost.into());
        }

        let store = ImapPimConfig {
            transport: imap.transport.clone(),
            session: ImapSessionOpenOptions::default(),
            sasl: None,
        };
        let store = ImapPimBackend::with_session(store, imap.handle());
        let config = self.smtp_config()?;

        let mut backends = [
            HimalayaBackend::Smtp(SmtpPimBackend::new(config)),
            HimalayaBackend::Imap(store),
        ];
        let copy = PimMailSendCopy { collection, flags };
        let params = submission(raw, Some(copy))?;
        let sent = self.send(&mut backends, &params)?;

        if let (PimNet::Imap(imap), PimMailSendOutput::Unfiled(err)) = (&mut self.net, &sent) {
            let append = err.backend().and_then(|err| err.downcast_ref());
            imap.lost = append.is_some_and(|err: &ImapMessageAppendError| {
                ImapClientError::from(err.clone()).is_connection_lost()
            });
        }

        Ok(sent)
    }

    /// Sends `params` through `backends`, closes them, and bridges the
    /// credentials the send ran with the account's resolver.
    fn send(
        &mut self,
        backends: &mut [HimalayaBackend],
        params: &PimMailSendParams<'_>,
    ) -> Result<PimMailSendOutput> {
        for command in &self.commands {
            if let Some(value) = self.resolver.get(command) {
                self.memo.insert(command.argv(), value);
            }
        }

        let sent = self.run(pim_mail_send(backends, params));

        for backend in backends.iter_mut() {
            self.run(backend.close());
        }

        for command in &self.commands {
            if let Some(value) = self.memo.get(&command.argv()) {
                self.resolver.insert(command.clone(), value);
            }
        }

        sent.map_err(|err| self.pim_error(err))
    }

    /// The SMTP backend's view of the `smtp` block, its secrets left to
    /// resolve when the backend opens its session.
    fn smtp_config(&mut self) -> Result<SmtpPimConfig<HimalayaSecret>> {
        let server = parse_smtp_server(&self.smtp.server)?;
        let transport = SmtpSessionTransport::from_url(&server)?;

        let sasl = match self.smtp.sasl.clone() {
            Some(_) if matches!(transport, SmtpSessionTransport::Unix(_)) => None,
            Some(sasl) => Some(self.smtp_sasl(sasl)),
            None => None,
        };

        Ok(SmtpPimConfig {
            transport,
            domain: Ipv4Addr::new(127, 0, 0, 1).into(),
            session: SmtpSessionOpenOptions {
                starttls: self.smtp.starttls,
                alpn: self.smtp.alpn.clone(),
                profile: SMTP_PROFILE,
                ..Default::default()
            },
            sasl,
        })
    }

    fn smtp_sasl(&mut self, config: SaslConfig) -> SmtpPimSasl<HimalayaSecret> {
        match config {
            SaslConfig::Anonymous(c) => SmtpPimSasl::Anonymous(c.message),
            SaslConfig::Login(c) => SmtpPimSasl::Login {
                username: c.username,
                password: self.secret(c.password),
            },
            SaslConfig::Plain(c) => SmtpPimSasl::Plain {
                authzid: c.authzid,
                authcid: c.authcid,
                passwd: self.secret(c.passwd),
            },
            SaslConfig::Oauthbearer(c) => SmtpPimSasl::Oauthbearer {
                username: c.username,
                token: self.secret(c.token),
            },
            SaslConfig::Xoauth2(c) => SmtpPimSasl::Xoauth2 {
                username: c.username,
                token: self.secret(c.token),
            },
            SaslConfig::ScramSha256(c) => SmtpPimSasl::ScramSha256 {
                username: c.username,
                password: self.secret(c.password),
            },
        }
    }

    /// The source of `secret`, a command's value kept in the account's
    /// memo.
    fn secret(&mut self, secret: Secret) -> HimalayaSecret {
        match secret {
            Secret::Raw(value) => HimalayaSecret::Raw(PimSecretRaw(value)),
            Secret::Command(command) => {
                let argv = command.argv();
                self.commands.push(command);

                HimalayaSecret::Command(PimSecretMemoCommand {
                    memo: self.memo.clone(),
                    command: PimSecretCommand { argv },
                })
            }
        }
    }

    /// Runs `coroutine`, answering each of its requests, a read asking no
    /// deadline waiting the host's.
    ///
    /// Random bytes come from the system's secure source.
    fn run<F: Future>(&mut self, coroutine: F) -> F::Output {
        let coroutine = pin!(coroutine);
        let process = &mut self.process;

        #[cfg(feature = "imap")]
        let (net, buffers, tags) = match &mut self.net {
            PimNet::Own { net, buffers, tags } => (net, buffers, tags),
            PimNet::Imap(imap) => {
                let ImapHost {
                    net, buffers, tags, ..
                } = &mut **imap;
                (net, buffers, tags)
            }
        };
        #[cfg(not(feature = "imap"))]
        let PimNet::Own { net, buffers, .. } = &mut self.net;

        let mut pump = Pump::<HimalayaPim, _, _>::new(coroutine, buffers);

        loop {
            match pump.resume() {
                PumpState::Yielded {
                    request: ask,
                    answer,
                } => match ask {
                    HimalayaPimYield::Net(ask) => net.answer(ask, answer),
                    HimalayaPimYield::Exec(command) => {
                        answer.reply(HimalayaPimOutput::Exec(process.exec(command)));
                    }
                    HimalayaPimYield::Random(len) => RandomHost.answer_bytes(len, answer),
                    #[cfg(feature = "imap")]
                    HimalayaPimYield::Tag(()) => {
                        answer.reply(HimalayaPimOutput::Tag(tags.generate()));
                    }
                },
                PumpState::Complete(output) => break output,
            }
        }
    }

    /// The failure of a submission as Himalaya reports it.
    ///
    /// A refused recipient is coded `recipient-refused`, a bad envelope
    /// address named, a failing secret command reported as the resolver
    /// reports it, any other cause as the backend wrote it.
    fn pim_error(&self, err: PimError) -> anyhow::Error {
        let Some(source) = err.backend() else {
            return err.into();
        };

        if let Some(err) = source.downcast_ref::<SmtpMessageSendError>()
            && let Some(refused) = recipient_refused(err)
        {
            return refused;
        }

        if let Some(err) = source.downcast_ref::<SmtpPimAddressError>() {
            return anyhow::anyhow!("{err}: {}", err.err);
        }

        if let Some(err) = source.downcast_ref::<PimSecretError>()
            && let Some(err) = self.secret_error(err)
        {
            return err.into();
        }

        match err {
            PimError::Refused(source) | PimError::Failed(source) => {
                anyhow::Error::new(PimCause(source))
            }
            PimError::Unsupported => err.into(),
        }
    }

    /// The resolver's error for the failure of a secret command.
    fn secret_error(&self, err: &PimSecretError) -> Option<SecretError> {
        let PimSecretError::Command {
            argv,
            status,
            stderr,
        } = err
        else {
            return None;
        };

        let command = self.commands.iter().find(|c| c.argv() == *argv)?.clone();
        let program = argv.first().map(String::as_str).unwrap_or_default();

        let reason = match (stderr.trim(), status) {
            ("", Some(status)) => format!("{program} failed with exit status: {status}"),
            ("", None) => format!("{program} failed"),
            (_, None) => return Some(SecretError::Spawn(io::Error::other(stderr.clone()))),
            (stderr, Some(_)) => stderr.to_owned(),
        };

        Some(SecretError::Output { command, reason })
    }
}

/// The TLS and proxy of the `smtp` block.
fn smtp_network(smtp: &SmtpConfig, resolver: &mut SecretResolver) -> Result<(Tls, Proxy)> {
    let tls = smtp.tls.clone().into_tls(Vec::new())?;
    let proxy = ProxyConfig::resolve(smtp.proxy.clone(), resolver)?;
    Ok((tls, proxy))
}

/// The submission of `raw`, its envelope read from its headers, with the
/// copy asked, if any.
fn submission(raw: &[u8], copy: Option<PimMailSendCopy>) -> Result<PimMailSendParams<'_>> {
    let envelope = SubmissionEnvelope::parse(raw)?;

    Ok(PimMailSendParams {
        from: envelope.from,
        rcpts: envelope.rcpts,
        message: raw,
        copy,
    })
}

/// A backend's error, carried into anyhow with its causes.
struct PimCause(PimSource);

impl fmt::Debug for PimCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for PimCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl Error for PimCause {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.0.source()
    }
}

#[cfg(test)]
mod tests {
    use io_free::io::Io;
    use io_pim::{
        capability::{MAIL_MESSAGE_ADD, MAIL_SUBMIT, MAIL_SUBMIT_COPY},
        pim::Pim,
    };
    use io_smtp::{
        pim::{SmtpPimBackend, SmtpPimConfig},
        session::{SmtpSessionOpenOptions, SmtpSessionTransport},
    };
    use pimalaya_config::secret::SecretResolver;

    use crate::{
        config::{smtp::SmtpConfig, tls::TlsConfig},
        pim::{HimalayaBackend, HimalayaPim, PimHost},
        unified::{
            backend::Backend,
            capability::{Capability, Support, support},
        },
    };

    /// What the SMTP backend states agrees with Himalaya's own table:
    /// it submits, and leaves the copy and additions to Himalaya.
    #[test]
    fn the_smtp_table_agrees_with_what_the_backend_states() {
        let smtp = HimalayaBackend::Smtp(SmtpPimBackend::new(SmtpPimConfig {
            transport: SmtpSessionTransport::Unix(String::from("/dev/null")),
            domain: "localhost".try_into().unwrap(),
            session: SmtpSessionOpenOptions::default(),
            sasl: None,
        }));
        let states = |capability| smtp.capabilities().contains(&capability);

        for (capability, row) in [
            (MAIL_SUBMIT, Capability::Submit),
            (MAIL_SUBMIT_COPY, Capability::SubmitCopy),
            (MAIL_MESSAGE_ADD, Capability::MessageAdd),
        ] {
            let full = matches!(support(Backend::Smtp, row), Support::Full);
            assert_eq!(states(capability), full, "{capability}");
        }
    }

    /// The host answers the random bytes a backend asks for its SCRAM
    /// nonce: as many as asked, and others at the next request.
    #[test]
    fn the_host_answers_the_random_bytes_asked() {
        let smtp = SmtpConfig {
            server: String::from("localhost"),
            tls: TlsConfig::default(),
            proxy: None,
            starttls: false,
            alpn: Vec::new(),
            sasl: None,
        };
        let mut resolver = SecretResolver::new();
        let mut host = PimHost::new(smtp, &mut resolver).unwrap();
        let io = Io::<HimalayaPim>::new();

        let nonce = host.run(io.random_bytes(18)).unwrap();
        let other = host.run(io.random_bytes(18)).unwrap();

        assert_eq!(nonce.len(), 18);
        assert_ne!(nonce, other);
    }
}
