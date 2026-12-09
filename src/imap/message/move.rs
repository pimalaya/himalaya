//! # IMAP move
//!
//! The `imap move` command, RFC 6851 `MOVE`.

use anyhow::Result;
use clap::Parser;
use io_imap::{
    client::ImapRun, rfc3501::select::ImapMailboxSelectOptions,
    rfc6851::r#move::ImapMessageMoveOptions, types::mailbox::Mailbox,
};
use pimalaya_cli::printer::Printer;

use crate::imap::{
    client::ImapClient,
    mailbox::arg::{MailboxNameOptionalFlag, MailboxNoSelectFlag, TargetMailboxNameArg},
    message::copy::ImapMessageCopyOutput,
    outcome,
    utils::{parse_sequence_set, sequence_set_parser},
};

/// Move messages to the given mailbox (MOVE, RFC 6851).
///
/// The server has to advertise the MOVE extension.
#[derive(Debug, Parser)]
pub struct ImapMessageMoveCommand {
    #[command(flatten)]
    pub mailbox_name: MailboxNameOptionalFlag,
    #[command(flatten)]
    pub mailbox_no_select: MailboxNoSelectFlag,
    /// The messages to move, as `1`, `1,2,3` or `1:*`.
    #[arg(name = "sequence_set", value_name = "SEQUENCE", value_parser = sequence_set_parser)]
    pub sequence_set: String,
    #[command(flatten)]
    pub mailbox_dest_name: TargetMailboxNameArg,
    /// Read the sequence set as message numbers rather than UIDs.
    #[arg(long)]
    pub seq: bool,
}

impl ImapMessageMoveCommand {
    /// Selects the source mailbox unless told not to, then moves.
    pub fn execute(self, printer: &mut impl Printer, client: &mut ImapClient) -> Result<()> {
        let mailbox = self.mailbox_name.inner.try_into()?;

        let sequence_set = parse_sequence_set(&self.sequence_set)?;
        let destination: Mailbox<'static> = self.mailbox_dest_name.inner.try_into()?;

        let result = (|| -> Result<_> {
            if !self.mailbox_no_select.inner {
                client.app.imap_mailbox_select(
                    &mut client.session,
                    mailbox,
                    ImapMailboxSelectOptions::default(),
                )?;
            }

            let copy_uid = client.app.imap_message_move(
                &mut client.session,
                sequence_set,
                destination,
                ImapMessageMoveOptions { uid: !self.seq },
            )?;

            Ok(ImapMessageCopyOutput::new(copy_uid, "Move completed"))
        })();

        outcome::print(printer, result)
    }
}
