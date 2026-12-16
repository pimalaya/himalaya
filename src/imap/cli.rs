//! # IMAP command
//!
//! The `imap` command, dispatching onto its subcommands over the session
//! io-imap's binding opens, the one the unified commands open.

use anyhow::{Result, anyhow};
use clap::Subcommand;
use io_free::run::Run;
use io_imap::{
    client::ImapSession,
    pim::{ImapPimBackend, imap_pim_sort_fallback},
};
use pimalaya_cli::printer::Printer;
use pimalaya_config::secret::SecretResolver;

use crate::{
    account::context::Account,
    app::App,
    config::{AccountConfig, Config},
    imap::{
        envelope::{
            search::ImapEnvelopeSearchCommand, sort::ImapEnvelopeSortCommand,
            thread::ImapEnvelopeThreadCommand,
        },
        fetch::ImapFetchCommand,
        flag::{list::ImapFlagListCommand, store::ImapStoreCommand},
        id::ImapIdCommand,
        mailbox::{
            close::ImapMailboxCloseCommand, create::ImapMailboxCreateCommand,
            delete::ImapMailboxDeleteCommand, expunge::ImapMailboxExpungeCommand,
            list::ImapMailboxListCommand, rename::ImapMailboxRenameCommand,
            select::ImapMailboxSelectCommand, status::ImapMailboxStatusCommand,
            subscribe::ImapMailboxSubscribeCommand, unselect::ImapMailboxUnselectCommand,
            unsubscribe::ImapMailboxUnsubscribeCommand,
        },
        message::{
            copy::ImapMessageCopyCommand, r#move::ImapMessageMoveCommand,
            save::ImapMessageSaveCommand,
        },
        raw::ImapRawCommand,
    },
    pim::{self, report},
};

/// IMAP-specific API.
///
/// Each subcommand carries the name of its RFC 3501 counterpart, laid out
/// as the flat command list the protocol itself is.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum ImapCommand {
    Id(ImapIdCommand),
    Select(ImapMailboxSelectCommand),
    Create(ImapMailboxCreateCommand),
    Delete(ImapMailboxDeleteCommand),
    Rename(ImapMailboxRenameCommand),
    Subscribe(ImapMailboxSubscribeCommand),
    Unsubscribe(ImapMailboxUnsubscribeCommand),
    List(ImapMailboxListCommand),
    Status(ImapMailboxStatusCommand),
    Close(ImapMailboxCloseCommand),
    Unselect(ImapMailboxUnselectCommand),
    Expunge(ImapMailboxExpungeCommand),
    Search(ImapEnvelopeSearchCommand),
    Sort(ImapEnvelopeSortCommand),
    Thread(ImapEnvelopeThreadCommand),
    Store(ImapStoreCommand),
    #[command(alias = "flags")]
    Flag(ImapFlagListCommand),
    Fetch(ImapFetchCommand),
    Append(ImapMessageSaveCommand),
    Copy(ImapMessageCopyCommand),
    Move(ImapMessageMoveCommand),
    Raw(ImapRawCommand),
}

/// The IMAP session a subcommand speaks on: the binding's, and the App
/// it runs on.
pub struct ImapRaw<'a> {
    /// The catalogue the session runs on.
    pub app: &'a mut App<'static>,
    /// The session the binding opened.
    pub session: &'a mut ImapSession,
    /// Whether to sort client-side rather than issue a server `SORT`.
    pub sort_fallback: bool,
}

impl ImapCommand {
    /// Refuses, as clap would, a command line the grammar lets through but
    /// the command cannot run, before the session opens.
    pub fn check(&self) -> Result<()> {
        match self {
            Self::Raw(cmd) => cmd.check(),
            _ => Ok(()),
        }
    }

    /// Runs the subcommand on the session the binding keeps.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        account: &mut Account,
        (imap, app): &mut (ImapPimBackend, App<'static>),
    ) -> Result<()> {
        let configured = imap.config.sort_fallback;
        let session = app.run(|io| imap.session(io)).map_err(report)?;
        let sort_fallback = imap_pim_sort_fallback(configured, &session.capability);
        let client = &mut ImapRaw {
            app,
            session,
            sort_fallback,
        };

        match self {
            Self::Id(cmd) => cmd.execute(printer, account, client),

            Self::Select(cmd) => cmd.execute(printer, client),
            Self::Create(cmd) => cmd.execute(printer, client),
            Self::Delete(cmd) => cmd.execute(printer, client),
            Self::Rename(cmd) => cmd.execute(printer, client),
            Self::Subscribe(cmd) => cmd.execute(printer, client),
            Self::Unsubscribe(cmd) => cmd.execute(printer, client),
            Self::List(cmd) => cmd.execute(printer, account, client),
            Self::Status(cmd) => cmd.execute(printer, account, client),
            Self::Close(cmd) => cmd.execute(printer, client),
            Self::Unselect(cmd) => cmd.execute(printer, client),
            Self::Expunge(cmd) => cmd.execute(printer, client),

            Self::Search(cmd) => cmd.execute(printer, account, client),
            Self::Sort(cmd) => cmd.execute(printer, account, client),
            Self::Thread(cmd) => cmd.execute(printer, account, client),

            Self::Store(cmd) => cmd.execute(printer, client),
            Self::Flag(cmd) => cmd.execute(printer, account, client),

            Self::Fetch(cmd) => cmd.execute(printer, client),
            Self::Append(cmd) => cmd.execute(printer, client),
            Self::Copy(cmd) => cmd.execute(printer, client),
            Self::Move(cmd) => cmd.execute(printer, client),

            Self::Raw(cmd) => cmd.execute(printer, client),
        }
    }
}

/// Opens the IMAP session of an already-resolved account through the
/// binding, returning it beside the merged [`Account`].
///
/// Bails when the account declares no `[imap]` block.
pub fn imap_account_open(
    config: Config,
    name: String,
    mut account_config: AccountConfig,
) -> Result<(Account, (ImapPimBackend, App<'static>))> {
    let imap_config = account_config
        .imap
        .take()
        .ok_or_else(|| anyhow!("IMAP config is missing for account `{name}`"))?;
    let account = Account {
        name: Some(name.to_string()),
        ..Account::from(config).merge(Account::from(account_config))
    };
    let opened = pim::imap_open(imap_config, &mut SecretResolver::new())?;
    Ok((account, opened))
}
