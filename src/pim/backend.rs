//! # Backends
//!
//! The backends Himalaya builds, one line each under its feature
//! ([`Backends`]): io-pim's `pim_backends!` gives the enum, every
//! capability of the contract by delegation and the rows each compiled
//! backend declares.

#[cfg(feature = "gmail")]
use io_gmail::pim::GmailPimBackend;
#[cfg(feature = "imap")]
use io_imap::pim::ImapPimBackend;
#[cfg(feature = "jmap")]
use io_jmap::pim::JmapPimBackend;
#[cfg(feature = "maildir")]
use io_maildir::pim::MaildirPimBackend;
#[cfg(feature = "mbox")]
use io_mbox::pim::MboxPimBackend;
#[cfg(feature = "msgraph")]
use io_msgraph::pim::MsgraphPimBackend;
use io_pim::pim_backends;
#[cfg(feature = "smtp")]
use io_smtp::pim::SmtpPimBackend;

use crate::app::AppVocab;
#[cfg(feature = "pimdir")]
use crate::pimdir::pim::PimdirPimBackend;

pim_backends! {
    /// A backend of an account, in the order the help lists them.
    pub enum Backends for AppVocab {
        #[cfg(feature = "imap")]
        Imap(ImapPimBackend) as "imap",
        #[cfg(feature = "jmap")]
        Jmap(JmapPimBackend) as "jmap",
        #[cfg(feature = "gmail")]
        Gmail(GmailPimBackend) as "gmail",
        #[cfg(feature = "msgraph")]
        Msgraph(MsgraphPimBackend) as "msgraph",
        #[cfg(feature = "maildir")]
        Maildir(MaildirPimBackend) as "maildir",
        #[cfg(feature = "mbox")]
        Mbox(MboxPimBackend) as "mbox",
        #[cfg(feature = "pimdir")]
        Pimdir(PimdirPimBackend) as "pimdir",
        #[cfg(feature = "smtp")]
        Smtp(SmtpPimBackend) as "smtp",
    }
}

impl Backends {
    /// Tells a backend queuing its sends for a sync engine (pimdir) the
    /// mailbox it queues the next one under and whether it has the copy.
    pub fn queue(&mut self, _outbox: Option<&str>, _copy: bool) {
        match self {
            #[cfg(feature = "pimdir")]
            Self::Pimdir(pimdir) => {
                pimdir.outbox = _outbox.map(String::from);
                pimdir.copy = _copy;
            }
            #[allow(unreachable_patterns)]
            _ => {}
        }
    }

    /// Whether the backend queues its writes for a sync engine (pimdir),
    /// so a confirmation says queued rather than done.
    pub fn queues(&self) -> bool {
        match *self {
            #[cfg(feature = "pimdir")]
            Self::Pimdir(_) => true,
            #[allow(unreachable_patterns)]
            _ => false,
        }
    }
}
