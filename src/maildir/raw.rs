//! # Maildir raw
//!
//! [`MaildirRaw`], what every Maildir-specific subcommand works on: the
//! store of io-maildir's binding, the one the unified commands open, and
//! the lookups the subcommands share, over io-maildir's coroutines.

use std::{
    collections::HashSet,
    path::{Component, Path},
};

use anyhow::{Result, bail};
use io_free::run::Run;
use io_maildir::{
    entry::locate_many::maildir_entry_locate_many,
    maildir::{
        Maildir,
        resolve::{maildir_inbox, maildir_resolve},
    },
    pim::MaildirPimBackend,
};

use crate::{
    app::App,
    error::{mailbox_not_found, message_not_found},
};

/// The Maildir store a subcommand works on: the binding's, and the App
/// its operations run on.
pub struct MaildirRaw<'a> {
    /// The catalogue the operations run on.
    pub app: &'a mut App<'static>,
    /// The store, its layout and how its entries read.
    pub pim: &'a MaildirPimBackend,
}

impl MaildirRaw<'_> {
    /// Opens the Maildir a command's argument names, as the unified
    /// commands resolve a mailbox, a missing one `mailbox-not-found`.
    pub fn resolve(&mut self, mailbox: &Path) -> Result<Maildir> {
        let (mailbox, store) = (mailbox.to_string_lossy(), &self.pim.store);
        match self.app.run(|io| maildir_resolve(io, store, &mailbox)) {
            Ok(maildir) => Ok(maildir),
            Err(err) if err.is_not_found() => Err(mailbox_not_found(err.to_string())),
            Err(err) => Err(err.into()),
        }
    }

    /// The name, relative to the root, of the Maildir argument `mailbox`,
    /// empty for the root itself, refused outside the store.
    pub fn logical(&self, mailbox: &Path) -> Result<String> {
        Ok(self.pim.store.logical(&mailbox.to_string_lossy())?)
    }

    /// A Maildir's shown name, its path relative to the root whatever the
    /// layout; the root lists as the listing names it.
    pub fn name(&mut self, maildir: &Maildir) -> String {
        let store = &self.pim.store;
        match store.relative_name(maildir) {
            name if name.is_empty() => {
                let inbox = self.app.run(|io| maildir_inbox(io, store));
                let inbox = inbox.ok().flatten();
                store.root_name(inbox.as_ref()).to_owned()
            }
            name => name,
        }
    }

    /// Whether `maildir` is the store root.
    pub fn is_root(&self, maildir: &Maildir) -> bool {
        let name = self.pim.store.relative(maildir.path());
        name.is_some_and(|name| name.is_empty())
    }

    /// The ids of `ids`, each entry once, all checked before any write: one
    /// unknown id refuses the whole set, naming the unknown ones.
    pub fn found_all<'a>(&mut self, maildir: &Maildir, ids: &[&'a str]) -> Result<Vec<&'a str>> {
        let located = self
            .app
            .run(|io| maildir_entry_locate_many(io, maildir, ids))?;
        let (mut paths, mut unknown) = (HashSet::new(), HashSet::new());
        let (mut found, mut missing) = (Vec::with_capacity(ids.len()), Vec::new());

        for id in ids {
            match located.get(*id) {
                Some(entry) if paths.insert(entry.path.clone()) => found.push(*id),
                Some(_) => (),
                None if unknown.insert(*id) => missing.push(*id),
                None => (),
            }
        }

        if !missing.is_empty() {
            let missing = missing.join("`, `");
            let maildir = self.name(maildir);
            return Err(message_not_found(format!(
                "No message changed: `{missing}` not found in Maildir `{maildir}`"
            )));
        }

        Ok(found)
    }
}

/// Rejects a folder name empty, absolute, with a `..`, or naming the root,
/// so no folder operation escapes the store nor acts on all of it.
pub fn validate_maildir_name(name: &Path) -> Result<()> {
    if name.as_os_str().is_empty() {
        bail!("Maildir folder name must not be empty");
    }

    if name.is_absolute() || name.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!(
            "Invalid Maildir folder `{}`: it must be relative and must not contain `..`",
            name.display()
        );
    }

    if !name.components().any(|c| matches!(c, Component::Normal(_))) {
        bail!(
            "Invalid Maildir folder `{}`: it names the store root",
            name.display()
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use anyhow::Result;
    use io_maildir::{maildir::Maildir, pim::MaildirPimBackend};
    use tempfile::tempdir;

    use super::{MaildirRaw, validate_maildir_name};
    use crate::{
        app::App,
        config::maildir::{MaildirConfig, MaildirLayoutConfig},
        error::ErrorCode,
        pim::maildir_backend,
    };

    /// The binding of the store at `root`.
    fn backend(root: &Path, layout: MaildirLayoutConfig) -> MaildirPimBackend {
        maildir_backend(MaildirConfig {
            root: root.to_path_buf(),
            keywords: Default::default(),
            layout,
        })
    }

    /// Makes the empty Maildir at `path`.
    fn maildir_at(path: &Path) {
        for subdir in ["cur", "new", "tmp"] {
            fs::create_dir_all(path.join(subdir)).unwrap();
        }
    }

    /// The id of the Maildir `mailbox` names: its path on disk.
    fn id(raw: &mut MaildirRaw, mailbox: &str) -> Result<String> {
        let maildir = raw.resolve(Path::new(mailbox))?;
        Ok(maildir.path().to_string())
    }

    #[test]
    fn accepts_plain_and_nested_names() {
        assert!(validate_maildir_name(Path::new("Archive")).is_ok());
        assert!(validate_maildir_name(Path::new("Archive/2024")).is_ok());
    }

    #[test]
    fn rejects_empty_absolute_parent_dir_and_the_root() {
        for name in ["", "/etc", "../foo", "a/../../b", ".", "./", "./."] {
            assert!(validate_maildir_name(Path::new(name)).is_err(), "{name}");
        }
    }

    #[test]
    fn mailbox_name_is_relative_to_the_root() {
        let pim = backend(Path::new("/mail"), MaildirLayoutConfig::Fs);
        let mut raw = MaildirRaw {
            app: &mut App::local(),
            pim: &pim,
        };

        let mut name = |path: &str| raw.name(&Maildir::from(path));
        assert_eq!(name("/mail/Archive"), "Archive");
        assert_eq!(name("/mail/[Gmail]/Archive"), "[Gmail]/Archive");
    }

    #[test]
    fn every_spelling_of_a_maildir_resolves_to_one_id() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        maildir_at(root);
        maildir_at(&root.join("Trash"));
        let pim = backend(root, MaildirLayoutConfig::Fs);
        let mut raw = MaildirRaw {
            app: &mut App::local(),
            pim: &pim,
        };

        let trash = root.join("Trash").to_string_lossy().into_owned();
        let spellings = ["Trash", "Trash/", "./Trash", &trash, &format!("{trash}/")];
        for spelling in spellings {
            assert_eq!(id(&mut raw, spelling).unwrap(), trash, "{spelling}");
        }

        let root_id = root.to_string_lossy().into_owned();
        for spelling in [".", "", "./", "INBOX", "inbox", &root_id] {
            assert_eq!(id(&mut raw, spelling).unwrap(), root_id, "{spelling}");
        }

        assert!(id(&mut raw, "../x").is_err());
        assert!(id(&mut raw, "/elsewhere/Trash").is_err());
    }

    #[test]
    fn the_root_lists_as_the_inbox_and_resolves_back() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("store2");
        maildir_at(&root);
        let pim = backend(&root, MaildirLayoutConfig::Fs);
        let mut raw = MaildirRaw {
            app: &mut App::local(),
            pim: &pim,
        };

        let root_maildir = raw.resolve(Path::new(".")).unwrap();
        let name = raw.name(&root_maildir);
        assert_eq!(name, "INBOX");
        let inbox = raw.resolve(Path::new(&name)).unwrap();
        assert!(raw.is_root(&inbox));

        maildir_at(&root.join("Inbox"));
        let root_maildir = raw.resolve(Path::new("")).unwrap();
        assert_eq!(raw.name(&root_maildir), ".");
        let inbox = raw.resolve(Path::new("inbox")).unwrap();
        assert!(!raw.is_root(&inbox));
        assert!(raw.name(&inbox).eq_ignore_ascii_case("Inbox"));
    }

    #[test]
    fn a_missing_mailbox_is_coded() {
        let dir = tempdir().unwrap();
        let pim = backend(dir.path(), MaildirLayoutConfig::Fs);
        let mut raw = MaildirRaw {
            app: &mut App::local(),
            pim: &pim,
        };

        let err = raw.resolve(Path::new("Missing")).unwrap_err();
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MailboxNotFound));
        assert_eq!(err.to_string(), "Maildir mailbox `Missing` not found");
    }

    #[test]
    fn a_maildir_plus_plus_store_names_its_folders_by_path() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        maildir_at(root);
        maildir_at(&root.join(".Sent"));
        maildir_at(&root.join(".Lists.rust"));
        let pim = backend(root, MaildirLayoutConfig::MaildirPlusPlus);
        let mut raw = MaildirRaw {
            app: &mut App::local(),
            pim: &pim,
        };

        let rust = root.join(".Lists.rust").to_string_lossy().into_owned();
        assert_eq!(id(&mut raw, "Lists/rust").unwrap(), rust);
        assert_eq!(id(&mut raw, ".Lists.rust").unwrap(), rust);
        assert_eq!(id(&mut raw, &rust).unwrap(), rust);
        let maildir = raw.resolve(Path::new(".Lists.rust")).unwrap();
        assert_eq!(raw.name(&maildir), "Lists/rust");
    }

    #[test]
    fn the_raw_lookup_refuses_a_set_holding_an_unknown_id() {
        let dir = tempdir().unwrap();
        maildir_at(&dir.path().join("A"));
        let id = "0.hi";
        let message = dir.path().join("A/cur").join(id);
        fs::write(message, b"Subject: Hi\r\n\r\nbody").unwrap();
        let pim = backend(dir.path(), MaildirLayoutConfig::Fs);
        let mut raw = MaildirRaw {
            app: &mut App::local(),
            pim: &pim,
        };
        let maildir = raw.resolve(Path::new("A")).unwrap();

        let err = raw.found_all(&maildir, &[id, "nope", id]).unwrap_err();
        let code = pimalaya_cli::error::code_of::<ErrorCode>(&err);
        assert_eq!(code, Some(ErrorCode::MessageNotFound));
        assert!(err.to_string().contains("`nope`"), "{err}");

        assert_eq!(raw.found_all(&maildir, &[id, id]).unwrap(), [id]);
    }
}
