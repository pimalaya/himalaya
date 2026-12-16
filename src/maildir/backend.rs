//! # Maildir backend
//!
//! The Maildir listing `account check` walks and the lookups of the raw
//! `maildir` commands, glue over the [`MaildirClient`] they run on.

use std::collections::HashSet;

use crate::{
    error::{ErrorCode, ItemError, message_not_found},
    maildir::client::MaildirClient,
    unified::email::{
        mailbox::{Mailbox, MailboxRole},
        outcome::Outcome,
    },
};
use anyhow::Result;
use io_maildir::{client::MaildirRun, maildir::Maildir};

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

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use tempfile::tempdir;

    use super::*;
    use crate::config::maildir::MaildirConfig;

    /// Makes the empty Maildir `name` under the store at `root`.
    fn maildir(root: &Path, name: &str) {
        for subdir in ["cur", "new", "tmp"] {
            fs::create_dir_all(root.join(name).join(subdir)).unwrap();
        }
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
        let id = String::from("0.hi");
        fs::write(
            dir.path().join("A/cur").join(&id),
            b"Subject: Hi\r\n\r\nbody",
        )
        .unwrap();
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
    fn the_raw_lookup_refuses_a_set_holding_an_unknown_id() {
        let (_dir, mut client, id) = fixture();
        let maildir = client.resolve_maildir(Path::new("A")).unwrap();

        let err = client.found_all(&maildir, &[&id, "nope", &id]).unwrap_err();
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MessageNotFound));
        assert!(err.to_string().contains("`nope`"), "{err}");

        assert_eq!(client.found_all(&maildir, &[&id, &id]).unwrap(), [&id]);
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
}
