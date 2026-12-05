//! # PIM host
//!
//! Himalaya's host for io-pim: its vocabulary, the secret sources and
//! backends it compiles in, the conversion of its configuration into
//! them, and the host answering their network requests and program runs.
//!
//! Only `mail.submit` over SMTP goes through it for now: the storage
//! backends that send themselves keep their own path until their
//! protocol crates move to io-free.

use std::{error::Error, fmt, future::Future, io, net::Ipv4Addr, pin::pin, sync::Arc};

use anyhow::Result;
use io_free::{
    buffer::ReadBuffers,
    process::ProcessExec,
    pump::{Pump, PumpState},
    vocab,
};
use io_pim::{
    error::{PimError, PimSource},
    mail::send::{PimMailSendParams, pim_mail_send},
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
use pimalaya_stream::{net::NetHost, process::ProcessHost};

use crate::{
    config::{proxy::ProxyConfig, sasl::SaslConfig, smtp::SmtpConfig},
    smtp::{backend::recipient_refused, client::parse_smtp_server},
    unified::email::submission::SubmissionEnvelope,
};

vocab! {
    HimalayaPim, HimalayaPimYield, HimalayaPimOutput {
        Net(group io_free::net_group),
        Exec(ProcessExec),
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
    }
}

/// The host of one account sending through its `smtp` block.
///
/// It holds the sockets, their read buffers, and the memo of its secret
/// commands, shared with the resolver its other backends use.
pub struct PimHost<'r> {
    smtp: SmtpConfig,
    resolver: &'r mut SecretResolver,
    memo: Arc<PimSecretMemo>,
    commands: Vec<CommandConfig>,
    net: NetHost,
    process: ProcessHost,
    buffers: ReadBuffers,
}

impl<'r> PimHost<'r> {
    /// Builds the host of an account sending through `smtp`, its TLS and
    /// proxy taken from that block.
    pub fn new(smtp: SmtpConfig, resolver: &'r mut SecretResolver) -> Result<Self> {
        let tls = smtp.tls.clone().into_tls(Vec::new())?;
        let proxy = ProxyConfig::resolve(smtp.proxy.clone(), resolver)?;

        Ok(Self {
            smtp,
            resolver,
            memo: Arc::default(),
            commands: Vec::new(),
            net: NetHost::new(tls, proxy),
            process: ProcessHost { terminal: true },
            buffers: ReadBuffers::new(4096, 128 * 1024),
        })
    }

    /// Submits `raw` through the `smtp` block, then ends the session.
    ///
    /// A credential command the account's other backends already ran is
    /// not run again, and one this send ran is handed back to them.
    pub fn send_message(&mut self, raw: Vec<u8>) -> Result<()> {
        let envelope = SubmissionEnvelope::parse(&raw)?;
        let config = self.smtp_config()?;
        let mut sender = HimalayaBackend::Smtp(SmtpPimBackend::new(config));

        for command in &self.commands {
            if let Some(value) = self.resolver.get(command) {
                self.memo.insert(command.argv(), value);
            }
        }

        let params = PimMailSendParams {
            from: envelope.from,
            rcpts: envelope.rcpts,
            message: raw,
            copy: None,
        };

        let sent = self.run(pim_mail_send(&mut sender, &mut (), &params));
        self.run(sender.close());

        for command in &self.commands {
            if let Some(value) = self.memo.get(&command.argv()) {
                self.resolver.insert(command.clone(), value);
            }
        }

        sent.map(drop).map_err(|err| self.pim_error(err))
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

    /// Runs `coroutine`, answering each of its requests.
    fn run<F: Future>(&mut self, coroutine: F) -> F::Output {
        let coroutine = pin!(coroutine);
        let mut pump = Pump::<HimalayaPim, _, _>::new(coroutine, &mut self.buffers);

        loop {
            match pump.resume() {
                PumpState::Yielded {
                    request: ask,
                    answer,
                } => match ask {
                    HimalayaPimYield::Net(ask) => self.net.answer(ask, answer),
                    HimalayaPimYield::Exec(command) => {
                        answer.reply(HimalayaPimOutput::Exec(self.process.exec(command)));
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
    use io_pim::{
        capability::{MAIL_MESSAGE_ADD, MAIL_SUBMIT, MAIL_SUBMIT_COPY},
        pim::Pim,
    };
    use io_smtp::{
        pim::{SmtpPimBackend, SmtpPimConfig},
        session::{SmtpSessionOpenOptions, SmtpSessionTransport},
    };

    use crate::{
        pim::HimalayaBackend,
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
}
