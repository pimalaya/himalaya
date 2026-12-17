//! # PIM
//!
//! The unified commands (mailbox, envelope, flag, message, attachment and
//! vacation) over io-pim's contract: the account's storage opened as one
//! of Himalaya's [`Backends`] before the command, and the command run on
//! the App through [`PimRun`].
//!
//! Each block of the configuration is converted by hand into its binding
//! (one module per backend), each secret keyed for its binding to ask the
//! App's secret module when its session opens, and the contract's answers
//! converted into Himalaya's output ([`output`]).
//!
//! The storage a command reaches is the one [`Resolution`] picks, so
//! `--backend` and the refusals stay the unified commands'; the auto-reply
//! reaches the backend keeping it, which may not store the mail.
//!
//! A session keeps the opened account through io-pim's
//! [`PimKept`](io_pim::session::PimKept).

pub mod backend;
#[cfg(any(
    feature = "imap",
    feature = "jmap",
    feature = "gmail",
    feature = "msgraph",
    feature = "smtp"
))]
pub mod credential;
#[cfg(feature = "gmail")]
pub mod gmail;
#[cfg(feature = "imap")]
pub mod imap;
#[cfg(feature = "jmap")]
pub mod jmap;
#[cfg(feature = "maildir")]
pub mod maildir;
#[cfg(feature = "mbox")]
pub mod mbox;
#[cfg(feature = "msgraph")]
pub mod msgraph;
pub mod output;
#[cfg(feature = "smtp")]
pub mod smtp;

use std::{iter, sync::Arc};

use anyhow::{Result, anyhow};
use io_free::buffer::ReadBuffers;
use io_pim::{
    capability::PimCapability,
    error::{PimError, PimErrorCode},
    mail::{
        flag::{PimFlag, PimFlagIana, PimFlagOp},
        message::PimDeletion,
        search::PimSearch,
        send::PimMessageSendOutput,
    },
    run::PimRun,
    session::PimSession,
};
use pimalaya_cli::{error::with_code, printer::Printer};

#[cfg(network)]
use crate::app::secret::SecretHost;
#[cfg(feature = "smtp")]
use crate::config::smtp::SmtpConfig;
use crate::{
    account::context::Account,
    app::{App, AppVocab},
    cli::resolve_account,
    config::{AccountConfig, sasl::SaslConfig},
    error::{ErrorCode, ItemError, page_token_invalid, partial_when},
    pim::{
        backend::Backends,
        output::{
            CopyOutput, DeleteAction, DeleteOutput, EnvelopeListOutput, Flag, FlagOutput,
            MailboxCreateOutput, MailboxDeleteOutput, MailboxListOutput, MailboxRenameOutput, Rows,
        },
    },
    session::{Session, SessionAccount},
    unified::{
        attachment::cli::AttachmentCommand,
        backend::Backend,
        capability::{self, Resolution},
        email::{mailbox::validate_name, outcome::Outcome},
        envelope::{
            list::EnvelopeListCommand,
            search::{EnvelopeSearchCommand, query_text},
        },
        flag::{arg::MessageIdsArg, cli::FlagCommand},
        mailbox::{
            arg::resolve_mailbox_or_default, create::MailboxCreateCommand,
            delete::MailboxDeleteCommand, list::MailboxListCommand, rename::MailboxRenameCommand,
        },
        message::{
            add::MessageAddCommand,
            cli::MessageCommand,
            delete::MessageDeleteCommand,
            handler::{self, MessageRouteOutput, Outcome as MessageOutcome},
            read::MessageReadCommand,
            send::MessageSendCommand,
        },
        vacation::cli::VacationCommand,
    },
};

/// The size each read buffer starts at, in octets.
pub const BUFFER_SIZE: usize = 16 * 1024;

/// An account opened for the commands of a session: its merged settings,
/// the storage resolved and the `smtp` block when it sends.
///
/// It holds the App the commands run on, its read buffer bound.
pub struct Opened {
    name: String,
    account: Account,
    resolution: Resolution,
    storage: Option<Backends>,
    #[cfg(feature = "smtp")]
    smtp: Option<SmtpConfig>,
    app: App<'static>,
    #[cfg(feature = "smtp")]
    limit: usize,
}

impl Opened {
    /// Whether a command lost the storage's connection, every later one
    /// being refused: a session opens the account again then.
    pub fn is_lost(&self) -> bool {
        let storage = self.storage.as_ref();
        storage.is_some_and(PimSession::<AppVocab>::session_lost)
    }

    /// Keeps the storage's connection alive for an idle caller (`NOOP` on
    /// an IMAP session), nothing for a stateless backend.
    pub fn keep_alive(&mut self) -> Result<()> {
        if let Some(storage) = &mut self.storage {
            self.app.pim_session_keep(storage).map_err(report)?;
        }
        Ok(())
    }

    /// The merged settings of the account.
    pub fn account(&self) -> &Account {
        &self.account
    }

    /// The backends the account resolved to.
    pub fn resolution(&self) -> &Resolution {
        &self.resolution
    }

    /// Opens the storage, when the account has one, before the command.
    fn connect(&mut self) -> Result<()> {
        if let Some(storage) = &mut self.storage {
            self.app.pim_session_open(storage).map_err(report)?;
        }
        Ok(())
    }

    /// The raw message `id` of `mailbox`, the source of a reply or a
    /// forward, left unseen.
    pub fn message_get(&mut self, mailbox: &str, id: &str) -> Result<Vec<u8>> {
        let storage = stored(&mut self.storage)?;
        let message = self.app.pim_message_get(storage, mailbox, id, false);
        Ok(message.map_err(report)?.raw)
    }

    /// Adds the keyword `flag` to the message `id` of `mailbox`: the error
    /// of the message when not flagged.
    pub fn flag_add(
        &mut self,
        mailbox: &str,
        id: &str,
        flag: PimFlagIana,
    ) -> Result<Vec<ItemError>> {
        let storage = stored(&mut self.storage)?;
        let (ids, flags) = ([id], [PimFlag::from_iana(flag)]);
        let written = self.app.pim_flag_add(storage, mailbox, &ids, &flags);
        Ok(sorted_errors(written.map_err(report)?.errors, &ids))
    }

    /// Prints a composed message, or saves it flagged seen, sends it, or
    /// both, as `route` does: the receipt, `None` once printed.
    ///
    /// It saves in `save`, or where `message.send.save-copy` puts a sent
    /// one, unless `no_save`.
    pub fn route(
        &mut self,
        printer: &mut impl Printer,
        message: Vec<u8>,
        save: Option<&str>,
        no_save: bool,
        send: bool,
    ) -> Result<Option<MessageRouteOutput>> {
        let save = self
            .account
            .resolve_save(save, no_save, send)
            .map(String::from);
        if !send && save.is_none() {
            handler::print(printer, message)?;
            return Ok(None);
        }

        let flags = [PimFlag::from_iana(PimFlagIana::Seen)];
        route(self, &message, &flags, save.as_deref(), send)
    }
}

/// Runs `command` over the account the session keeps opened
/// ([`PimKept`](io_pim::session::PimKept)).
///
/// Refused first when the account does not serve `capabilities` (nor
/// `--no-save` with `no_copy`), a refusal keeping it.
fn kept(
    session: &mut Session,
    capabilities: &[PimCapability],
    no_copy: bool,
    command: impl FnOnce(&mut Opened) -> Result<()>,
) -> Result<()> {
    if let Some(opened) = &session.pim.kept {
        opened.resolution.require(capabilities)?;
        if no_copy {
            opened.resolution.require_no_copy()?;
        }
    }

    let account = session.account;
    let open = || open(account, capabilities, no_copy);
    session.pim.run(open, Opened::is_lost, command)
}

/// Lists the mailboxes of the account, the role aliases laid over them.
pub fn mailbox_list(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MailboxListCommand,
) -> Result<()> {
    kept(session, &[PimCapability::MailboxList], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        let listing = app.pim_mailbox_list(storage, cmd.counts).map_err(report)?;
        let mut output = MailboxListOutput::new(opened.name.clone(), cmd.counts, listing);
        account.apply_role_aliases(&mut output.mailboxes, |_alias| match &*storage {
            #[cfg(feature = "maildir")]
            Backends::Maildir(maildir) => {
                use io_free::run::Run;
                use io_maildir::maildir::resolve::maildir_resolve;

                let found = app.run(|io| maildir_resolve(io, &maildir.store, _alias));
                found.ok().map(|maildir| maildir.path().to_string())
            }
            #[allow(unreachable_patterns)]
            _ => None,
        });

        output.backend = opened.resolution.storage.map(Backend::as_str);
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Creates a mailbox at the top of the account or under `--parent`, its
/// alias resolved.
pub fn mailbox_create(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MailboxCreateCommand,
) -> Result<()> {
    kept(session, &[PimCapability::MailboxCreate], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;
        validate_name(&cmd.name)?;

        let parent = cmd.parent.as_deref();
        let parent = parent.map(|parent| account.resolve_mailbox(parent).to_string());
        let created = app.pim_mailbox_create(storage, &cmd.name, parent.as_deref());
        let (id, name) = created.map_err(report)?;
        let queued = storage.queues();
        printer.out(MailboxCreateOutput { id, name, queued })
    })
}

/// Renames the last level of a mailbox, its alias resolved.
pub fn mailbox_rename(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MailboxRenameCommand,
) -> Result<()> {
    kept(session, &[PimCapability::MailboxRename], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let mailbox = account.resolve_mailbox(&cmd.mailbox).to_string();
        validate_name(&cmd.name)?;
        let renamed = app.pim_mailbox_rename(storage, &mailbox, &cmd.name);
        let (id, name) = renamed.map_err(report)?;
        let queued = storage.queues();
        printer.out(MailboxRenameOutput {
            id,
            name,
            mailbox,
            queued,
        })
    })
}

/// Deletes a mailbox and the messages it holds, its alias resolved.
pub fn mailbox_delete(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MailboxDeleteCommand,
) -> Result<()> {
    kept(session, &[PimCapability::MailboxDelete], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let mailbox = account.resolve_mailbox(&cmd.mailbox).to_string();
        let id = app.pim_mailbox_delete(storage, &mailbox).map_err(report)?;
        let queued = storage.queues();
        printer.out(MailboxDeleteOutput { id, queued })
    })
}

/// Lists one page of envelopes of a mailbox, most recent first.
pub fn envelope_list(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: EnvelopeListCommand,
) -> Result<()> {
    kept(session, &[PimCapability::EnvelopeList], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let page = match &cmd.page_token.token {
            None => cmd.page,
            Some(token) => {
                let page = token.parse().ok().filter(|page: &u32| *page > 0);
                page.ok_or_else(|| page_token_invalid(token))?
            }
        };
        let size = cmd.page_size.unwrap_or(account.envelopes_list_page_size());
        let size = Some(size).filter(|size| *size > 0);
        let mailbox = cmd.mailbox.resolve(account);
        let attachment = cmd.has_attachment;
        let listing = app.pim_envelope_list(storage, &mailbox, page, size, attachment);
        let listing = listing.map_err(report)?;
        let rows = Rows {
            datetime_fmt: account.datetime_fmt(),
            local_tz: account.datetime_local_tz(),
            recipient: cmd.recipient,
        };

        let backend = opened.resolution.storage.map(Backend::as_str);
        let page = (page, size);
        let name = opened.name.clone();
        let output = EnvelopeListOutput::new(name, backend, mailbox, page, rows, listing);
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Searches one page of envelopes of a mailbox with the pimdir query
/// language, in the order asked, no total.
///
/// A server gets the query's filter and order, a store of raw messages its
/// order (the App's search module holding the query evaluates it), pimdir
/// the query itself. A refused query fails before the account opens.
pub fn envelope_search(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: EnvelopeSearchCommand,
) -> Result<()> {
    let json = printer.is_json();
    let capabilities = cmd.capabilities(json)?;
    kept(session, &capabilities, false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let page = match &cmd.page_token.token {
            None => cmd.page,
            Some(token) => {
                let page = token.parse().ok().filter(|page: &u32| *page > 0);
                page.ok_or_else(|| page_token_invalid(token))?
            }
        };
        let size = cmd.page_size.unwrap_or(account.envelopes_list_page_size());
        let size = Some(size).filter(|size| *size > 0);
        let mailbox = cmd.mailbox.resolve(account);
        let query = Arc::new(cmd.search_query(json)?);
        let attachment = cmd.has_attachment;
        #[cfg(any(feature = "maildir", feature = "mbox"))]
        {
            app.modules.search.query = Some(Arc::clone(&query));
        }
        #[cfg(feature = "pimdir")]
        #[allow(irrefutable_let_patterns)]
        if let Backends::Pimdir(pimdir) = storage {
            pimdir.query = Some(Arc::clone(&query));
        }
        let search = PimSearch {
            filter: query.filter.as_ref(),
            sort: query.sort.as_ref(),
        };
        let listing = app.pim_envelope_search(storage, &mailbox, &search, page, size, attachment);
        #[cfg(any(feature = "maildir", feature = "mbox"))]
        {
            app.modules.search.query = None;
        }
        let listing = listing.map_err(report)?;
        let rows = Rows {
            datetime_fmt: account.datetime_fmt(),
            local_tz: account.datetime_local_tz(),
            recipient: cmd.recipient,
        };

        let backend = opened.resolution.storage.map(Backend::as_str);
        let page = (page, size);
        let name = opened.name.clone();
        let mut output = EnvelopeListOutput::new(name, backend, mailbox, page, rows, listing);
        output.query = query_text(cmd.query.as_deref());
        output.total = None;
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Adds, removes or sets flags on messages of a mailbox, its alias
/// resolved, each id once.
///
/// An id it does not hold is an item error, the errors in the order of
/// the ids. JMAP writes keywords, which the receipt names.
pub fn flag_write(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: FlagCommand,
) -> Result<()> {
    kept(session, &cmd.capabilities(), false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let (op, mailbox, ids, flags) = match cmd {
            FlagCommand::Add(cmd) => (PimFlagOp::Add, cmd.mailbox, cmd.message_ids, cmd.flags),
            FlagCommand::Remove(cmd) => {
                (PimFlagOp::Remove, cmd.mailbox, cmd.message_ids, cmd.flags)
            }
            FlagCommand::Set(cmd) => (PimFlagOp::Set, cmd.mailbox, cmd.message_ids, cmd.flags),
        };
        let (mailbox, ids) = (mailbox.resolve(account), ids.ids());
        let flags = Vec::from_iter(flags.inner.iter().map(PimFlag::from));
        let written = match op {
            PimFlagOp::Add => app.pim_flag_add(storage, &mailbox, &ids, &flags),
            PimFlagOp::Remove => app.pim_flag_remove(storage, &mailbox, &ids, &flags),
            PimFlagOp::Set => app.pim_flag_set(storage, &mailbox, &ids, &flags),
        };
        let written = written.map_err(report)?;
        let errors = sorted_errors(written.errors, &ids);

        let flags = flags.iter().map(|flag| {
            #[allow(unreachable_patterns)]
            let raw = match storage {
                #[cfg(feature = "jmap")]
                Backends::Jmap(_) => io_jmap::pim::jmap_keyword(flag),
                _ => flag.raw.clone(),
            };
            let iana = PimFlag::from_raw(raw.as_str()).iana.map(PimFlagIana::name);
            Flag { raw, iana }
        });

        let output = FlagOutput {
            op,
            flags: flags.collect(),
            count: written.count,
            queued: storage.queues(),
            errors,
        };
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Sends a raw message through the storage when it submits (JMAP, Gmail,
/// Graph, pimdir, which queues it), else through the `smtp` block.
///
/// Then files its copy where asked. Graph files every message it sends in
/// Sent Items itself, so its copy is always asked, whatever the mailbox.
pub fn message_send(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageSendCommand,
) -> Result<()> {
    let mut capabilities = vec![PimCapability::Submit];
    if cmd.save.is_some() {
        capabilities.insert(0, PimCapability::SubmitCopy);
    }
    kept(session, &capabilities, cmd.no_save, |opened| {
        opened.connect()?;
        let message = cmd.message.parse()?;
        let save = opened
            .account
            .resolve_save(cmd.save.as_deref(), cmd.no_save, true);
        let save = save.map(String::from);
        let flags = [PimFlag::from_iana(PimFlagIana::Seen)];
        let routed = route(opened, &message, &flags, save.as_deref(), true)?;
        routed.map_or(Ok(()), |output| output.print(printer))
    })
}

/// Adds a raw message to a mailbox, its alias resolved, with the flags
/// asked.
///
/// With `--send`, sends it first and files it there as `message send
/// --save` does.
pub fn message_add(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageAddCommand,
) -> Result<()> {
    kept(session, &cmd.capabilities(), false, |opened| {
        opened.connect()?;
        let message = cmd.message.parse()?;
        let flags = Vec::from_iter(cmd.flag.iter().map(PimFlag::from));
        let routed = route(opened, &message, &flags, Some(&cmd.mailbox), cmd.send)?;
        routed.map_or(Ok(()), |output| output.print(printer))
    })
}

/// Builds a message from the flags of `message compose`, `reply` or
/// `forward`, then prints, saves or sends it.
///
/// A reply or a forward reads its source first; a sent reply flags its
/// source answered, a sent forward its source forwarded.
pub fn message_compose(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageCommand,
) -> Result<()> {
    let (capabilities, no_copy) = (cmd.capabilities(), cmd.keeps_no_copy());
    kept(session, &capabilities, no_copy, |opened| {
        opened.connect()?;
        cmd.execute(printer, opened)
    })
}

/// Copies, or moves when `moved`, the messages of `ids` from the mailbox
/// `from`, the inbox when omitted, to `to`, both aliases resolved.
///
/// An id the mailbox does not hold is an item error, in the order of the
/// ids.
pub fn message_copy(
    printer: &mut impl Printer,
    session: &mut Session,
    (ids, from, to): (MessageIdsArg, Option<String>, String),
    moved: bool,
) -> Result<()> {
    let capability = match moved {
        true => PimCapability::MessageMove,
        false => PimCapability::MessageCopy,
    };
    kept(session, &[capability], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let from = resolve_mailbox_or_default(account, from.as_deref());
        let to = account.resolve_mailbox(&to).to_string();
        let ids = ids.ids();
        let done = match moved {
            true => app.pim_message_move(storage, &from, &to, &ids),
            false => app.pim_message_copy(storage, &from, &to, &ids),
        };
        let done = done.map_err(report)?;

        let output = CopyOutput {
            moved,
            count: done.count,
            queued: storage.queues(),
            errors: sorted_errors(done.errors, &ids),
        };
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Moves the messages of `ids` of a mailbox, its alias resolved, to the
/// trash, or removes them when already there.
///
/// The trash is `mailbox.alias.trash`, else the one the backend marks.
pub fn message_delete(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageDeleteCommand,
) -> Result<()> {
    kept(session, &[PimCapability::MessageTrash], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let mailbox = cmd.mailbox.resolve(account);
        let ids = cmd.message_ids.ids();
        let trash = account.mailbox_alias.get("trash").map(String::as_str);
        let deleted = app.pim_message_delete(storage, &mailbox, &ids, trash);
        let Some(deleted) = deleted.map_err(report)? else {
            let resolution = &opened.resolution;
            let backend = match resolution.transport(PimCapability::MessageTrash) {
                Some(backend) => format!(" over {backend}"),
                None => String::new(),
            };
            return Err(capability::missing(format!(
                "Account `{}` cannot `{}`{backend}: no mailbox is marked as the trash; set \
                `mailbox.alias.trash`",
                resolution.account,
                PimCapability::MessageTrash,
            )));
        };

        let action = match deleted.deletion {
            PimDeletion::Trashed => DeleteAction::MovedToTrash,
            PimDeletion::Removed => DeleteAction::Deleted,
            PimDeletion::Flagged => DeleteAction::Flagged,
        };
        let errors = sorted_errors(deleted.errors, &ids);
        let failed = |id: &&&str| errors.iter().any(|err| err.id.as_deref() == Some(**id));
        let done = ids.iter().filter(|id| !failed(id)).map(ToString::to_string);

        let output = DeleteOutput {
            action,
            count: deleted.count,
            ids: done.collect(),
            queued: storage.queues(),
            errors,
        };
        printer.out(&output)?;
        partial_when(&output.errors)
    })
}

/// Reads a message of a mailbox, its alias resolved, marked seen with
/// `--seen`, and prints it.
pub fn message_read(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: MessageReadCommand,
) -> Result<()> {
    kept(session, &cmd.capabilities(), false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let mailbox = cmd.mailbox.resolve(account);
        let message = app.pim_message_get(storage, &mailbox, &cmd.id, cmd.seen);
        cmd.print(printer, message.map_err(report)?)
    })
}

/// Reads a message of a mailbox, its alias resolved, and lists its
/// attachments or writes them.
pub fn attachment(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: AttachmentCommand,
) -> Result<()> {
    cmd.check()?;
    kept(session, &[PimCapability::AttachmentList], false, |opened| {
        let (app, account) = (&mut opened.app, &opened.account);
        let storage = stored(&mut opened.storage)?;
        app.pim_session_open(storage).map_err(report)?;

        let (mailbox, id) = match &cmd {
            AttachmentCommand::List(cmd) => (&cmd.mailbox, &cmd.message_id),
            AttachmentCommand::Download(cmd) => (&cmd.mailbox, &cmd.message_id),
        };
        let mailbox = mailbox.resolve(account);
        let message = app.pim_message_get(storage, &mailbox, id, false);
        let raw = message.map_err(report)?.raw;

        let resolution = &opened.resolution;
        match cmd {
            AttachmentCommand::List(cmd) => cmd.print(printer, resolution, mailbox, &raw),
            AttachmentCommand::Download(cmd) => {
                cmd.print(printer, account, resolution, mailbox, &raw)
            }
        }
    })
}

/// Reads the auto-reply, or changes it then reads it, over the first
/// configured backend `--backend` allows that keeps one.
///
/// Whatever backend stores the mail: refused before anything opens, then
/// run on the session of the `jmap` or `gmail` commands, as v3 shared its
/// client, kept for the commands after it and dropped once one fails.
#[cfg_attr(not(any(feature = "jmap", feature = "gmail")), allow(unused_variables))]
pub fn vacation(
    printer: &mut impl Printer,
    session: &mut Session,
    cmd: VacationCommand,
) -> Result<()> {
    let account = session.account;
    let (_, name, account_config) = resolve_account(account.config_paths, account.name)?;
    let resolution = Resolution::of(&name, &account_config, account.backend);
    resolution.require(&[PimCapability::Vacation])?;

    match resolution.features {
        #[cfg(feature = "jmap")]
        Some(Backend::Jmap) => account.run(
            printer,
            &mut session.jmap,
            crate::jmap::cli::jmap_account_open,
            |printer, _, (jmap, app)| vacation_print(printer, cmd, jmap, app),
        ),
        #[cfg(feature = "gmail")]
        Some(Backend::Gmail) => account.run(
            printer,
            &mut session.gmail,
            crate::gmail::cli::gmail_account_open,
            |printer, _, (gmail, app)| vacation_print(printer, cmd, gmail, app),
        ),
        _ => Err(capability::missing(format!(
            "Account `{name}` cannot `vacation`: this build keeps no client for it"
        ))),
    }
}

/// Prints the auto-reply `vacation` reads on `backend`, or changes with
/// the patch of a `set` then reads.
#[cfg(any(feature = "jmap", feature = "gmail"))]
fn vacation_print<B>(
    printer: &mut impl Printer,
    cmd: VacationCommand,
    backend: &mut B,
    app: &mut App<'static>,
) -> Result<()>
where
    B: io_pim::mail::vacation::PimVacationGet<AppVocab>
        + io_pim::mail::vacation::PimVacationSet<AppVocab>,
{
    use crate::unified::vacation::{get::VacationGetOutput, set::VacationSetOutput};

    match cmd {
        VacationCommand::Get(_) => {
            let vacation = app.pim_vacation_get(backend).map_err(report)?;
            let vacation = vacation.into();
            printer.out(VacationGetOutput { vacation })
        }
        VacationCommand::Set(cmd) => {
            let patch = cmd.patch();
            let vacation = app.pim_vacation_set(backend, patch);
            let vacation = vacation.map_err(report)?.into();
            printer.out(VacationSetOutput { vacation })
        }
    }
}

/// Saves `message` with `flags` in `save`, its alias resolved, sends it,
/// or both, as v3's handler did: the receipt, `None` with neither.
///
/// The send goes first, a sender filing every copy itself (Graph) keeps
/// its own whatever is asked, a copy failing after the send is an item
/// error.
fn route(
    opened: &mut Opened,
    message: &[u8],
    flags: &[PimFlag],
    save: Option<&str>,
    send: bool,
) -> Result<Option<MessageRouteOutput>> {
    let mut mailbox = save.map(|mailbox| opened.account.resolve_mailbox(mailbox).to_string());
    if send && opened.resolution.sender == Some(Backend::Msgraph) {
        mailbox.get_or_insert_with(|| String::from("sent"));
    } else if mailbox.is_some() {
        opened.resolution.require(&[PimCapability::MessageAdd])?;
    }

    let outcome = match mailbox.as_deref() {
        None if !send => MessageOutcome::Stdout,
        Some(mailbox) if !send => {
            let storage = stored(&mut opened.storage)?;
            let added = opened.app.pim_message_add(storage, mailbox, message, flags);
            MessageOutcome::Saved {
                id: added.map_err(report)?,
                sent: false,
            }
        }
        mailbox => match deliver(opened, mailbox, message, flags)? {
            PimMessageSendOutput::Filed(id) => MessageOutcome::Saved { id, sent: true },
            PimMessageSendOutput::Unfiled(err) => {
                let mailbox = mailbox.unwrap_or_default();
                let text = format!("Message sent, but saving a copy to {mailbox} failed");
                MessageOutcome::Unsaved(report(err).context(text))
            }
            PimMessageSendOutput::Sent => MessageOutcome::Sent,
        },
    };

    let queued = opened.storage.as_ref().is_some_and(Backends::queues);
    Ok(MessageRouteOutput::new(outcome, queued))
}

/// Sends `message` through the `smtp` block, else the storage, then files
/// its copy in `mailbox` with `flags` ([`PimRun::pim_message_send`]).
///
/// A storage queuing its sends (pimdir) is told the mailbox first.
fn deliver(
    opened: &mut Opened,
    mailbox: Option<&str>,
    message: &[u8],
    flags: &[PimFlag],
) -> Result<PimMessageSendOutput> {
    let sent = opened.account.mailbox_alias.get("sent");
    let outbox = mailbox.or(sent.map(String::as_str));
    let copy = mailbox.is_some();
    if let Some(storage) = &mut opened.storage {
        storage.queue(outbox, copy);
    }

    #[cfg(feature = "smtp")]
    let smtp = opened.smtp.clone();
    #[cfg(feature = "smtp")]
    let smtp = smtp.filter(|_| opened.resolution.sender == Some(Backend::Smtp));
    #[cfg(feature = "smtp")]
    let mut sender = match smtp {
        Some(config) => {
            let smtp = smtp::smtp_sender(config, &mut opened.app, opened.limit)?;
            Some(Backends::Smtp(smtp))
        }
        None => None,
    };
    #[cfg(not(feature = "smtp"))]
    let mut sender: Option<Backends> = None;

    let storage = opened.resolution.storage;
    let submits =
        storage.is_some_and(|b| capability::support(b, PimCapability::Submit).is_served());
    if sender.is_none() && !submits {
        let text = "No send-capable backend (JMAP/Gmail/Graph/pimdir) or SMTP is configured for \
            this account";
        return Err(anyhow!(text));
    }

    let storage = opened.storage.as_mut();
    let copy = mailbox.map(|mailbox| (mailbox, flags));
    let sent = opened
        .app
        .pim_message_send(sender.as_mut(), storage, message, copy);
    sent.map_err(report)
}

/// Resolves the account the session names, then builds its storage, or
/// for the auto-reply the backend keeping it.
///
/// Refuses first the first of `capabilities` it does not serve (and
/// `--no-save` when `no_copy` and its sender keeps a copy anyway). Each
/// secret is keyed in the account's [`SecretHost`], kept by the App.
fn open(session: SessionAccount, capabilities: &[PimCapability], no_copy: bool) -> Result<Opened> {
    let (config, name, mut account_config) = resolve_account(session.config_paths, session.name)?;
    let resolution = Resolution::of(&name, &account_config, session.backend);

    if resolution.storage.is_none() && resolution.sender.is_none() {
        let compiled = Backend::COMPILED.iter().copied();
        let supported = Vec::from_iter(compiled.filter(|b| *b != Backend::Sieve));
        return Err(account_config.no_backend_error(&name, session.backend, &supported));
    }

    resolution.require(capabilities)?;
    if no_copy {
        resolution.require_no_copy()?;
    }

    let logins = logins(&account_config);
    #[cfg(network)]
    #[cfg_attr(
        not(any(
            feature = "imap",
            feature = "jmap",
            feature = "gmail",
            feature = "msgraph"
        )),
        allow(unused_mut)
    )]
    let mut secrets = SecretHost::default();
    #[cfg(feature = "smtp")]
    let smtp = account_config.smtp.take();

    let (storage, mut app, limit) = match resolution.storage {
        #[cfg(feature = "maildir")]
        Some(Backend::Maildir) => {
            let config = account_config.maildir.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `maildir`"))?;
            let maildir = Backends::Maildir(config.into());
            (Some(maildir), App::local(), BUFFER_SIZE)
        }
        #[cfg(feature = "jmap")]
        Some(Backend::Jmap) => {
            let config = account_config.jmap.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `jmap`"))?;
            let (jmap, app) = jmap::jmap_backend(config, &mut secrets)?;
            (Some(Backends::Jmap(jmap)), app, jmap::READ_LIMIT)
        }
        #[cfg(feature = "imap")]
        Some(Backend::Imap) => {
            let config = account_config.imap.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `imap`"))?;
            let (imap, app) = imap::imap_backend(config, &mut secrets)?;
            (Some(Backends::Imap(imap)), app, imap::READ_LIMIT)
        }
        #[cfg(feature = "gmail")]
        Some(Backend::Gmail) => {
            let config = account_config.gmail.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `gmail`"))?;
            let (gmail, app) = gmail::gmail_backend(config, &mut secrets)?;
            (Some(Backends::Gmail(gmail)), app, gmail::READ_LIMIT)
        }
        #[cfg(feature = "mbox")]
        Some(Backend::Mbox) => {
            let config = account_config.mbox.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `mbox`"))?;
            let mbox = Backends::Mbox(config.into());
            (Some(mbox), App::local(), BUFFER_SIZE)
        }
        #[cfg(feature = "pimdir")]
        Some(Backend::Pimdir) => {
            use crate::pimdir::pim::PimdirPimBackend;

            let config = account_config.pimdir.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `pimdir`"))?;
            let pimdir = Backends::Pimdir(PimdirPimBackend::new(config)?);
            (Some(pimdir), App::local(), BUFFER_SIZE)
        }
        #[cfg(feature = "msgraph")]
        Some(Backend::Msgraph) => {
            let config = account_config.msgraph.take();
            let config = config.ok_or_else(|| anyhow!("Account `{name}` has no `msgraph`"))?;
            let (msgraph, app) = msgraph::msgraph_backend(config, &mut secrets)?;
            (Some(Backends::Msgraph(msgraph)), app, msgraph::READ_LIMIT)
        }
        _ => (None, App::local(), BUFFER_SIZE),
    };

    app.buffers = ReadBuffers::new(BUFFER_SIZE, limit);
    #[cfg(network)]
    {
        app.modules.secret = secrets;
    }
    let account = Account {
        logins,
        ..Account::from(config).merge(Account::from(account_config))
    };

    Ok(Opened {
        name,
        account,
        resolution,
        storage,
        #[cfg(feature = "smtp")]
        smtp,
        app,
        #[cfg(feature = "smtp")]
        limit,
    })
}

/// The addresses the account logs in as, each once: the IMAP and SMTP SASL
/// user names holding an `@` (for PLAIN the acted-as identity too).
fn logins(account_config: &AccountConfig) -> Vec<String> {
    let blocks = [
        account_config.imap.as_ref().and_then(|c| c.sasl.as_ref()),
        account_config.smtp.as_ref().and_then(|c| c.sasl.as_ref()),
    ];
    let mut logins: Vec<String> = Vec::new();

    for sasl in blocks.into_iter().flatten() {
        let names = match sasl {
            SaslConfig::Anonymous(_) => vec![],
            SaslConfig::Login(config) => vec![Some(&config.username)],
            SaslConfig::Plain(config) => vec![Some(&config.authcid), config.authzid.as_ref()],
            SaslConfig::Oauthbearer(config) => vec![Some(&config.username)],
            SaslConfig::Xoauth2(config) => vec![Some(&config.username)],
            SaslConfig::ScramSha256(config) => vec![Some(&config.username)],
        };
        for name in names.into_iter().flatten() {
            if name.contains('@') && !logins.contains(name) {
                logins.push(name.clone());
            }
        }
    }

    logins
}

/// The storage of an account the resolver gave one, which it refused
/// otherwise.
fn stored(storage: &mut Option<Backends>) -> Result<&mut Backends> {
    let text = "No storage backend is configured for this account";
    storage.as_mut().ok_or_else(|| anyhow!(text))
}

/// Himalaya's item errors of the contract's, under its codes.
pub fn item_errors(errors: Vec<(Option<String>, PimError)>) -> Vec<ItemError> {
    let errors = errors.into_iter().map(|(id, err)| ItemError {
        id,
        code: code(err.code),
        error: err.text,
        sources: err.sources,
    });
    errors.collect()
}

/// Himalaya's item errors of the contract's, in the order of `ids`, an
/// error naming none of them last.
fn sorted_errors(errors: Vec<(Option<String>, PimError)>, ids: &[&str]) -> Vec<ItemError> {
    let errors = item_errors(errors);
    Outcome { value: (), errors }.sorted_by(ids).errors
}

/// Himalaya's code of a contract code, `None` for those it prints as
/// `null`.
fn code(code: PimErrorCode) -> Option<ErrorCode> {
    match code {
        PimErrorCode::MailboxUnreadable => Some(ErrorCode::MailboxUnreadable),
        PimErrorCode::MailboxNotFound => Some(ErrorCode::MailboxNotFound),
        PimErrorCode::MessageUnreadable => Some(ErrorCode::MessageUnreadable),
        PimErrorCode::RecipientRefused => Some(ErrorCode::RecipientRefused),
        PimErrorCode::PermissionDenied => Some(ErrorCode::PermissionDenied),
        PimErrorCode::QuotaExceeded => Some(ErrorCode::QuotaExceeded),
        PimErrorCode::RateLimited => Some(ErrorCode::RateLimited),
        PimErrorCode::MailboxDuplicate => Some(ErrorCode::MailboxDuplicate),
        PimErrorCode::MessageNotFound => Some(ErrorCode::MessageNotFound),
        PimErrorCode::Busy => Some(ErrorCode::StoreBusy),
        PimErrorCode::Unsupported => Some(ErrorCode::CapabilityMissing),
        PimErrorCode::SearchUnsupported => Some(ErrorCode::SearchUnsupported),
        PimErrorCode::Secret
        | PimErrorCode::Session
        | PimErrorCode::Backend
        | PimErrorCode::MessageInvalid => None,
    }
}

/// A failure as Himalaya reports it: the text, then each source, under
/// its code; a failure of Himalaya's own pimdir store given back whole.
pub fn report(err: PimError) -> anyhow::Error {
    #[cfg(feature = "pimdir")]
    let mut err = err;
    #[cfg(feature = "pimdir")]
    if let Some(origin) = err.origin.take() {
        use crate::pimdir::pim::PimdirFailure;

        if let Ok(failure) = origin.downcast::<PimdirFailure>() {
            return failure.0;
        }
    }

    let code = code(err.code);
    let mut chain = iter::once(err.text).chain(err.sources).rev();
    let innermost = anyhow!(chain.next().unwrap_or_default());
    let err = chain.fold(innermost, |err, text| err.context(text));
    with_code(err, move |_| code)
}

#[cfg(test)]
mod tests {
    use io_pim::error::{PimError, PimErrorCode};
    use pimalaya_cli::error::code_of;
    use pimalaya_config::toml::TomlConfig;

    use crate::{config::Config, error::ErrorCode, pim::*};

    /// An account's logins are its IMAP and SMTP SASL user names reading
    /// as addresses, each once.
    #[test]
    fn the_logins_are_the_sasl_names_holding_an_address() {
        let toml = "[accounts.icloud]\n\
                    imap.server = \"imap.example.org\"\n\
                    imap.sasl.plain.username = \"me@example.org\"\n\
                    imap.sasl.plain.password.raw = \"x\"\n\
                    imap.sasl.plain.authzid = \"shared@example.org\"\n\
                    smtp.server = \"smtp.example.org\"\n\
                    smtp.sasl.login.username = \"me@example.org\"\n\
                    smtp.sasl.login.password.raw = \"x\"\n\
                    [accounts.local]\n\
                    imap.server = \"imap.example.org\"\n\
                    imap.sasl.login.username = \"me\"\n\
                    imap.sasl.login.password.raw = \"x\"\n";

        let mut config: Config = toml::from_str(toml).unwrap();
        let (_, icloud) = config.take_account(Some("icloud")).unwrap();
        assert_eq!(logins(&icloud), ["me@example.org", "shared@example.org"]);
        let (_, local) = config.take_account(Some("local")).unwrap();
        assert!(logins(&local).is_empty());
    }

    /// A contract failure reads as its text over its sources, under
    /// Himalaya's code of the contract's.
    #[test]
    fn a_failure_reads_as_its_text_then_its_sources() {
        let mut err = PimError::new(PimErrorCode::MessageNotFound, "Cannot read message 4");
        err.sources = vec![String::from("gone"), String::from("expunged")];

        let err = report(err);
        let chain = Vec::from_iter(err.chain().map(ToString::to_string));
        assert_eq!(chain, ["Cannot read message 4", "gone", "expunged"]);
        assert_eq!(code_of::<ErrorCode>(&err), Some(ErrorCode::MessageNotFound));
    }

    /// A failure of the pimdir store crosses the contract whole: its code
    /// and its chain come back as Himalaya raised them.
    #[cfg(feature = "pimdir")]
    #[test]
    fn a_pimdir_failure_comes_back_whole() {
        use pimalaya_cli::error::CodedError;

        use crate::pimdir::pim::PimdirFailure;

        let raised = anyhow::Error::from(CodedError::new(ErrorCode::NoPerformer, "no source"));
        let raised = raised.context("Queue the send");
        let err = PimError::originated(PimErrorCode::Backend, PimdirFailure(raised));

        let err = report(err);
        let chain = Vec::from_iter(err.chain().map(ToString::to_string));
        assert_eq!(chain, ["Queue the send", "no source"]);
        assert_eq!(code_of::<ErrorCode>(&err), Some(ErrorCode::NoPerformer));
    }
}
