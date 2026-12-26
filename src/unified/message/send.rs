//! # Message send
//!
//! The `message send` command, pushing a raw RFC 5322 message through the
//! account's outgoing backend.

use anyhow::Result;
use clap::Parser;
use io_pim::{
    capability::PimCapability,
    mail::flag::{PimFlag, PimFlagIana},
};
use pimalaya_cli::printer::Printer;

use crate::{
    session::Session,
    unified::{message::arg::MessageArg, run::unified},
};

/// Send a raw RFC 5322 message as it is.
///
/// Nothing is built: the message goes out as given, its line endings
/// made CRLF, through the JMAP, Gmail or Microsoft Graph backend of the
/// account, queued on pimdir, and through SMTP otherwise. The envelope
/// sender comes from the `From:` header and the recipients from `To:`,
/// `Cc:` and `Bcc:`. A copy goes where `message.send.save-copy` puts it,
/// unless `--save` names another mailbox or `--no-save` keeps none.
///
/// The message comes from a file path, the message itself or piped
/// standard input. `message compose`, `reply` and `forward` build one
/// from flags instead.
#[derive(Debug, Parser)]
pub struct MessageSendCommand {
    /// Save a copy of the sent message to this mailbox, a name, alias or
    /// role, instead of where `message.send.save-copy` puts it.
    #[arg(long, value_name = "MAILBOX")]
    pub save: Option<String>,
    /// Keep no copy of the sent message, whatever
    /// `message.send.save-copy` says.
    #[arg(long, conflicts_with = "save")]
    pub no_save: bool,
    #[command(flatten)]
    pub message: MessageArg,
}

impl MessageSendCommand {
    /// Sends the message through the storage when it submits, else
    /// through the `smtp` block, then files its copy where asked.
    ///
    /// Graph files every message it sends in Sent Items itself, so its
    /// copy is always asked, whatever the mailbox.
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let mut capabilities = vec![PimCapability::Submit];
        if self.save.is_some() {
            capabilities.insert(0, PimCapability::SubmitCopy);
        }
        unified(session, &capabilities, self.no_save, |opened| {
            opened.connect()?;
            let message = self.message.parse()?;
            let save = opened
                .account
                .resolve_save(self.save.as_deref(), self.no_save, true);
            let save = save.map(String::from);
            let flags = [PimFlag::from_iana(PimFlagIana::Seen)];
            let routed = opened.save_or_send(&message, &flags, save.as_deref(), true)?;
            routed.map_or(Ok(()), |output| output.print(printer))
        })
    }
}
