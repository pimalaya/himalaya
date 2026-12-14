//! # PIM send
//!
//! `message send` over SMTP through io-pim: the backends this build
//! compiles in, the conversion of the `smtp` block into io-smtp's, and the
//! send run on an [`App`].
//!
//! With an IMAP store, the send runs on the App of the storage's session
//! and files its copy there through `mail.message.add`, SMTP connecting
//! with its own profile. The other stores keep their own path.
//!
//! The credentials are resolved before the send, so each reaches io-pim as
//! a raw value.

use std::{error::Error, fmt, net::Ipv4Addr};

use anyhow::{Result, anyhow};
use io_free::run::Run;
#[cfg(feature = "imap")]
use io_imap::{
    client::{ImapSession, error::ImapClientError},
    pim::{ImapPimBackend, ImapPimConfig},
    send::ImapCommandError,
    session::{ImapSessionOpenOptions, ImapSessionTransport},
};
use io_pim::{
    error::{PimError, PimSource},
    mail::send::{PimMailSendCopy, PimMailSendOutput, PimMailSendParams, pim_mail_send},
    pim::Pim,
    pim_backend,
    secret::raw::PimSecretRaw,
};
use io_smtp::{
    message::SmtpMessageSendError,
    pim::{SmtpPimBackend, SmtpPimConfig, sasl::SmtpPimSasl, submit::SmtpPimAddressError},
    session::{SmtpSessionOpenOptions, transport::SmtpSessionTransport},
};
use pimalaya_config::secret::{Secret, SecretResolver};

use crate::{
    app::{App, AppVocab},
    config::{sasl::SaslConfig, smtp::SmtpConfig},
    net, secret,
    smtp::{backend::recipient_refused, client::parse_smtp_server},
    unified::email::submission::SubmissionEnvelope,
};

pim_backend! {
    /// The io-pim backends this build compiles in.
    pub enum HimalayaBackend {
        Smtp(SmtpPimBackend<PimSecretRaw, AppVocab>),
        #[cfg(feature = "imap")]
        Imap(ImapPimBackend<PimSecretRaw, AppVocab>),
    }
}

/// A send through the `smtp` block of an account, on the App it is lent.
pub struct PimSend<'r> {
    app: &'r mut App<'static>,
    smtp: SmtpConfig,
    secrets: &'r SecretResolver,
}

impl<'r> PimSend<'r> {
    /// A send on `app`, whose view holds the SMTP profile, its credentials
    /// taken from `secrets`, which resolved them before.
    ///
    /// See [`smtp_view`](crate::smtp::client::smtp_view).
    pub fn new(app: &'r mut App<'static>, smtp: SmtpConfig, secrets: &'r SecretResolver) -> Self {
        Self { app, smtp, secrets }
    }

    /// Submits `raw` through the `smtp` block, then ends the session.
    pub fn send_message(&mut self, raw: &[u8]) -> Result<()> {
        let config = self.smtp_config()?;
        let mut backends = [HimalayaBackend::Smtp(SmtpPimBackend::new(config))];
        let params = submission(raw, None)?;

        self.send(&mut backends, &params).map(drop)
    }

    /// Submits `raw` through the `smtp` block, then adds its copy to
    /// `collection` with `flags` on the IMAP `session` of the App.
    ///
    /// Fails when the submission fails or the session was lost before: a
    /// refused copy is [`PimMailSendOutput::Unfiled`], one losing the
    /// connection marks the session lost through [`ImapSession::run`].
    #[cfg(feature = "imap")]
    pub fn send_and_file(
        &mut self,
        session: &mut ImapSession,
        transport: &ImapSessionTransport,
        raw: &[u8],
        collection: String,
        flags: Vec<String>,
    ) -> Result<PimMailSendOutput> {
        if session.is_lost() {
            return Err(ImapClientError::ConnectionLost.into());
        }

        let store = ImapPimConfig {
            transport: transport.clone(),
            session: ImapSessionOpenOptions::default(),
            sasl: None,
        };
        let store = ImapPimBackend::with_session(store, session.handle);
        let config = self.smtp_config()?;

        let mut backends = [
            HimalayaBackend::Smtp(SmtpPimBackend::new(config)),
            HimalayaBackend::Imap(store),
        ];
        let copy = PimMailSendCopy { collection, flags };
        let params = submission(raw, Some(copy))?;
        let sent = self.send(&mut backends, &params)?;

        if let Some(err) = copy_lost_the_connection(&sent) {
            let _ = self.app.run(|_| session.run(async { Err::<(), _>(err) }));
        }

        Ok(sent)
    }

    /// Sends `params` through `backends`, then closes them.
    fn send(
        &mut self,
        backends: &mut [HimalayaBackend],
        params: &PimMailSendParams<'_>,
    ) -> Result<PimMailSendOutput> {
        let sent = self.app.run(|_| pim_mail_send(backends, params));

        for backend in backends.iter_mut() {
            self.app.run(|_| backend.close());
        }

        sent.map_err(pim_error)
    }

    /// The SMTP backend's view of the `smtp` block.
    fn smtp_config(&self) -> Result<SmtpPimConfig<PimSecretRaw>> {
        let server = parse_smtp_server(&self.smtp.server)?;
        let transport = SmtpSessionTransport::from_url(&server)?;

        let sasl = match self.smtp.sasl.clone() {
            Some(_) if matches!(transport, SmtpSessionTransport::Unix(_)) => None,
            Some(sasl) => Some(self.smtp_sasl(sasl)?),
            None => None,
        };

        Ok(SmtpPimConfig {
            transport,
            domain: Ipv4Addr::new(127, 0, 0, 1).into(),
            session: SmtpSessionOpenOptions {
                starttls: self.smtp.starttls,
                alpn: self.smtp.alpn.clone(),
                profile: net::SMTP,
                ..Default::default()
            },
            sasl,
        })
    }

    fn smtp_sasl(&self, config: SaslConfig) -> Result<SmtpPimSasl<PimSecretRaw>> {
        Ok(match config {
            SaslConfig::Anonymous(c) => SmtpPimSasl::Anonymous(c.message),
            SaslConfig::Login(c) => SmtpPimSasl::Login {
                username: c.username,
                password: self.secret(&c.password)?,
            },
            SaslConfig::Plain(c) => SmtpPimSasl::Plain {
                authzid: c.authzid,
                authcid: c.authcid,
                passwd: self.secret(&c.passwd)?,
            },
            SaslConfig::Oauthbearer(c) => SmtpPimSasl::Oauthbearer {
                username: c.username,
                token: self.secret(&c.token)?,
            },
            SaslConfig::Xoauth2(c) => SmtpPimSasl::Xoauth2 {
                username: c.username,
                token: self.secret(&c.token)?,
            },
            SaslConfig::ScramSha256(c) => SmtpPimSasl::ScramSha256 {
                username: c.username,
                password: self.secret(&c.password)?,
            },
        })
    }

    /// The resolved value of `secret`.
    fn secret(&self, secret: &Secret) -> Result<PimSecretRaw> {
        secret::get(self.secrets, secret).map(PimSecretRaw)
    }
}

/// The IMAP error when the copy of `sent` lost the connection, the storage
/// session then being rebuilt; `None` for any other outcome.
#[cfg(feature = "imap")]
fn copy_lost_the_connection(sent: &PimMailSendOutput) -> Option<ImapClientError> {
    let PimMailSendOutput::Unfiled(err) = sent else {
        return None;
    };
    let err = err.backend()?.downcast_ref::<ImapCommandError>()?;
    let err = ImapClientError::from(err.clone());
    err.is_connection_lost().then_some(err)
}

/// The failure of a submission as Himalaya reports it.
///
/// A refused recipient is coded `recipient-refused`, a bad envelope
/// address named, any other cause as the backend wrote it.
fn pim_error(err: PimError) -> anyhow::Error {
    let Some(source) = err.backend() else {
        return err.into();
    };

    if let Some(err) = source.downcast_ref::<SmtpMessageSendError>()
        && let Some(refused) = recipient_refused(err)
    {
        return refused;
    }

    if let Some(err) = source.downcast_ref::<SmtpPimAddressError>() {
        return anyhow!("{err}: {}", err.err);
    }

    match err {
        PimError::Refused(source) | PimError::Failed(source) => {
            anyhow::Error::new(PimCause(source))
        }
        PimError::Unsupported => err.into(),
    }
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
    #[cfg(feature = "imap")]
    use io_imap::{
        send::{ImapCommandError, ImapCommandFailure, ImapSendError, ImapStatusError},
        types::response::StatusKind,
    };
    use io_pim::{
        capability::{MAIL_MESSAGE_ADD, MAIL_SUBMIT, MAIL_SUBMIT_COPY},
        pim::Pim,
    };
    #[cfg(feature = "imap")]
    use io_pim::{error::PimError, mail::send::PimMailSendOutput};
    use io_smtp::{
        pim::{SmtpPimBackend, SmtpPimConfig},
        session::{SmtpSessionOpenOptions, transport::SmtpSessionTransport},
    };

    #[cfg(feature = "imap")]
    use crate::pim::copy_lost_the_connection;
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

    /// A copy losing the IMAP connection loses the storage's session, so
    /// that it is built again; a refused or filed copy keeps it.
    #[cfg(feature = "imap")]
    #[test]
    fn a_copy_losing_the_connection_leaves_the_session_lost() {
        let append = |failure| ImapCommandError {
            command: "APPEND",
            failure,
        };

        let eof = append(ImapCommandFailure::Send(ImapSendError::Eof));
        let lost = PimMailSendOutput::Unfiled(PimError::failed(eof));
        let err = copy_lost_the_connection(&lost).unwrap();
        assert!(err.is_connection_lost(), "{err:?}");

        let status = ImapStatusError {
            kind: StatusKind::No,
            code: None,
            text: String::from("refused"),
        };
        let no = append(ImapCommandFailure::No(Box::new(status)));
        let refused = PimMailSendOutput::Unfiled(PimError::refused(no));
        assert!(copy_lost_the_connection(&refused).is_none());

        let filed = PimMailSendOutput::Filed(Some(String::from("7")));
        assert!(copy_lost_the_connection(&filed).is_none());
    }
}
