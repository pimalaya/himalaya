//! # Maildir backend
//!
//! The Maildir adapter of the unified client, glue over the
//! [`MaildirClient`] it runs on.
//!
//! Each method takes and returns the CLI's own [`crate::unified::email`]
//! types, so the work here is converting between those and io-maildir's.

use std::{collections::HashSet, path::Path};

use crate::{
    error::{ErrorCode, ItemError, headerless_message, message_not_found},
    maildir::client::MaildirClient,
    unified::email::{
        envelope::{self, Envelope, EnvelopePage, page_follows},
        flag::{Flag, IanaFlag},
        mailbox::{Mailbox, MailboxRole},
        outcome::Outcome,
        search::{query::SearchEmailsQuery, sort::eval::sort_envelopes},
    },
};
use anyhow::Result;
use io_maildir::{
    client::MaildirRun,
    entry::{MaildirEntry, MaildirFullEntry, read::MaildirUnreadableEntry},
    flag::MaildirFlag,
    maildir::Maildir,
};

/// The most message files a Maildir listing holds read at once.
const READ_CHUNK: usize = 64;

impl MaildirClient {
    /// Lists every Maildir under the root by name, the inbox marked with its
    /// role; an unreadable folder is an item error.
    ///
    /// `with_counts` is ignored: Maildir does not surface counts cheaply.
    pub fn list_mailboxes(&mut self, _with_counts: bool) -> Result<Outcome<Vec<Mailbox>>> {
        self.ensure_root()?;

        let inbox = self.inbox().map(|inbox| inbox.path().to_string());
        let listing = self.app.maildir_list(&self.session)?;
        let mut mailboxes: Vec<Mailbox> = listing
            .maildirs
            .into_iter()
            .map(|maildir| mailbox_from(self, maildir))
            .map(|mut mailbox| {
                if inbox.as_ref() == Some(&mailbox.id) {
                    mailbox.role = Some(MailboxRole::Inbox);
                }
                mailbox
            })
            .collect();
        mailboxes.sort_by(|a, b| a.name.cmp(&b.name));

        let errors = listing
            .unreadable
            .into_iter()
            .map(|folder| ItemError {
                id: Some(folder.path.to_string()),
                code: Some(ErrorCode::MailboxUnreadable),
                error: String::from("Cannot read the Maildir folder"),
                sources: vec![folder.error.to_string()],
            })
            .collect();

        Ok(Outcome {
            value: mailboxes,
            errors,
        })
    }

    /// Lists envelopes of `mailbox` by `Date:` descending, paginated; a file
    /// unreadable or holding no header field is a first-page item error.
    pub fn list_envelopes(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        with_attachment: bool,
    ) -> Result<Outcome<Vec<Envelope>>> {
        self.list_envelopes_counted(mailbox, page, page_size, with_attachment)
            .map(|(listed, _)| listed.map(|page| page.envelopes))
    }

    /// Lists envelopes as [`Self::list_envelopes`] does, beside how many
    /// messages the mailbox holds: the entries the listing read.
    pub fn list_envelopes_counted(
        &mut self,
        mailbox: &str,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<(Outcome<EnvelopePage>, Option<u64>)> {
        let maildir = self.resolve_maildir(Path::new(mailbox))?;
        let entries: Vec<_> = self.app.maildir_entry_list(&maildir)?.into_iter().collect();
        let total = u64::try_from(entries.len()).ok();
        let mut envelopes = Vec::new();
        let mut headerless = Vec::new();

        let unreadable =
            self.visit_entries(&maildir, &entries, |entry| {
                match envelope_from_entry(entry) {
                    Some(envelope) => envelopes.push(envelope),
                    None => headerless.push(entry.id().unwrap_or_default().to_owned()),
                }
            })?;

        envelopes.sort_by_key(|envelope| std::cmp::Reverse(envelope.date));

        let more = page_follows(envelopes.len() as u64, page, page_size);
        let envelopes = paginate(envelopes, page, page_size);

        let listed = Outcome {
            value: EnvelopePage { envelopes, more },
            errors: entry_errors(unreadable, headerless, page),
        };

        Ok((listed, total))
    }

    /// Searches envelopes of `mailbox` client-side, body clauses reusing the
    /// already-read message bytes.
    pub fn search_envelopes(
        &mut self,
        mailbox: &str,
        query: Option<&SearchEmailsQuery>,
        page: Option<u32>,
        page_size: Option<u32>,
        _with_attachment: bool,
    ) -> Result<Outcome<EnvelopePage>> {
        let maildir = self.resolve_maildir(Path::new(mailbox))?;
        let entries: Vec<_> = self.app.maildir_entry_list(&maildir)?.into_iter().collect();
        let mut hits: Vec<Envelope> = Vec::new();
        let mut headerless = Vec::new();

        let unreadable = self.visit_entries(&maildir, &entries, |full| {
            let Some(envelope) = envelope_from_entry(full) else {
                headerless.push(full.id().unwrap_or_default().to_owned());
                return;
            };
            let keep = match query {
                Some(query) => query.matches(full.contents(), &envelope.flags),
                None => true,
            };
            if keep {
                hits.push(envelope);
            }
        })?;

        sort_envelopes(&mut hits, query.and_then(|q| q.sort.as_deref()));

        let more = page_follows(hits.len() as u64, page, page_size);
        let envelopes = paginate(hits, page, page_size);

        Ok(Outcome {
            value: EnvelopePage { envelopes, more },
            errors: entry_errors(unreadable, headerless, page),
        })
    }

    /// Reads `entries` [`READ_CHUNK`] files at a time into `visit`, so a
    /// listing holds a chunk, never the mailbox; returns the unreadable ones.
    fn visit_entries(
        &mut self,
        maildir: &Maildir,
        entries: &[MaildirEntry],
        mut visit: impl FnMut(&MaildirFullEntry),
    ) -> Result<Vec<MaildirUnreadableEntry>> {
        let mut unreadable = Vec::new();

        for chunk in entries.chunks(READ_CHUNK) {
            let read = self
                .app
                .maildir_entry_read_readable(&self.session, maildir, chunk)?;
            read.entries.iter().for_each(&mut visit);
            unreadable.extend(read.unreadable);
        }

        Ok(unreadable)
    }

    /// The path of `maildir` relative to the root, empty for the root,
    /// which io-maildir resolves names by.
    pub fn relative_name(&self, maildir: &Maildir) -> String {
        self.session
            .store
            .relative(maildir.path())
            .map(|name| name.to_string())
            .unwrap_or_default()
    }

    /// The ids of `ids`, each entry once, all checked before any write: one
    /// unknown id refuses the whole set, naming the unknown ones.
    pub fn found_all<'a>(&mut self, maildir: &Maildir, ids: &[&'a str]) -> Result<Vec<&'a str>> {
        let (found, missing) = self.locate_all(maildir, ids)?;

        if !missing.is_empty() {
            let missing = missing.join("`, `");
            let maildir = self.mailbox_name(maildir);
            return Err(message_not_found(format!(
                "No message changed: `{missing}` not found in Maildir `{maildir}`"
            )));
        }

        Ok(found)
    }

    /// Splits `ids` into the ones `maildir` holds, each entry once, and
    /// the unknown ones.
    fn locate_all<'a>(
        &mut self,
        maildir: &Maildir,
        ids: &[&'a str],
    ) -> Result<(Vec<&'a str>, Vec<&'a str>)> {
        let located = self.app.maildir_entry_locate_many(maildir, ids)?;
        let mut paths = HashSet::new();
        let mut unknown = HashSet::new();
        let mut found = Vec::with_capacity(ids.len());
        let mut missing = Vec::new();

        for id in ids {
            match located.get(*id) {
                Some(entry) if paths.insert(entry.path.clone()) => found.push(*id),
                Some(_) => (),
                None if unknown.insert(*id) => missing.push(*id),
                None => (),
            }
        }

        Ok((found, missing))
    }
}

/// Converts one [`Maildir`] into the unified [`Mailbox`] shape: `id` is
/// the on-disk path, `name` the [`MaildirClient::mailbox_name`].
fn mailbox_from(client: &mut MaildirClient, maildir: Maildir) -> Mailbox {
    Mailbox {
        name: client.mailbox_name(&maildir),
        id: maildir.path().to_string(),
        role: None,
        total: None,
        unread: None,
    }
}

/// Folds a fully-read Maildir entry into a unified [`Envelope`], `None` for
/// a file holding no header field.
fn envelope_from_entry(entry: &MaildirFullEntry) -> Option<Envelope> {
    Some(Envelope {
        id: entry.id().unwrap_or_default().to_string(),
        flags: entry.flags().iter().map(flag_from_maildir).collect(),
        ..envelope::from_raw(entry.contents(), true)?
    })
}

/// Maps a [`MaildirFlag`] to a unified [`Flag`].
fn flag_from_maildir(flag: &MaildirFlag) -> Flag {
    match flag {
        MaildirFlag::Seen => Flag::from_iana(IanaFlag::Seen),
        MaildirFlag::Replied => Flag::from_iana(IanaFlag::Answered),
        MaildirFlag::Flagged => Flag::from_iana(IanaFlag::Flagged),
        MaildirFlag::Draft => Flag::from_iana(IanaFlag::Draft),
        MaildirFlag::Trashed => Flag::from_iana(IanaFlag::Deleted),
        MaildirFlag::Passed => Flag::from_iana(IanaFlag::Forwarded),
        MaildirFlag::Keyword(keyword) => Flag::from_raw(keyword),
    }
}

/// The item errors of unreadable then headerless entries, on the first
/// page only so a later page does not repeat them.
fn entry_errors(
    unreadable: Vec<MaildirUnreadableEntry>,
    headerless: Vec<String>,
    page: Option<u32>,
) -> Vec<ItemError> {
    if page.unwrap_or(1) > 1 {
        return Vec::new();
    }

    let unreadable = unreadable.into_iter().map(|unreadable| ItemError {
        id: unreadable.entry.id().map(String::from),
        code: Some(ErrorCode::MessageUnreadable),
        error: String::from("Cannot read the message file"),
        sources: vec![unreadable.error.to_string()],
    });

    unreadable
        .chain(headerless.iter().map(|id| headerless_message(id)))
        .collect()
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
    use std::fs;

    use io_maildir::{entry::MaildirEntry, path::MaildirFsPath};
    use tempfile::tempdir;

    use super::*;
    use crate::{config::maildir::MaildirConfig, error::ErrorCode};

    fn entry(name: &str, contents: &[u8]) -> MaildirFullEntry {
        let entry = MaildirEntry::from_path(MaildirFsPath::new(name));
        MaildirFullEntry::from((entry, contents.to_vec()))
    }

    /// Makes the empty Maildir `name` under the store at `root`.
    fn maildir(root: &Path, name: &str) {
        for subdir in ["cur", "new", "tmp"] {
            fs::create_dir_all(root.join(name).join(subdir)).unwrap();
        }
    }

    /// Writes the message file `name` in the Maildir `A` under `root`,
    /// returning its id.
    fn add(root: &Path, name: &str, contents: &[u8]) -> String {
        fs::write(root.join("A/cur").join(name), contents).unwrap();
        name.to_string()
    }

    /// A client over a fresh store holding the Maildir `A` with one
    /// message, returning its id.
    fn fixture() -> (tempfile::TempDir, MaildirClient, String) {
        let dir = tempdir().unwrap();
        let client = MaildirClient::new(MaildirConfig {
            root: dir.path().to_path_buf(),
            keywords: Default::default(),
            layout: Default::default(),
        });
        maildir(dir.path(), "A");
        let id = add(dir.path(), "0.hi", b"Subject: Hi\r\n\r\nbody");
        (dir, client, id)
    }

    #[test]
    fn a_store_with_dovecot_files_lists_and_a_missing_root_fails() {
        let (dir, mut client, _) = fixture();
        fs::write(dir.path().join("A/dovecot-uidlist"), b"").unwrap();
        fs::write(dir.path().join("A/dovecot-keywords"), b"").unwrap();

        let names: Vec<_> = client
            .list_mailboxes(false)
            .unwrap()
            .value
            .into_iter()
            .map(|mailbox| mailbox.name)
            .collect();
        assert_eq!(names, ["A"]);

        let mut missing = MaildirClient::new(MaildirConfig {
            root: dir.path().join("missing"),
            keywords: Default::default(),
            layout: Default::default(),
        });
        let err = missing.list_mailboxes(false).unwrap_err().to_string();
        assert!(err.contains("does not exist"), "{err}");
    }

    #[test]
    fn a_page_counts_the_whole_mailbox() {
        let (dir, mut client, _) = fixture();
        add(dir.path(), "1.two", b"Subject: Two\r\n\r\nbody");

        let (page, total) = client
            .list_envelopes_counted("A", Some(1), Some(1), false)
            .unwrap();

        assert_eq!(page.value.envelopes.len(), 1);
        assert!(page.value.more);
        assert_eq!(total, Some(2));

        let (page, _) = client
            .list_envelopes_counted("A", Some(2), Some(1), false)
            .unwrap();

        assert_eq!(page.value.envelopes.len(), 1);
        assert!(!page.value.more);
    }

    #[test]
    fn the_raw_lookup_refuses_a_set_holding_an_unknown_id() {
        let (_dir, mut client, id) = fixture();
        let maildir = client.resolve_maildir(Path::new("A")).unwrap();

        let err = client.found_all(&maildir, &[&id, "nope", &id]).unwrap_err();
        let code = pimalaya_cli::error::code_of::<crate::error::ErrorCode>(&err);
        assert_eq!(code, Some(crate::error::ErrorCode::MessageNotFound));
        assert!(err.to_string().contains("`nope`"), "{err}");

        assert_eq!(client.found_all(&maildir, &[&id, &id]).unwrap(), [&id]);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_message_is_an_item_error_of_the_first_page() {
        use std::os::unix::fs::PermissionsExt;

        let (dir, mut client, _) = fixture();
        let locked = add(dir.path(), "1.locked", b"Subject: Locked\r\n\r\nbody");
        let path = dir.path().join("A/cur").join(&locked);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();

        if fs::read(&path).is_ok() {
            return;
        }

        let listed = client.list_envelopes("A", None, None, false);
        let searched = client.search_envelopes("A", None, None, None, false);
        let second = client.list_envelopes("A", Some(2), Some(1), false);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        let searched = searched.unwrap().map(|page| page.envelopes);
        for outcome in [listed.unwrap(), searched] {
            assert_eq!(outcome.value.len(), 1);
            let [error] = outcome.errors.as_slice() else {
                panic!("{:?}", outcome.errors);
            };
            assert_eq!(error.id.as_deref(), Some(locked.as_str()));
            assert_eq!(error.code, Some(ErrorCode::MessageUnreadable));
        }

        assert!(second.unwrap().errors.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_folder_is_an_item_error() {
        use std::os::unix::fs::PermissionsExt;

        let (dir, mut client, _) = fixture();
        let locked = dir.path().join("Locked");
        for subdir in ["cur", "new", "tmp"] {
            fs::create_dir_all(locked.join(subdir)).unwrap();
        }
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        if fs::read_dir(&locked).is_ok() {
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }

        let outcome = client.list_mailboxes(false);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let outcome = outcome.unwrap();

        let names: Vec<_> = outcome.value.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["A"]);
        let [error] = outcome.errors.as_slice() else {
            panic!("{:?}", outcome.errors);
        };
        let id = error.id.as_deref().unwrap();
        assert!(id.ends_with("Locked"), "{id}");
        assert_eq!(error.code, Some(ErrorCode::MailboxUnreadable));
    }

    #[test]
    fn a_keyword_spelled_like_an_iana_flag_keeps_its_wire_spelling() {
        let flag = flag_from_maildir(&MaildirFlag::keyword("$Junk"));

        assert_eq!(flag.raw(), "$Junk");
        assert_eq!(flag.iana(), Some(IanaFlag::Junk));
    }

    #[test]
    fn a_custom_keyword_carries_no_iana_flag() {
        let flag = flag_from_maildir(&MaildirFlag::keyword("NonJunk"));

        assert_eq!(flag.raw(), "NonJunk");
        assert_eq!(flag.iana(), None);
    }

    #[test]
    fn the_envelope_carries_the_flags_the_entry_was_read_with() {
        let entry = entry(
            "/m/cur/1614632942.M1P2.host:2,RS",
            b"Subject: Hi\r\nFrom: a@x.org\r\n\r\nbody",
        );
        let envelope = envelope_from_entry(&entry).unwrap();
        let raws: Vec<&str> = envelope.flags.iter().map(Flag::raw).collect();

        assert_eq!(envelope.subject.as_deref(), Some("Hi"));
        assert_eq!(raws, ["\\Seen", "\\Answered"]);
    }

    /// A file holding no header field is a first-page `message-unreadable`
    /// error out of the rows, as an unreadable file is.
    #[test]
    fn a_file_holding_no_header_field_is_an_item_error_of_the_first_page() {
        let (dir, mut client, _) = fixture();
        let files: [(&str, &[u8]); 4] = [
            ("1.empty", b""),
            ("2.bytes", b"\x00\x01\xff\xfe"),
            ("3.text", b"no header here\nsecond line\n"),
            ("4.colon", b"\x01\xfe a: b\n\x7f\n"),
        ];
        for (name, contents) in files {
            fs::write(dir.path().join("A/cur").join(name), contents).unwrap();
        }

        let listed = client.list_envelopes("A", None, None, false).unwrap();
        let searched = client.search_envelopes("A", None, None, None, false);
        let searched = searched.unwrap().map(|page| page.envelopes);
        let second = client.list_envelopes("A", Some(2), Some(1), false);

        for outcome in [listed, searched] {
            let subjects: Vec<&str> = outcome
                .value
                .iter()
                .map(|e| e.subject.as_deref().unwrap_or_default())
                .collect();
            assert_eq!(subjects, ["Hi"]);

            let mut ids: Vec<&str> = outcome
                .errors
                .iter()
                .map(|error| error.id.as_deref().unwrap())
                .collect();
            ids.sort();
            assert_eq!(ids, ["1.empty", "2.bytes", "3.text", "4.colon"]);
            for error in &outcome.errors {
                assert_eq!(error.code, Some(ErrorCode::MessageUnreadable));
            }
        }

        assert!(second.unwrap().errors.is_empty());
    }
}
