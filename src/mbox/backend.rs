//! # mbox backend
//!
//! The mbox writes of the raw `mbox` commands, glue over the
//! [`MboxClient`] they run on.
//!
//! A mailbox is one mbox file and a message is addressed by its io-mbox
//! content id, which no client's flag write changes. Every operation first
//! syncs the index through [`crate::mbox::cache`].

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use anyhow::{Result, anyhow};
use io_mbox::{
    client::{MboxRun, error::MboxClientError},
    entry::{
        MboxEntry,
        append::{MboxEntryAppendItem, MboxEntryAppendOptions},
        copy::MboxEntryCopyOptions,
        get::MboxEntryGetError,
        r#move::MboxEntryMoveOptions,
        update::{MboxEntryUpdateEdit, MboxEntryUpdateError, MboxEntryUpdateOptions},
    },
    flag::MboxFlags,
    index::MboxIndex,
    path::MboxFsPath,
};

use crate::{
    error::{ItemError, message_not_found, missing_message},
    mbox::{
        cache::MboxCache,
        client::{MboxClient, mbox_error, now},
    },
    unified::email::outcome::Outcome,
};

/// The edits a write makes, by entry id, beside the error of each id it
/// leaves out.
type UpdatePlan = (BTreeMap<String, MboxEntryUpdateEdit>, Vec<ItemError>);

impl MboxClient {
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

    /// Appends `ids` of `from` to `to`, returning the ids of the copies in
    /// `to`, each message found once, beside each unknown id's error.
    ///
    /// None found writes nothing.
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

    /// Copies then removes `ids` of `from` into `to`, returning the ids of
    /// the messages in `to` (each found once) beside each unknown id's error.
    ///
    /// None found writes nothing. A move onto `from` itself changes
    /// nothing, where io-mbox would append the copy then drop the original,
    /// moving it to the file's end.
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

    /// Syncs the index of `path`, returning it beside the rest of the
    /// cache.
    fn index(&mut self, path: &MboxFsPath, rebuild: bool) -> Result<(MboxIndex, MboxCache)> {
        let mut cache = self.sync(path, rebuild)?;
        let index = cache.index.take().unwrap_or_default();
        Ok((index, cache))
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

#[cfg(test)]
mod tests {
    use io_free::run::Run;
    use io_pim::mail::mailbox::PimMailboxCreate;
    use tempfile::TempDir;

    use super::*;
    use crate::config::mbox::{MboxConfig, MboxFormatConfig, MboxLockConfig};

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

    /// Creates the mbox `name`, under `parent` when given.
    fn create(client: &mut MboxClient, name: &str, parent: Option<&str>) {
        let mut mbox = client.pim();
        let created = client.app.run(|io| mbox.mailbox_create(io, name, parent));
        created.unwrap();
    }

    /// Appends `raw` to the mbox `mailbox`, flagless, returning its id.
    fn add(client: &mut MboxClient, mailbox: &str, raw: &[u8]) -> String {
        let path = client.resolve_mbox(mailbox).unwrap();
        client
            .append(&path, MboxFlags::default(), raw.to_vec())
            .unwrap()
    }

    #[test]
    fn copies_report_the_ids_they_get_in_the_target() {
        let (_root, mut client) = client(MboxFormatConfig::Mboxrd, false);
        create(&mut client, "A", None);
        create(&mut client, "B", None);
        let id = add(&mut client, "A", MESSAGE);
        add(&mut client, "B", MESSAGE);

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
}
