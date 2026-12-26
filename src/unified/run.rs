//! # Run
//!
//! What a unified command runs on the session's client ([`Client`]): its
//! capabilities through io-pim's [`PimRun`], each on the first backend
//! serving it.
//!
//! That backend refuses the command and its arguments first
//! ([`capability::require`]), before anything connects.

use anyhow::{Result, anyhow};
use io_pim::{
    backends::PimBackends,
    capability::{PimCapability, PimSupport},
    error as pim,
    mail::{
        flag::{PimFlag, PimFlagIana, PimFlagOp, PimFlagWriteParams},
        message::{PimMessageAddParams, PimMessageGetParams},
    },
    run::{PimRun, PimSent},
};
use io_pim_backends::Backend;
use io_pim_backends::BackendKind;
use pimalaya_cli::printer::Printer;

use crate::{
    app::App,
    client::Client,
    error::{
        item::ItemError,
        pim::{report, sorted_errors},
    },
    session::Session,
    unified::{
        backend::COMPILED,
        capability::{self, declared},
        message::handler::{self, MessageRouteOutput, Outcome},
    },
};

/// The capabilities a flag write routes by.
pub const FLAG_WRITE: &[PimCapability] = &[
    PimCapability::FlagsSeen,
    PimCapability::FlagsAnswered,
    PimCapability::FlagsFlagged,
    PimCapability::FlagsDraft,
    PimCapability::FlagsImportant,
    PimCapability::FlagsJunk,
];

/// The capabilities a message deletion routes by.
pub const MESSAGE_DELETE: &[PimCapability] =
    &[PimCapability::MessageTrash, PimCapability::MessageRemove];

/// The client of the unified commands: `session`'s account opened under its
/// `--backend`.
///
/// Refuses first the first of `capabilities` it does not serve (and
/// `--no-save` when `no_copy` and its sender keeps a copy anyway).
fn open(session: &mut Session, capabilities: &[PimCapability], no_copy: bool) -> Result<Client> {
    let filter = session.backend;
    let loaded = session.source.load()?;
    let client = Client::new(loaded, filter);

    let sieve = |backend: &Backend| backend.kind() == BackendKind::Sieve;
    let none = client.backends.pim.iter().all(|(_, b)| sieve(b));
    if none {
        let compiled = COMPILED.iter().copied();
        let supported = Vec::from_iter(compiled.filter(|b| !declared(*b).is_empty()));
        let name = &loaded.name;
        return Err(loaded.config.no_backend_error(name, filter, &supported));
    }

    client.require(capabilities)?;
    if no_copy {
        capability::require_no_copy(client.account.name(), &client.backends.pim)?;
    }

    Ok(client)
}

impl Client {
    /// Refuses the first of `capabilities` the backend running it does not
    /// serve ([`capability::require`]).
    pub fn require(&self, capabilities: &[PimCapability]) -> Result<()> {
        capability::require(
            self.account.name(),
            self.filter,
            &self.backends.pim,
            capabilities,
        )
    }

    /// How the backend running `capability` serves it.
    pub fn support(&self, capability: PimCapability) -> PimSupport {
        capability::serving(&self.backends.pim, capability).1
    }

    /// Whether the backend running `capability` queues its writes for a
    /// sync engine (pimdir): a confirmation says queued, not done.
    pub fn queues(&self, capability: PimCapability) -> bool {
        self.served(&[capability]) == Some(BackendKind::Pimdir)
    }

    /// Runs `run` on the App and the backends once the backend routing
    /// `route` is entered ([`Self::enter`]), its error reported.
    pub fn run<T>(
        &mut self,
        route: &[PimCapability],
        run: impl FnOnce(&mut App<'static>, &mut PimBackends<Backend>) -> pim::Result<T>,
    ) -> Result<T> {
        self.enter(route)?;
        run(&mut self.app, &mut self.backends.pim).map_err(report)
    }

    /// The backend a capability routing by `route` runs on.
    pub fn served(&self, route: &[PimCapability]) -> Option<BackendKind> {
        let position = self.backends.pim.position(route).ok()?;
        let mut backends = self.backends.pim.iter();
        backends.nth(position).map(|(_, backend)| backend.kind())
    }

    /// Readies the backend routing `route` before a command runs on it:
    /// the error of its block raised, its network profile registered.
    pub fn reach(&mut self, route: &[PimCapability]) -> Result<()> {
        let Ok(position) = self.backends.pim.position(route) else {
            return Ok(());
        };

        let id = self
            .backends
            .pim
            .iter()
            .nth(position)
            .map(|(id, _)| id.0.clone());
        match id {
            Some(id) => self.ready(&id),
            None => Ok(()),
        }
    }

    /// Readies the backend routing `route` ([`Self::reach`]), a pimdir
    /// store opened too.
    ///
    /// One holding several accounts of mail, none named, is refused then.
    fn enter(&mut self, route: &[PimCapability]) -> Result<()> {
        match self.served(route) {
            Some(BackendKind::Pimdir) => self.open(BackendKind::Pimdir),
            _ => self.reach(route),
        }
    }

    /// Opens the storage's session before a command reads its input, as
    /// v3 connected it first; nothing without a storage.
    ///
    /// The storage is the first backend, so the envelope listing every
    /// storage serves routes to it.
    pub fn connect(&mut self) -> Result<()> {
        let route = [PimCapability::EnvelopeList];
        if self.served(&route).is_none() {
            return Ok(());
        }

        self.enter(&route)?;
        self.app
            .open(&mut self.backends.pim, &route)
            .map_err(report)
    }

    /// The raw message `id` of `mailbox`, the source of a reply or a
    /// forward, left unseen.
    pub fn message_get(&mut self, mailbox: &str, id: &str) -> Result<Vec<u8>> {
        let params = PimMessageGetParams {
            mailbox,
            id,
            seen: false,
        };
        let route = [PimCapability::MessageRead];
        let got = self.run(&route, |app, backends| app.message_get(backends, &params));
        Ok(got?.raw)
    }

    /// Adds the keyword `flag` to the message `id` of `mailbox`: the error
    /// of the message when not flagged.
    pub fn flag_add(
        &mut self,
        mailbox: &str,
        id: &str,
        flag: PimFlagIana,
    ) -> Result<Vec<ItemError>> {
        let (ids, flags) = ([id], [PimFlag::from_iana(flag)]);
        let params = PimFlagWriteParams {
            mailbox,
            ids: &ids,
            flags: &flags,
            op: PimFlagOp::Add,
        };
        let written = self.run(FLAG_WRITE, |app, backends| {
            app.flag_write(backends, &params)
        });
        Ok(sorted_errors(written?.errors, &ids))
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
        let save = self.account.resolve_save(save, no_save, send);
        let save = save.map(String::from);
        if !send && save.is_none() {
            handler::print(printer, message)?;
            return Ok(None);
        }

        let flags = [PimFlag::from_iana(PimFlagIana::Seen)];
        self.save_or_send(&message, &flags, save.as_deref(), send)
    }

    /// Saves `message` with `flags` in `save`, its alias resolved, sends
    /// it, or both, as v3's handler did: the receipt, `None` with neither.
    ///
    /// The send goes first, a sender filing every copy itself (Graph)
    /// keeps its own whatever is asked, a copy failing after the send is
    /// an item error.
    pub fn save_or_send(
        &mut self,
        message: &[u8],
        flags: &[PimFlag],
        save: Option<&str>,
        send: bool,
    ) -> Result<Option<MessageRouteOutput>> {
        let account = &self.account;
        let mut mailbox = save.map(|mailbox| account.resolve_mailbox(mailbox).to_string());
        if send && self.served(&[PimCapability::Submit]) == Some(BackendKind::Msgraph) {
            mailbox.get_or_insert_with(|| String::from("sent"));
        } else if mailbox.is_some() {
            self.require(&[PimCapability::MessageAdd])?;
        }

        let outcome = match mailbox.as_deref() {
            None if !send => Outcome::Stdout,
            Some(mailbox) if !send => Outcome::Saved {
                id: self.message_add(mailbox, message, flags)?,
                sent: false,
            },
            mailbox => match self.deliver(mailbox, message, flags)? {
                PimSent::Filed(id) => Outcome::Saved { id, sent: true },
                PimSent::Unfiled(err) => {
                    let mailbox = mailbox.unwrap_or_default();
                    let text = format!("Message sent, but saving a copy to {mailbox} failed");
                    Outcome::Unsaved(report(err).context(text))
                }
                PimSent::Sent => Outcome::Sent,
            },
        };

        let wrote = match send {
            true => PimCapability::Submit,
            false => PimCapability::MessageAdd,
        };
        Ok(MessageRouteOutput::new(outcome, self.queues(wrote)))
    }

    /// Adds `message` with `flags` to `mailbox` of the storage: the id it
    /// got, if the storage tells it.
    fn message_add(
        &mut self,
        mailbox: &str,
        message: &[u8],
        flags: &[PimFlag],
    ) -> Result<Option<String>> {
        if self.served(&[PimCapability::MessageAdd]).is_none() {
            return Err(anyhow!("No storage backend is configured for this account"));
        }

        let params = PimMessageAddParams {
            mailbox,
            message,
            flags,
        };
        let route = [PimCapability::MessageAdd];
        let added = self.run(&route, |app, backends| app.message_add(backends, &params));
        Ok(added?.id)
    }

    /// Sends `message` through the account's sender, then files its copy
    /// in `mailbox` with `flags` ([`PimRun::send`]).
    ///
    /// A pimdir store queuing the send is told the mailbox first.
    fn deliver(
        &mut self,
        mailbox: Option<&str>,
        message: &[u8],
        flags: &[PimFlag],
    ) -> Result<PimSent> {
        #[cfg(feature = "pimdir")]
        {
            let sent = self.account.mailbox_alias.get("sent").cloned();
            if let Some(Backend::Pimdir(pimdir)) = self.backends.pim.get_mut("pimdir") {
                pimdir.config.outbox = mailbox.map(String::from).or(sent);
                pimdir.config.copy = mailbox.is_some();
            }
        }

        if self.served(&[PimCapability::Submit]).is_none() {
            let text = "No send-capable backend (JMAP/Gmail/Graph/pimdir) or SMTP is configured \
                for this account";
            return Err(anyhow!(text));
        }

        self.enter(&[PimCapability::Submit])?;
        if mailbox.is_some() {
            self.enter(&[PimCapability::MessageFile])?;
        }

        let copy = mailbox.map(|mailbox| PimMessageAddParams {
            mailbox,
            message,
            flags,
        });
        let sent = self.app.send(&mut self.backends.pim, message, copy);
        sent.map_err(report)
    }
}

/// The page a listing reads: `--page-token` when given, a positive
/// number, else `--page`.
pub fn page(page: u32, token: Option<&str>) -> Result<u32> {
    match token {
        None => Ok(page),
        Some(token) => {
            let page = token.parse().ok().filter(|page: &u32| *page > 0);
            page.ok_or_else(|| crate::error::code::page_token_invalid(token))
        }
    }
}

/// Runs a unified `command` over the account the session keeps, opened
/// when none is, lent the session's secrets for its time.
///
/// Refused first when the account does not serve `capabilities` (nor
/// `--no-save` with `no_copy`), a refusal keeping it; a failure drops it
/// and leaves the raw client alone.
pub fn unified(
    session: &mut Session,
    capabilities: &[PimCapability],
    no_copy: bool,
    command: impl FnOnce(&mut Client) -> Result<()>,
) -> Result<()> {
    if let Some(opened) = &session.unified {
        opened.require(capabilities)?;
        if no_copy {
            capability::require_no_copy(opened.account.name(), &opened.backends.pim)?;
        }
    }

    let opened = match session.unified.take() {
        Some(opened) => opened,
        None => open(session, capabilities, no_copy)?,
    };
    let opened = session.unified.insert(opened);

    let result = opened.lent(&mut session.memo, command);

    if result.is_err()
        && let Some(mut opened) = session.unified.take()
    {
        opened.close();
    }

    result
}
