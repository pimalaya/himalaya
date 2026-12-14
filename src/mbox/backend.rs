//! # mbox backend
//!
//! The mbox adapter of the unified client, glue over the
//! [`MboxClient`] it runs on.
//!
//! A mailbox is one mbox file and a message is addressed by its io-mbox
//! content id, which no client's flag write changes. Every operation first
//! syncs the index through [`crate::mbox::cache`], and a listing parses
//! only the messages it has not seen before.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

use anyhow::{Context, Result, anyhow, bail};
use io_mbox::{
    client::{MboxRun, error::MboxClientError},
    entry::{
        MboxEntry,
        append::{MboxEntryAppendItem, MboxEntryAppendOptions},
        copy::MboxEntryCopyOptions,
        get::{MboxEntryGetError, MboxEntryGetOptions},
        r#move::MboxEntryMoveOptions,
        update::{MboxEntryUpdateEdit, MboxEntryUpdateError, MboxEntryUpdateOptions},
    },
    flag::{MboxFlag, MboxFlags, MboxKeyword},
    index::MboxIndex,
    mbox::create::MboxCreateError,
    path::MboxFsPath,
    store::{INBOX, SBD},
};
use log::warn;

use crate::{
    error::{
        ErrorCode, ItemError, existing_mailbox, headerless_message, message_not_found,
        missing_message,
    },
    mbox::{
        cache::MboxCache,
        client::{MboxClient, mbox_error, now, validate_mbox_name},
    },
    unified::email::{
        envelope::{self, Envelope, EnvelopePage, page_follows},
        flag::{Flag, FlagOp, IanaFlag},
        mailbox::{Mailbox, MailboxRole, child_path, renamed_path},
        outcome::Outcome,
        search::{query::SearchEmailsQuery, sort::eval::sort_envelopes},
    },
};

/// The fields the store owns: the flag fields an append writes from its
/// flags, and Thunderbird's, which a flag write keeps in step.
const STORE_FIELDS: [&str; 6] = [
    "Status",
    "X-Status",
    "X-Keywords",
    "X-Mozilla-Status",
    "X-Mozilla-Status2",
    "X-Mozilla-Keys",
];

/// The edits a write makes, by entry id, beside the error of each id it
/// leaves out.
type UpdatePlan = (BTreeMap<String, MboxEntryUpdateEdit>, Vec<ItemError>);

/// The envelopes a read gave, each with its bytes when asked, beside the
/// error of each message holding no header field.
type ReadEnvelopes = (Vec<Envelope>, Vec<ItemError>);

/// Whether a listing keeps an envelope, given the message's bytes when
/// the listing reads them.
type KeepEnvelope<'a> = dyn FnMut(&Envelope, Option<&[u8]>) -> bool + 'a;

impl MboxClient {
    /// Lists the mbox files of the store, the spool as `INBOX`.
    ///
    /// `with_counts` syncs the index of every file, which scans a file the
    /// cache does not know yet; a file whose index cannot be synced is
    /// listed without counts, beside its error.
    pub fn list_mailboxes(&mut self, with_counts: bool) -> Result<Outcome<Vec<Mailbox>>> {
        self.check_root()?;
        let mut mailboxes = Vec::new();
        let mut errors = Vec::new();

        for mbox in self.app.mbox_list_readable(&self.session)? {
            let name = mbox.name.to_string();
            let role =
                (self.session.store.inbox.is_some() && name == INBOX).then_some(MailboxRole::Inbox);

            let (total, unread) = match with_counts {
                false => (None, None),
                true => match self.index(&mbox.path, false) {
                    Ok((index, _)) => {
                        let total = index.messages().count() as u64;
                        let unread = index
                            .messages()
                            .filter(|entry| !entry.flags.contains(&MboxFlag::Seen))
                            .count() as u64;
                        (Some(total), Some(unread))
                    }
                    Err(err) => {
                        let err = err.context("Cannot count the messages of the mailbox");
                        let mut error = ItemError::new(Some(&name), &err);
                        error.code = Some(ErrorCode::MailboxUnreadable);
                        errors.push(error);
                        (None, None)
                    }
                },
            };

            mailboxes.push(Mailbox {
                id: name.clone(),
                name,
                role,
                total,
                unread,
            });
        }

        Ok(Outcome {
            value: mailboxes,
            errors,
        })
    }

    /// Lists envelopes from `mailbox`, sorted by `Date:` descending then
    /// paginated.
    pub fn list_envelopes(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        with_attachment: bool,
    ) -> Result<Vec<Envelope>> {
        self.list_envelopes_counted(mailbox, page, page_size, with_attachment)
            .map(|(listed, _)| listed.value.envelopes)
    }

    /// [`Self::list_envelopes`] beside the mailbox's message count; a
    /// message holding no header field is a first-page item error.
    pub fn list_envelopes_counted(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<(Outcome<EnvelopePage>, Option<u64>)> {
        let path = self.open_mbox(mailbox)?;
        let (mut envelopes, errors) = self.envelopes(&path, false, &mut |_, _| true)?;
        envelopes.sort_by_key(|envelope| std::cmp::Reverse(envelope.date));
        let total = u64::try_from(envelopes.len() + errors.len()).ok();

        let more = page_follows(envelopes.len() as u64, page, page_size);
        let envelopes = paginate(envelopes, page, page_size);

        let listed = Outcome {
            value: EnvelopePage { envelopes, more },
            errors: first_page(errors, page),
        };

        Ok((listed, total))
    }

    /// Searches envelopes in `mailbox`: reads every message, then applies
    /// the unified filter, sort and pagination client-side.
    pub fn search_envelopes(
        &mut self,
        mailbox: &str,
        query: Option<&SearchEmailsQuery>,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<Outcome<EnvelopePage>> {
        let path = self.open_mbox(mailbox)?;
        let searched = query.filter(|query| query.query.is_some());
        let mut keep = |envelope: &Envelope, contents: Option<&[u8]>| match (searched, contents) {
            (Some(query), Some(contents)) => query.matches(contents, &envelope.flags),
            _ => true,
        };
        let (mut hits, errors) = self.envelopes(&path, searched.is_some(), &mut keep)?;

        sort_envelopes(&mut hits, query.and_then(|q| q.sort.as_deref()));

        let more = page_follows(hits.len() as u64, page, page_size);
        let envelopes = paginate(hits, page, page_size);

        Ok(Outcome {
            value: EnvelopePage { envelopes, more },
            errors: first_page(errors, page),
        })
    }

    /// Adds, sets or removes `flags` on `ids` in one rewrite, returning how
    /// many it found beside each unknown id's error; none found writes nothing.
    ///
    /// A set keeps the `O` (old) status, which no unified flag names, so a
    /// read message never turns new again; a seen one is marked old too.
    pub fn store_flags(
        &mut self,
        mailbox: &str,
        ids: &[&str],
        flags: &[Flag],
        op: FlagOp,
    ) -> Result<Outcome<usize>> {
        let path = self.open_mbox(mailbox)?;
        let flags = flags_to_mbox(flags)?;

        let edit = |current: &MboxFlags| {
            let mut next = current.clone();
            match op {
                FlagOp::Add => next.extend(flags.iter().cloned()),
                FlagOp::Remove => {
                    for flag in flags.iter() {
                        next.remove(flag);
                    }
                }
                FlagOp::Set => {
                    next = flags.clone();
                    if current.contains(&MboxFlag::Old) {
                        next.insert(MboxFlag::Old);
                    }
                }
            }
            read_is_old(&mut next);
            next
        };

        self.update(&path, |index| {
            let (entries, errors) = found(index, ids);
            let edits = entries
                .into_iter()
                .map(|entry| {
                    let flags = MboxEntryUpdateEdit::Flags(edit(&entry.flags));
                    (entry.id.clone(), flags)
                })
                .collect();
            Ok((edits, errors))
        })
    }

    /// Rewrites the flags of `ids` through `edit` in one locked rewrite; an
    /// unknown id fails the whole set before any write.
    pub fn edit_flags(
        &mut self,
        path: &MboxFsPath,
        ids: &[&str],
        edit: impl Fn(&MboxFlags) -> MboxFlags,
    ) -> Result<()> {
        self.update(path, |index| {
            require_all(index, ids, path)?;
            let edits = ids
                .iter()
                .filter_map(|id| index.get(id))
                .map(|entry| {
                    let flags = MboxEntryUpdateEdit::Flags(edit(&entry.flags));
                    (entry.id.clone(), flags)
                })
                .collect();
            Ok((edits, Vec::new()))
        })?;
        Ok(())
    }

    /// Reads one message's raw RFC 5322 bytes, unquoted and without the
    /// fields the store owns or mboxcl `Content-Length`, and its flags.
    ///
    /// An index another client made stale is rebuilt and the read retried.
    pub fn get_message(
        &mut self,
        mailbox: &str,
        id: &str,
        seen: bool,
    ) -> Result<(Vec<u8>, BTreeSet<Flag>)> {
        let path = self.open_mbox(mailbox)?;
        let (index, _) = self.index(&path, false)?;
        let flags_of = |entry: &MboxEntry| -> BTreeSet<Flag> {
            entry.flags.iter().filter_map(flag_from_mbox).collect()
        };

        let entry = find(&index, id, &path)?;
        let (contents, mut flags) = match self.read(&path, entry) {
            Err(err) if is_stale(&err) => {
                let (index, _) = self.index(&path, true)?;
                let entry = find(&index, id, &path)?;
                (self.read(&path, entry)?, flags_of(entry))
            }
            result => (result?, flags_of(entry)),
        };
        let contents = strip_store_fields(&contents, self.session.format.has_content_length());

        if seen {
            let seen = Flag::from_iana(IanaFlag::Seen);
            flags.insert(seen.clone());
            self.store_flags(mailbox, &[id], &[seen], FlagOp::Add)?;
        }

        Ok((contents, flags))
    }

    /// Appends `raw` to `mailbox` with `flags`, returning its id.
    pub fn add_message(&mut self, mailbox: &str, flags: &[Flag], raw: Vec<u8>) -> Result<String> {
        let path = self.open_mbox(mailbox)?;
        let mut flags = flags_to_mbox(flags)?;
        read_is_old(&mut flags);
        self.append(&path, flags, raw)
    }

    /// Appends `raw` to the mbox at `path` with `flags` under lock,
    /// returning its id.
    pub fn append(&mut self, path: &MboxFsPath, flags: MboxFlags, raw: Vec<u8>) -> Result<String> {
        let item = MboxEntryAppendItem {
            contents: raw,
            flags,
            ..Default::default()
        };
        let opts = MboxEntryAppendOptions {
            format: self.session.format,
            lock: self.session.lock.clone(),
            scanner: self.session.scanner.clone(),
        };
        let appended = self.app.mbox_entry_append(path, &[item], &opts, now());
        let appended = appended.map_err(mbox_error)?;
        let id = self.appended_ids(path, &appended)?.into_iter().next();
        id.ok_or_else(|| anyhow!("Cannot find the message appended to {path}"))
    }

    /// The ids the synced index of `path` gives the messages `appended` to
    /// it.
    ///
    /// An append knows the content id, not how many copies of the message
    /// the file already holds, which the numbered id needs.
    fn appended_ids(&mut self, path: &MboxFsPath, appended: &[MboxEntry]) -> Result<Vec<String>> {
        let (index, _) = self.index(path, false)?;
        appended
            .iter()
            .map(|appended| {
                index
                    .entries
                    .iter()
                    .find(|entry| entry.offset == appended.offset)
                    .map(|entry| entry.id.clone())
                    .ok_or_else(|| anyhow!("Cannot find the message appended to {path}"))
            })
            .collect()
    }

    /// Appends `ids` of `from` to `to`, returning how many it found beside
    /// each unknown id's error; none found writes nothing.
    pub fn copy_messages(&mut self, from: &str, to: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        Ok(self.copy_message_ids(from, to, ids)?.map(|ids| ids.len()))
    }

    /// Copies like [`Self::copy_messages`], returning the ids of the
    /// copies in `to`, each message found once.
    pub fn copy_message_ids(
        &mut self,
        from: &str,
        to: &str,
        ids: &[&str],
    ) -> Result<Outcome<Vec<String>>> {
        let source = self.open_mbox(from)?;
        let target = self.open_mbox(to)?;
        let (index, _) = self.index(&source, false)?;
        let (entries, errors) = found(&index, ids);
        let entries: Vec<MboxEntry> = entries.into_iter().cloned().collect();
        if entries.is_empty() {
            return Ok(Outcome {
                value: Vec::new(),
                errors,
            });
        }

        let opts = MboxEntryCopyOptions {
            format: self.session.format,
            lock: self.session.lock.clone(),
            scanner: self.session.scanner.clone(),
            chunk_size: self.session.chunk_size,
        };
        let copied = self
            .app
            .mbox_entry_copy(&source, &target, &entries, &opts, now());
        let copied = copied.map_err(mbox_error)?;
        Ok(Outcome {
            value: self.appended_ids(&target, &copied)?,
            errors,
        })
    }

    /// Copies then removes `ids` of `from` into `to`, returning how many it
    /// found beside each unknown id's error; none found writes nothing.
    pub fn move_messages(&mut self, from: &str, to: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        Ok(self.move_message_ids(from, to, ids)?.map(|ids| ids.len()))
    }

    /// Moves like [`Self::move_messages`], returning the ids of the
    /// messages in `to`, each message found once.
    ///
    /// A move onto `from` itself changes nothing, where io-mbox would
    /// append the copy then drop the original, moving it to the file's end.
    pub fn move_message_ids(
        &mut self,
        from: &str,
        to: &str,
        ids: &[&str],
    ) -> Result<Outcome<Vec<String>>> {
        let source = self.open_mbox(from)?;
        let target = self.open_mbox(to)?;
        let (index, mut cache) = self.index(&source, false)?;
        let (entries, errors) = found(&index, ids);
        let entries: Vec<MboxEntry> = entries.into_iter().cloned().collect();
        if entries.is_empty() {
            return Ok(Outcome {
                value: Vec::new(),
                errors,
            });
        }

        if same_mbox(&source, &target) {
            return Ok(Outcome {
                value: entries.into_iter().map(|entry| entry.id).collect(),
                errors,
            });
        }

        let opts = MboxEntryMoveOptions {
            format: self.session.format,
            lock: self.session.lock.clone(),
            scanner: self.session.scanner.clone(),
            chunk_size: self.session.chunk_size,
            temp_dir: self.session.temp_dir.clone(),
            temp_fallback_dir: self.session.temp_fallback_dir.clone(),
        };
        let index = Some(index);
        let moved = self
            .app
            .mbox_entry_move(&source, &target, &entries, index, &opts, now());
        let output = moved.map_err(mbox_error)?;

        cache.index = Some(output.index);
        cache.save(self.cache_dir.as_deref(), &source);
        Ok(Outcome {
            value: self.appended_ids(&target, &output.entries)?,
            errors,
        })
    }

    /// Fails unless the mbox at `path` holds every id of `ids`, for the raw
    /// commands, which act on all of them or none.
    pub fn require_ids(&mut self, path: &MboxFsPath, ids: &[&str]) -> Result<()> {
        let (index, _) = self.index(path, false)?;
        require_all(&index, ids, path)
    }

    /// Permanently removes `ids` of `mailbox`, returning how many it found
    /// beside each unknown id's error; none found writes nothing.
    pub fn delete_messages(&mut self, mailbox: &str, ids: &[&str]) -> Result<Outcome<usize>> {
        let path = self.open_mbox(mailbox)?;

        self.update(&path, |index| {
            let (entries, errors) = found(index, ids);
            let edits = entries
                .into_iter()
                .map(|entry| (entry.id.clone(), MboxEntryUpdateEdit::Remove))
                .collect();
            Ok((edits, errors))
        })
    }

    /// Creates the empty mbox `name` at the top of the store, or under
    /// `parent`, with its parent directories, returning its id, its name.
    ///
    /// Under an mbox file the plain layout refuses, naming `mbox.thunderbird`;
    /// Thunderbird creates a missing parent so children rename with it. An
    /// existing mbox is `mailbox-duplicate`, a directory in its way uncoded.
    pub fn create_mailbox(&mut self, name: &str, parent: Option<&str>) -> Result<String> {
        let name = match parent {
            Some(parent) => child_path(parent, '/', name),
            None => name.to_string(),
        };

        validate_mbox_name(&name, self.session.store.thunderbird)?;

        let components: Vec<&str> = name.split('/').collect();
        for depth in 1..components.len() {
            let parent = components[..depth].join("/");
            let path = self.resolve_name(&parent)?;
            let path = Path::new(path.as_str());

            if self.session.store.thunderbird && !path.exists() {
                let path = MboxFsPath::from(path);
                self.app.mbox_create(&path).map_err(mbox_error)?;
            } else if !self.session.store.thunderbird && path.is_file() {
                bail!(
                    "Cannot create mbox `{name}`: `{parent}` is an mbox file, which holds no mailbox unless `mbox.thunderbird` is set"
                );
            }
        }

        let path = self.resolve_name(&name)?;
        match self.app.mbox_create(&path) {
            Ok(()) => Ok(name),
            Err(err @ MboxClientError::MboxCreate(MboxCreateError::AlreadyExists(_)))
                if Path::new(path.as_str()).is_file() =>
            {
                Err(existing_mailbox(&name, err))
            }
            Err(err) => Err(mbox_error(err)),
        }
    }

    /// Renames the last level of the mbox `mailbox` to `name`, its parent
    /// kept, returning its new id. The target must not exist.
    pub fn rename_mailbox(&mut self, mailbox: &str, name: &str) -> Result<String> {
        let to = renamed_path(mailbox, '/', name);
        self.rename_mbox(mailbox, &to)?;
        Ok(to)
    }

    /// Renames the mbox `from` to the absent `to`, its Thunderbird `.sbd`
    /// following so children keep their parent.
    ///
    /// The spool is refused, and so is a directory, which is no mbox.
    pub fn rename_mbox(&mut self, from: &str, to: &str) -> Result<()> {
        validate_mbox_name(from, self.session.store.thunderbird)?;
        validate_mbox_name(to, self.session.store.thunderbird)?;

        let from_path = self.resolve_mbox(from)?;
        let to_path = self.resolve_name(to)?;
        self.refuse_spool(&from_path, "rename", from)?;
        self.refuse_spool(&to_path, "rename a mailbox to", to)?;
        refuse_dir(&from_path, "rename", from)?;
        let from_sbd = from_path.with_suffix(SBD);
        let to_sbd = to_path.with_suffix(SBD);
        let subtree = self.session.store.thunderbird && Path::new(from_sbd.as_str()).is_dir();

        if subtree && fs::symlink_metadata(to_sbd.as_str()).is_ok() {
            bail!("Cannot rename mbox `{from}` to `{to}`: {to_sbd} already exists");
        }

        self.app
            .mbox_rename(&from_path, &to_path)
            .map_err(mbox_error)?;

        if subtree && let Err(err) = fs::rename(from_sbd.as_str(), to_sbd.as_str()) {
            let back = self.app.mbox_rename(&to_path, &from_path);
            back.map_err(mbox_error)
                .context("Cannot move the renamed mbox back")?;
            return Err(err).with_context(|| format!("Cannot rename {from_sbd} to {to_sbd}"));
        }

        Ok(())
    }

    /// Deletes the mbox `name` and its messages, under lock so no delivery
    /// lands meanwhile.
    ///
    /// Thunderbird refuses one holding others, naming them, and drops its
    /// emptied `.sbd`. The spool and a directory are refused.
    pub fn delete_mailbox(&mut self, name: &str) -> Result<()> {
        validate_mbox_name(name, self.session.store.thunderbird)?;
        let path = self.resolve_mbox(name)?;
        self.refuse_spool(&path, "delete", name)?;
        refuse_dir(&path, "delete", name)?;

        if self.session.store.thunderbird {
            let prefix = format!("{name}/");
            let children: Vec<String> = self
                .app
                .mbox_list_readable(&self.session)?
                .into_iter()
                .map(|mbox| mbox.name.to_string())
                .filter(|child| child.starts_with(&prefix))
                .collect();

            if !children.is_empty() {
                let children = children.join("`, `");
                bail!("Cannot delete mbox `{name}`: it holds `{children}`; delete them first");
            }
        }

        let deleted = self.app.mbox_delete(&path, &self.session.lock, now());
        deleted.map_err(mbox_error)?;

        let sbd = path.with_suffix(SBD);
        if self.session.store.thunderbird
            && let Err(err) = fs::remove_dir(sbd.as_str())
            && err.kind() != io::ErrorKind::NotFound
        {
            warn!("cannot remove {sbd}, left in place: {err}");
        }

        Ok(())
    }

    /// Fails on the `mbox.inbox` spool: the mail system delivers to it, and
    /// IMAP refuses to delete or rename `INBOX` alike.
    fn refuse_spool(&self, path: &MboxFsPath, verb: &str, name: &str) -> Result<()> {
        let Some(spool) = &self.session.store.inbox else {
            return Ok(());
        };

        let same = spool == path
            || matches!(
                (fs::canonicalize(spool.as_str()), fs::canonicalize(path.as_str())),
                (Ok(spool), Ok(path)) if spool == path
            );
        if same {
            bail!(
                "Cannot {verb} `{name}`: it is the spool `mbox.inbox` names, which the mail system delivers to"
            );
        }

        Ok(())
    }

    /// The mailbox marked with `role`: the spool is the inbox, when one is
    /// configured.
    pub fn role_mailbox_id(&self, role: &MailboxRole) -> Option<String> {
        (*role == MailboxRole::Inbox && self.session.store.inbox.is_some())
            .then(|| INBOX.to_string())
    }

    /// Syncs the index of `path`, returning it beside the rest of the
    /// cache.
    fn index(&mut self, path: &MboxFsPath, rebuild: bool) -> Result<(MboxIndex, MboxCache)> {
        let mut cache = self.sync(path, rebuild)?;
        let index = cache.index.take().unwrap_or_default();
        Ok((index, cache))
    }

    /// Reads the message of `entry`, unquoted.
    fn read(&mut self, path: &MboxFsPath, entry: &MboxEntry) -> Result<Vec<u8>, MboxClientError> {
        let opts = MboxEntryGetOptions {
            format: self.session.format,
            scanner: self.session.scanner.clone(),
            chunk_size: self.session.chunk_size,
        };
        let message = self.app.mbox_entry_get(path, entry, &opts)?;
        Ok(message.contents)
    }

    /// Applies `plan`'s edits to `path` under lock, caching the new index
    /// and returning how many were edited; no edit writes nothing.
    ///
    /// An update finding the index stale, another client having rewritten
    /// the file meanwhile, rebuilds it and starts over once.
    fn update(
        &mut self,
        path: &MboxFsPath,
        plan: impl Fn(&MboxIndex) -> Result<UpdatePlan>,
    ) -> Result<Outcome<usize>> {
        match self.update_once(path, &plan, false) {
            Err(err) if err.downcast_ref().is_some_and(is_stale) => {
                self.update_once(path, &plan, true)
            }
            result => result,
        }
    }

    /// One pass of [`Self::update`], over the index rebuilt from scratch
    /// when `rebuild`, the file then being scanned whole under the lock.
    fn update_once(
        &mut self,
        path: &MboxFsPath,
        plan: &impl Fn(&MboxIndex) -> Result<UpdatePlan>,
        rebuild: bool,
    ) -> Result<Outcome<usize>> {
        let (index, mut cache) = self.index(path, rebuild)?;
        let (edits, errors) = plan(&index)?;
        let count = edits.len();
        if count == 0 {
            return Ok(Outcome { value: 0, errors });
        }

        let opts = MboxEntryUpdateOptions {
            lock: self.session.lock.clone(),
            scanner: self.session.scanner.clone(),
            chunk_size: self.session.chunk_size,
            temp_dir: self.session.temp_dir.clone(),
            temp_fallback_dir: self.session.temp_fallback_dir.clone(),
        };
        let index = (!rebuild).then_some(index);
        let updated = self
            .app
            .mbox_entry_update(path, &edits, index, &opts, now());
        let output = updated.map_err(mbox_error)?;

        cache.index = Some(output.index);
        cache.save(self.cache_dir.as_deref(), path);
        Ok(Outcome {
            value: count,
            errors,
        })
    }

    /// The envelopes `keep` keeps in file order, pseudo message aside,
    /// beside the error of each message holding no header field.
    ///
    /// With `contents`, `keep` gets one message's bytes at a time. Flags
    /// come from the fresh index; a stale one, rewritten by another client,
    /// is rebuilt and the read starts over once.
    fn envelopes(
        &mut self,
        path: &MboxFsPath,
        contents: bool,
        keep: &mut KeepEnvelope,
    ) -> Result<ReadEnvelopes> {
        match self.envelopes_once(path, contents, false, keep) {
            Err(err) if err.downcast_ref().is_some_and(is_stale) => {
                self.envelopes_once(path, contents, true, keep)
            }
            result => result,
        }
    }

    /// One pass of [`Self::envelopes`], over the index rebuilt from
    /// scratch when `rebuild`.
    fn envelopes_once(
        &mut self,
        path: &MboxFsPath,
        contents: bool,
        rebuild: bool,
        keep: &mut KeepEnvelope,
    ) -> Result<ReadEnvelopes> {
        let (index, mut cache) = self.index(path, rebuild)?;
        let mut envelopes = Vec::new();
        let mut errors = Vec::new();
        let mut parsed = false;

        for entry in index.messages() {
            let cached = cache.envelopes.get(&entry.id).cloned();
            let bytes = match (&cached, contents) {
                (Some(_), false) => None,
                _ => Some(self.read(path, entry)?),
            };

            let envelope = match cached {
                Some(envelope) => envelope,
                None => {
                    let envelope = envelope_from(bytes.as_deref().unwrap_or_default());
                    cache.envelopes.insert(entry.id.clone(), envelope.clone());
                    parsed = true;
                    envelope
                }
            };

            let Some(mut envelope) = envelope else {
                errors.push(headerless_message(&entry.id));
                continue;
            };

            envelope.id = entry.id.clone();
            envelope.flags = entry.flags.iter().filter_map(flag_from_mbox).collect();
            if keep(&envelope, bytes.as_deref()) {
                envelopes.push(envelope);
            }
        }

        if parsed {
            cache.index = Some(index);
            cache.save(self.cache_dir.as_deref(), path);
        }

        Ok((envelopes, errors))
    }
}

/// Whether `a` and `b` name one mbox file, however spelled (a name, an
/// absolute path, a link).
fn same_mbox(a: &MboxFsPath, b: &MboxFsPath) -> bool {
    if a == b {
        return true;
    }

    match (fs::canonicalize(a.as_str()), fs::canonicalize(b.as_str())) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn refuse_dir(path: &MboxFsPath, verb: &str, name: &str) -> Result<()> {
    if Path::new(path.as_str()).is_dir() {
        bail!("Cannot {verb} `{name}`: it is a directory holding mailboxes, not an mbox");
    }
    Ok(())
}

/// Whether a read or an update failed on an entry another client moved.
fn is_stale(err: &MboxClientError) -> bool {
    matches!(
        err,
        MboxClientError::EntryGet(MboxEntryGetError::Stale(_))
            | MboxClientError::EntryUpdate(MboxEntryUpdateError::Stale(_))
    )
}

/// Finds the entry `id` names in `index`.
fn find<'a>(index: &'a MboxIndex, id: &str, path: &MboxFsPath) -> Result<&'a MboxEntry> {
    index
        .get(id)
        .filter(|entry| !entry.pseudo)
        .ok_or_else(|| message_not_found(format!("Message `{id}` not found in mbox {path}")))
}

/// Fails with `message-not-found` unless `index` holds every id of
/// `ids`, naming each unknown one, before any write.
fn require_all(index: &MboxIndex, ids: &[&str], path: &MboxFsPath) -> Result<()> {
    let mut missing: Vec<&str> = Vec::new();
    for id in ids {
        if find(index, id, path).is_err() && !missing.contains(id) {
            missing.push(id);
        }
    }

    if !missing.is_empty() {
        let missing = missing.join("`, `");
        return Err(message_not_found(format!(
            "No message changed: `{missing}` not found in mbox {path}"
        )));
    }

    Ok(())
}

/// The entries of `index` among `ids`, each once, in the order given,
/// beside the error of each unknown id.
fn found<'a>(index: &'a MboxIndex, ids: &[&str]) -> (Vec<&'a MboxEntry>, Vec<ItemError>) {
    let mut seen = BTreeSet::new();
    let mut found = Vec::with_capacity(ids.len());
    let mut errors = Vec::new();

    for id in ids {
        match index.get(id) {
            Some(entry) if !entry.pseudo => {
                if seen.insert(entry.id.as_str()) {
                    found.push(entry);
                }
            }
            _ => errors.push(missing_message(id)),
        }
    }

    (found, errors)
}

/// Strips the flag fields, and `Content-Length` when `content_length`
/// (mboxcl, whose append writes its own), from a stored message.
fn strip_store_fields(contents: &[u8], content_length: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(contents.len());
    let mut dropping = false;
    let mut lines = contents.split_inclusive(|b| *b == b'\n');

    for line in lines.by_ref() {
        if line == b"\n" || line == b"\r\n" {
            out.extend_from_slice(line);
            break;
        }

        if !matches!(line.first(), Some(b' ' | b'\t')) {
            let name = line.split(|b| *b == b':').next().unwrap_or_default();
            dropping = STORE_FIELDS
                .iter()
                .any(|field| name.eq_ignore_ascii_case(field.as_bytes()))
                || (content_length && name.eq_ignore_ascii_case(b"Content-Length"));
        }

        if !dropping {
            out.extend_from_slice(line);
        }
    }

    for line in lines {
        out.extend_from_slice(line);
    }

    out
}

/// Parses a message into an [`Envelope`], id and flags left for the index
/// to fill; `None` for one holding no header field.
fn envelope_from(contents: &[u8]) -> Option<Envelope> {
    envelope::from_raw(contents, true)
}

/// Maps a unified [`Flag`] to an [`MboxFlag`]; a flag with no `Status`
/// or `X-Status` letter goes to `X-Keywords`.
///
/// A keyword `X-Keywords` would not give back is refused.
fn flag_to_mbox(flag: &Flag) -> Result<MboxFlag> {
    let flag = match flag.iana() {
        Some(IanaFlag::Seen) => MboxFlag::Seen,
        Some(IanaFlag::Answered) => MboxFlag::Answered,
        Some(IanaFlag::Flagged) => MboxFlag::Flagged,
        Some(IanaFlag::Draft) => MboxFlag::Draft,
        Some(IanaFlag::Deleted) => MboxFlag::Deleted,
        Some(_) | None => MboxFlag::Keyword(MboxKeyword::new(flag.raw())?),
    };
    Ok(flag)
}

/// Marks a seen message old too, as mutt writes `Status: RO`: GNU mail
/// still lists a message whose `Status` lacks the `O` as new.
fn read_is_old(flags: &mut MboxFlags) {
    if flags.contains(&MboxFlag::Seen) {
        flags.insert(MboxFlag::Old);
    }
}

/// Shared flag slice to [`MboxFlags`].
fn flags_to_mbox(flags: &[Flag]) -> Result<MboxFlags> {
    flags.iter().map(flag_to_mbox).collect()
}

/// Maps an [`MboxFlag`] to a unified [`Flag`], the inverse of
/// [`flag_to_mbox`]. `O` (old) has no unified counterpart.
fn flag_from_mbox(flag: &MboxFlag) -> Option<Flag> {
    let flag = match flag {
        MboxFlag::Seen => Flag::from_iana(IanaFlag::Seen),
        MboxFlag::Answered => Flag::from_iana(IanaFlag::Answered),
        MboxFlag::Flagged => Flag::from_iana(IanaFlag::Flagged),
        MboxFlag::Draft => Flag::from_iana(IanaFlag::Draft),
        MboxFlag::Deleted => Flag::from_iana(IanaFlag::Deleted),
        MboxFlag::Keyword(keyword) => Flag::from_raw(keyword.as_str()),
        MboxFlag::Old => return None,
    };
    Some(flag)
}

/// `errors` on a listing's first page only, so a later page does not
/// repeat them.
fn first_page(errors: Vec<ItemError>, page: Option<u32>) -> Vec<ItemError> {
    match page.unwrap_or(1) > 1 {
        true => Vec::new(),
        false => errors,
    }
}

/// 1-indexed in-memory pagination; `page_size = None` returns the full
/// slice; size 0 or a page past the end returns empty.
fn paginate<T>(items: Vec<T>, page: Option<u32>, page_size: Option<u32>) -> Vec<T> {
    let Some(size) = page_size else {
        return items;
    };
    if size == 0 {
        return Vec::new();
    }
    let page = page.unwrap_or(1).max(1);
    let skip = ((page - 1) as usize).saturating_mul(size as usize);
    if skip >= items.len() {
        return Vec::new();
    }
    items.into_iter().skip(skip).take(size as usize).collect()
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::config::mbox::{MboxConfig, MboxFormatConfig, MboxLockConfig};

    /// Reads `text` as pimdir SEARCH §8, then an optional ` sort:<order>`,
    /// at 2026-11-21T12:00:00Z in UTC.
    fn search_query(text: &str) -> SearchEmailsQuery {
        use clap::ValueEnum;
        use io_pimdir::search::query::PimdirQuery;
        use jiff::tz::TimeZone;

        use crate::unified::email::search::query::SearchEmailsOrder;

        let (text, order) = match text
            .rsplit_once(" sort:")
            .or(text.strip_prefix("sort:").map(|o| ("", o)))
        {
            Some((text, order)) => (
                text,
                Some(SearchEmailsOrder::from_str(order, false).unwrap()),
            ),
            None => (text, None),
        };
        let query = match text.trim().is_empty() {
            true => None,
            false => Some(PimdirQuery::parse(text).unwrap()),
        };
        SearchEmailsQuery::new(query, order, 1_795_262_400, TimeZone::UTC).unwrap()
    }

    const MESSAGE: &[u8] = b"From: a@x.org\nSubject: hi\nMessage-ID: <1@x>\n\nbody\n";

    /// A client over a fresh root, with no cache and no dotlock.
    fn client(format: MboxFormatConfig, thunderbird: bool) -> (TempDir, MboxClient) {
        let root = tempfile::tempdir().unwrap();
        let mut client = MboxClient::new(MboxConfig {
            root: root.path().to_path_buf(),
            inbox: None,
            format,
            thunderbird,
            lock: MboxLockConfig {
                dotlock: false,
                fcntl: true,
                timeout: Some(1),
            },
        });
        client.cache_dir = None;
        (root, client)
    }

    /// The names of the mailboxes of `client`.
    fn names(client: &mut MboxClient) -> Vec<String> {
        let mailboxes = client.list_mailboxes(false).unwrap().value;
        mailboxes.into_iter().map(|mailbox| mailbox.name).collect()
    }

    #[test]
    fn unknown_and_repeated_ids_are_neither_acted_on_nor_counted() {
        let (_root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        client.create_mailbox("A", None).unwrap();
        client.create_mailbox("B", None).unwrap();
        let id = client.add_message("A", &[], MESSAGE.to_vec()).unwrap();
        let flagged = [Flag::from_iana(IanaFlag::Flagged)];

        let count = client.store_flags("A", &["nope"], &flagged, FlagOp::Add);
        assert_eq!(count.unwrap().value, 0);
        let count = client.store_flags("A", &[&id, "nope", &id], &flagged, FlagOp::Add);
        assert_eq!(count.unwrap().value, 1);

        assert_eq!(client.copy_messages("A", "B", &["nope"]).unwrap().value, 0);
        assert_eq!(
            client.copy_messages("A", "B", &[&id, &id]).unwrap().value,
            1
        );
        assert_eq!(
            client.list_envelopes("B", None, None, false).unwrap().len(),
            1
        );

        assert_eq!(client.move_messages("A", "B", &["nope"]).unwrap().value, 0);
        assert_eq!(client.delete_messages("A", &["nope"]).unwrap().value, 0);
        assert_eq!(
            client.list_envelopes("A", None, None, false).unwrap().len(),
            1
        );

        assert_eq!(
            client
                .delete_messages("B", &[&id, "nope", &id])
                .unwrap()
                .value,
            1
        );
        assert!(
            client
                .list_envelopes("B", None, None, false)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_read_leaves_out_the_fields_the_store_writes() {
        for format in [MboxFormatConfig::Mboxcl, MboxFormatConfig::Mboxcl2] {
            let (_root, mut client) = client(format, false);
            client.create_mailbox("A", None).unwrap();
            let flags = [
                Flag::from_iana(IanaFlag::Seen),
                Flag::from_iana(IanaFlag::Flagged),
                Flag::from_raw("work"),
            ];
            let id = client.add_message("A", &flags, MESSAGE.to_vec()).unwrap();

            assert_eq!(client.get_message("A", &id, false).unwrap().0, MESSAGE);
        }
    }

    #[test]
    fn only_the_store_fields_are_stripped() {
        let stored = b"Status: RO\nSubject: x\nX-Keywords: a\n  b\nContent-Length: 5\nLines: 1\n\nStatus: body\n";

        assert_eq!(
            strip_store_fields(stored, true),
            b"Subject: x\nLines: 1\n\nStatus: body\n"
        );
        assert_eq!(
            strip_store_fields(stored, false),
            b"Subject: x\nContent-Length: 5\nLines: 1\n\nStatus: body\n"
        );
    }

    #[test]
    fn a_thunderbird_rename_moves_the_children() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, true);
        client.create_mailbox("P", None).unwrap();
        client.create_mailbox("Kid", Some("P")).unwrap();
        client.add_message("P/Kid", &[], MESSAGE.to_vec()).unwrap();

        assert_eq!(client.rename_mailbox("P", "Q").unwrap(), "Q");

        assert_eq!(names(&mut client), ["Q", "Q/Kid"]);
        assert!(!root.path().join("P.sbd").exists());
        assert_eq!(
            client
                .list_envelopes("Q/Kid", None, None, false)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_thunderbird_rename_keeps_a_target_subtree() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, true);
        client.create_mailbox("P", None).unwrap();
        client.create_mailbox("Kid", Some("P")).unwrap();
        fs::create_dir(root.path().join("Q.sbd")).unwrap();

        let err = client.rename_mailbox("P", "Q").unwrap_err().to_string();
        assert!(err.contains("Q.sbd already exists"), "{err}");
        assert_eq!(names(&mut client), ["P", "P/Kid"]);
    }

    #[test]
    fn a_thunderbird_delete_refuses_a_parent() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, true);
        client.create_mailbox("P", None).unwrap();
        client.create_mailbox("Kid", Some("P")).unwrap();

        let err = client.delete_mailbox("P").unwrap_err().to_string();
        assert!(err.contains("it holds `P/Kid`"), "{err}");
        assert_eq!(names(&mut client), ["P", "P/Kid"]);

        client.delete_mailbox("P/Kid").unwrap();
        client.delete_mailbox("P").unwrap();
        assert!(names(&mut client).is_empty());
        assert!(!root.path().join("P.sbd").exists());
    }

    #[test]
    fn a_plain_mbox_file_holds_no_mailbox() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        client.create_mailbox("A", None).unwrap();

        let err = client.create_mailbox("Sub", Some("A")).unwrap_err();
        assert!(err.to_string().contains("mbox.thunderbird"), "{err}");
        assert!(root.path().join("A").is_file());

        assert_eq!(
            client.create_mailbox("rust", Some("lists")).unwrap(),
            "lists/rust"
        );
    }

    #[test]
    fn a_missing_root_is_no_empty_store() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        drop(root);

        let err = client.list_mailboxes(false).unwrap_err().to_string();
        assert!(err.contains("does not exist"), "{err}");
    }

    #[test]
    fn mbox_flags_round_trip_through_the_shared_flag() {
        let flags = [
            MboxFlag::Seen,
            MboxFlag::Answered,
            MboxFlag::Flagged,
            MboxFlag::Draft,
            MboxFlag::Deleted,
            MboxFlag::Keyword(MboxKeyword::new("NonJunk").unwrap()),
            MboxFlag::Keyword(MboxKeyword::new("$Junk").unwrap()),
        ];

        for flag in flags {
            let unified = flag_from_mbox(&flag).unwrap();
            assert_eq!(flag_to_mbox(&unified).unwrap(), flag);
        }

        assert_eq!(flag_from_mbox(&MboxFlag::Old), None);
    }

    #[test]
    fn a_keyword_the_file_would_not_give_back_is_refused() {
        let (_root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        client.create_mailbox("A", None).unwrap();
        let id = client.add_message("A", &[], MESSAGE.to_vec()).unwrap();

        for keyword in ["two words", "a,b", "line\nbreak"] {
            let flags = [Flag::from_raw(keyword)];
            assert!(
                client
                    .store_flags("A", &[&id], &flags, FlagOp::Add)
                    .is_err()
            );
            assert!(client.add_message("A", &flags, MESSAGE.to_vec()).is_err());
        }

        let envelopes = client.list_envelopes("A", None, None, false).unwrap();
        assert_eq!(envelopes.len(), 1);
        assert!(envelopes[0].flags.is_empty());
    }

    #[test]
    fn a_seen_message_is_old() {
        let mut flags = MboxFlags::from_iter([MboxFlag::Seen]);
        read_is_old(&mut flags);
        assert!(flags.contains(&MboxFlag::Old));

        let mut flags = MboxFlags::from_iter([MboxFlag::Flagged]);
        read_is_old(&mut flags);
        assert!(!flags.contains(&MboxFlag::Old));
    }

    #[test]
    fn envelopes_come_from_the_headers() {
        let envelope = envelope_from(
            b"Subject: Hi\r\nFrom: A <a@x.org>\r\nMessage-ID: <1@x>\r\nIn-Reply-To: <0@x>\r\n\r\nbody",
        )
        .unwrap();

        assert_eq!(envelope.subject.as_deref(), Some("Hi"));
        assert_eq!(envelope.from[0].email, "a@x.org");
        assert_eq!(envelope.message_id.as_deref(), Some("1@x"));
        assert_eq!(envelope.in_reply_to, ["0@x"]);
        assert_eq!(envelope.has_attachment, Some(false));
    }

    #[test]
    fn the_spool_is_neither_deleted_nor_renamed() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        let spool = root.path().join("spool.mbox");
        fs::write(&spool, b"").unwrap();
        client.session.store.inbox = Some(MboxFsPath::from(spool.as_path()));
        client.add_message("INBOX", &[], MESSAGE.to_vec()).unwrap();
        client.create_mailbox("A", None).unwrap();

        for name in ["INBOX", "inbox"] {
            let err = client.delete_mailbox(name).unwrap_err().to_string();
            assert!(err.contains("`mbox.inbox`"), "{err}");
            let err = client.rename_mbox(name, "Moved").unwrap_err().to_string();
            assert!(err.contains("`mbox.inbox`"), "{err}");
        }
        assert!(client.rename_mailbox("A", "INBOX").is_err());
        assert!(client.delete_mailbox(spool.to_str().unwrap()).is_err());

        let inbox = client.list_envelopes("INBOX", None, None, false).unwrap();
        assert_eq!(inbox.len(), 1);
        assert_eq!(names(&mut client), ["A", "INBOX"]);
    }

    #[test]
    fn a_listing_rebuilds_a_stale_index_once() {
        let (_root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        let cache_dir = tempfile::tempdir().unwrap();
        client.cache_dir = Some(cache_dir.path().to_path_buf());
        client.create_mailbox("A", None).unwrap();
        client.add_message("A", &[], MESSAGE.to_vec()).unwrap();
        let other = b"From: b@x.org\nSubject: two\n\nbody two\n";
        client.add_message("A", &[], other.to_vec()).unwrap();

        let path = client.resolve_mbox("A").unwrap();
        let mut cache = MboxCache::load(client.cache_dir.as_deref(), &path);
        let index = cache.index.as_mut().unwrap();
        index.entries[0].len -= 1;
        cache.save(client.cache_dir.as_deref(), &path);

        let query = search_query("body:body");
        let hits = client.search_envelopes("A", Some(&query), None, None, false);
        assert_eq!(hits.unwrap().value.envelopes.len(), 2);
    }

    #[test]
    fn a_write_rebuilds_a_stale_index_once() {
        let (_root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        let cache_dir = tempfile::tempdir().unwrap();
        client.cache_dir = Some(cache_dir.path().to_path_buf());
        client.create_mailbox("A", None).unwrap();
        let first = client.add_message("A", &[], MESSAGE.to_vec()).unwrap();
        let other = b"From: b@x.org\nSubject: two\n\nbody two\n";
        let second = client.add_message("A", &[], other.to_vec()).unwrap();
        let path = client.resolve_mbox("A").unwrap();

        let cache_dir = client.cache_dir.clone();
        let move_an_entry = || {
            let mut cache = MboxCache::load(cache_dir.as_deref(), &path);
            let index = cache.index.as_mut().unwrap();
            index.entries[0].len -= 1;
            index.entries[1].offset -= 1;
            cache.save(cache_dir.as_deref(), &path);
        };

        move_an_entry();
        let flagged = [Flag::from_iana(IanaFlag::Flagged)];
        let count = client.store_flags("A", &[&first, &second], &flagged, FlagOp::Add);
        assert_eq!(count.unwrap().value, 2);

        let envelopes = client.list_envelopes("A", None, None, false).unwrap();
        assert!(envelopes.iter().all(|envelope| envelope.flags.len() == 1));

        move_an_entry();
        assert_eq!(client.delete_messages("A", &[&second]).unwrap().value, 1);

        let envelopes = client.list_envelopes("A", None, None, false).unwrap();
        assert_eq!(envelopes.len(), 1);
        assert_eq!(envelopes[0].id, first);
    }

    #[test]
    fn copies_report_the_ids_they_get_in_the_target() {
        let (_root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        client.create_mailbox("A", None).unwrap();
        client.create_mailbox("B", None).unwrap();
        let id = client.add_message("A", &[], MESSAGE.to_vec()).unwrap();
        client.add_message("B", &[], MESSAGE.to_vec()).unwrap();

        let ids = client
            .copy_message_ids("A", "B", &[&id, &id])
            .unwrap()
            .value;
        assert_eq!(ids, [format!("{id}-2")]);
        let ids = client
            .move_message_ids("A", "B", &[&id, &id])
            .unwrap()
            .value;
        assert_eq!(ids, [format!("{id}-3")]);
    }

    #[test]
    fn names_a_listing_hides_and_directories_are_refused() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        for name in [".hidden", "Y.msf", "Z.lock"] {
            assert!(client.create_mailbox(name, None).is_err(), "{name}");
        }

        client.create_mailbox("Leaf", Some("dir")).unwrap();
        let err = client.delete_mailbox("dir").unwrap_err().to_string();
        assert!(err.contains("directory"), "{err}");
        let err = client.rename_mbox("dir", "newdir").unwrap_err().to_string();
        assert!(err.contains("directory"), "{err}");
        assert!(root.path().join("dir/Leaf").is_file());
    }

    #[test]
    fn a_thunderbird_child_gets_its_parent() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, true);
        assert!(client.create_mailbox("X.sbd", None).is_err());

        client.create_mailbox("Ghost/Kid", None).unwrap();
        assert!(root.path().join("Ghost").is_file());
        assert_eq!(names(&mut client), ["Ghost", "Ghost/Kid"]);
        client.rename_mailbox("Ghost", "G2").unwrap();
        assert_eq!(names(&mut client), ["G2", "G2/Kid"]);
    }

    /// An existing mbox is refused `mailbox-duplicate` and left as it was;
    /// a directory in the way is no mailbox, refused uncoded.
    #[test]
    fn an_existing_mbox_is_not_created_again() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        client.create_mailbox("A", None).unwrap();
        client.add_message("A", &[], MESSAGE.to_vec()).unwrap();
        client.create_mailbox("Kid", Some("dir")).unwrap();
        let before = fs::read(root.path().join("A")).unwrap();

        for (name, parent, path) in [("A", None, "A"), ("Kid", Some("dir"), "dir/Kid")] {
            let err = client.create_mailbox(name, parent).unwrap_err();
            let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
            assert_eq!(code, Some(ErrorCode::MailboxDuplicate), "{err:#}");
            let sentence = format!("Cannot create mailbox `{path}`: it exists already");
            assert_eq!(err.to_string(), sentence);
        }
        assert_eq!(fs::read(root.path().join("A")).unwrap(), before);

        let err = client.create_mailbox("dir", None).unwrap_err();
        assert_eq!(pimalaya_cli::error::code_of::<ErrorCode>(&err), None);
    }

    #[test]
    fn a_read_leaves_out_the_thunderbird_fields() {
        let (root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        let stored = b"From - Mon Jan  1 00:00:00 2024\nX-Mozilla-Status: 0001\nX-Mozilla-Status2: 00000000\nX-Mozilla-Keys: $label1\nFrom: a@x.org\nSubject: hi\nMessage-ID: <1@x>\n\nbody\n";
        fs::write(root.path().join("T"), stored).unwrap();
        let id = client.list_envelopes("T", None, None, false).unwrap()[0]
            .id
            .clone();

        assert_eq!(client.get_message("T", &id, false).unwrap().0, MESSAGE);

        let seen = [Flag::from_iana(IanaFlag::Seen)];
        client
            .store_flags("T", &[&id], &seen, FlagOp::Remove)
            .unwrap();
        let stored = fs::read_to_string(root.path().join("T")).unwrap();
        assert!(stored.contains("X-Mozilla-Status: 0000\n"), "{stored}");
    }
}
