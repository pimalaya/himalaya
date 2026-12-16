//! The Maildir binding, as io-maildir would hold it: it depends on the
//! contract and on the io-* crates only. Its configuration is io-maildir's
//! own `MaildirStore`.

use std::cmp::Reverse;

use chrono::{FixedOffset, TimeZone};
use io_free::io::Io;
use io_maildir::{
    coroutine::MaildirIo,
    entry::{
        MaildirUnique, list::maildir_entry_list, read::maildir_entry_read_readable,
        store::maildir_entry_store,
    },
    flag::MaildirFlag,
    maildir::{
        MaildirSubdir,
        list::maildir_list,
        resolve::{MaildirResolveError, maildir_inbox, maildir_resolve, maildir_root_check},
    },
    options::MaildirOptions,
    store::MaildirStore,
};
use mime::{
    header::marker::{DATE, FROM, IN_REPLY_TO, MESSAGE_ID, TO},
    tree::{body::MimeBodyNode, cst::MimeCst, entity::MimeEntity},
    value::address::{MimeAddressList, MimeMailbox},
};

use crate::pim::{
    PimAddress, PimEnvelope, PimEnvelopeList, PimEnvelopes, PimError, PimErrorCode, PimFlag,
    PimFlagIana, PimMailbox, PimMailboxList, PimMailboxRole, PimMailboxes, PimMessageAdd, Result,
    pim_flags, pim_header_decode, pim_media_type, pim_message_id, pim_part_is_protocol,
    pim_part_marks_attachment,
};

/// The Maildir backend: a store and how its entries read (the custom
/// keywords), no session.
pub struct MaildirBackend {
    pub store: MaildirStore,
    pub options: MaildirOptions,
}

impl<V: MaildirIo> PimMailboxList<V> for MaildirBackend {
    /// Every Maildir under the root sorted by name, the root named after
    /// the inbox, no counts; an unreadable folder is an item error.
    async fn mailbox_list(&mut self, io: Io<V>, _counts: bool) -> Result<PimMailboxes> {
        let store = &self.store;
        maildir_root_check(io, store).await.map_err(backend)?;
        let inbox = maildir_inbox(io, store).await.map_err(backend)?;
        let root_name = store.root_name(inbox.as_ref());
        let listing = maildir_list(io, store).await.map_err(backend)?;

        let mut mailboxes: Vec<PimMailbox> = listing
            .maildirs
            .iter()
            .map(|maildir| PimMailbox {
                id: maildir.path().to_string(),
                name: match store.relative_name(maildir) {
                    name if name.is_empty() => root_name.to_string(),
                    name => name,
                },
                role: (inbox.as_ref() == Some(maildir)).then_some(PimMailboxRole::Inbox),
                total: None,
                unread: None,
            })
            .collect();
        mailboxes.sort_by(|a, b| a.name.cmp(&b.name));

        let errors = listing.unreadable.into_iter().map(|folder| {
            let err = PimError {
                code: PimErrorCode::MailboxUnreadable,
                text: String::from("Cannot read the Maildir folder"),
                sources: vec![folder.error.to_string()],
            };
            (Some(folder.path.to_string()), err)
        });

        let errors = errors.collect();
        Ok(PimMailboxes { mailboxes, errors })
    }
}

impl<V: MaildirIo> PimEnvelopeList<V> for MaildirBackend {
    /// Every message file read, 64 at a time, sorted by `Date:` most
    /// recent first (undated last, ties in path order), paged in memory,
    /// the total counting every file. An unreadable file then one holding
    /// no header field are item errors of the first page. Every envelope
    /// tells whether its message holds an attachment.
    async fn envelope_list(
        &mut self,
        io: Io<V>,
        mailbox: &str,
        page: u32,
        size: Option<u32>,
        _attachment: bool,
    ) -> Result<PimEnvelopes> {
        let maildir = maildir_resolve(io, &self.store, mailbox).await;
        let maildir = maildir.map_err(resolve)?;
        let entries = maildir_entry_list(io, &maildir).await;
        let entries = Vec::from_iter(entries.map_err(failed)?);
        let (mut envelopes, mut errors, mut headerless) = (Vec::new(), Vec::new(), Vec::new());

        for chunk in entries.chunks(64) {
            let read = maildir_entry_read_readable(io, &maildir, chunk, &self.options).await;
            let read = read.map_err(failed)?;

            for entry in &read.entries {
                let id = entry.id().unwrap_or_default().to_string();
                match envelope(entry.contents()) {
                    None => headerless.push(id),
                    Some(envelope) => envelopes.push(PimEnvelope {
                        id,
                        flags: pim_flags(entry.flags().iter().map(flag)),
                        ..envelope
                    }),
                }
            }

            for unreadable in read.unreadable {
                let err = PimError {
                    code: PimErrorCode::MessageUnreadable,
                    text: String::from("Cannot read the message file"),
                    sources: vec![unreadable.error.to_string()],
                };
                errors.push((unreadable.entry.id().map(String::from), err));
            }
        }

        for id in headerless {
            let text = "Cannot parse the message: it holds no header field";
            let err = PimError::new(PimErrorCode::MessageUnreadable, text);
            errors.push((Some(id), err));
        }

        if page > 1 {
            errors.clear();
        }

        envelopes.sort_by_key(|envelope| Reverse(envelope.date));
        let count = envelopes.len() as u64;
        let more = size.is_some_and(|size| u64::from(page) * u64::from(size) < count);

        if let Some(size) = size {
            let skip = (page.max(1) - 1) as usize * size as usize;
            envelopes = envelopes
                .into_iter()
                .skip(skip)
                .take(size as usize)
                .collect();
        }

        let total = Some(entries.len() as u64);
        Ok(PimEnvelopes {
            envelopes,
            more,
            total,
            errors,
        })
    }
}

impl<V: MaildirIo> PimMessageAdd<V> for MaildirBackend {
    /// Delivers the message to `cur/` of the Maildir the name resolves to,
    /// its flags in its file name, a keyword kept as the options say; its
    /// id the unique name it got.
    async fn message_add(
        &mut self,
        io: Io<V>,
        mailbox: &str,
        message: &[u8],
        flags: &[PimFlag],
    ) -> Result<Option<String>> {
        let maildir = maildir_resolve(io, &self.store, mailbox).await;
        let maildir = maildir.map_err(resolve)?;
        let flags = flags.iter().map(|flag| match flag.iana {
            Some(PimFlagIana::Seen) => MaildirFlag::Seen,
            Some(PimFlagIana::Answered) => MaildirFlag::Replied,
            Some(PimFlagIana::Flagged) => MaildirFlag::Flagged,
            Some(PimFlagIana::Draft) => MaildirFlag::Draft,
            Some(PimFlagIana::Deleted) => MaildirFlag::Trashed,
            Some(PimFlagIana::Forwarded) => MaildirFlag::Passed,
            _ => MaildirFlag::Keyword(flag.raw.clone()),
        });
        let (flags, contents) = (flags.collect(), message.to_vec());
        let (cur, unique) = (MaildirSubdir::Cur, MaildirUnique::draw());
        let store =
            maildir_entry_store(io, &maildir, cur, &flags, contents, &self.options, &unique);
        Ok(Some(store.await.map_err(failed)?.id))
    }
}

/// The envelope of a raw message, its id and flags left to the caller,
/// `None` when it holds no header field (RFC 5322 section 2.2).
fn envelope(raw: &[u8]) -> Option<PimEnvelope> {
    let message = MimeCst::parse(raw);
    let root = &message.root;
    let ftext =
        |name: &[u8]| !name.is_empty() && name.iter().all(|b| matches!(b, 33..=57 | 59..=126));

    if !root.header.fields().any(|field| ftext(field.name())) {
        return None;
    }

    let addresses = |list: Option<MimeAddressList>| {
        let Some(list) = list else {
            return Vec::new();
        };
        let address = |mailbox: &MimeMailbox| {
            let email = mailbox.address.clone().filter(|email| !email.is_empty())?;
            let name = mailbox.name.clone();
            Some(PimAddress { name, email })
        };
        list.mailboxes().filter_map(address).collect()
    };
    let ids = |ids: Option<Vec<String>>| {
        let ids = ids.unwrap_or_default();
        Vec::from_iter(ids.iter().filter_map(|id| pim_message_id(id)))
    };
    let date = root.header::<DATE>().filter(|date| date.is_valid());
    let date = date.and_then(|date| {
        let offset = FixedOffset::east_opt(i32::from(date.offset) * 60)?;
        offset.timestamp_opt(date.to_unix_seconds(), 0).single()
    });
    let subject = root
        .header
        .get("Subject")
        .map(|field| pim_header_decode(field.value()));

    Some(PimEnvelope {
        message_id: ids(root.header::<MESSAGE_ID>()).into_iter().next(),
        in_reply_to: ids(root.header::<IN_REPLY_TO>()),
        subject: subject.filter(|subject| !subject.is_empty()),
        from: addresses(root.header::<FROM>()),
        to: addresses(root.header::<TO>()),
        date,
        size: Some(raw.len() as u64),
        has_attachment: Some(has_attachment(root, false)),
        ..Default::default()
    })
}

/// Whether a part, or a leaf under it, marks its message as holding an
/// attachment, an attached message being a leaf.
fn has_attachment(part: &MimeEntity, protocol: bool) -> bool {
    let mime = match part.header.get("Content-Type") {
        Some(field) => {
            let value = String::from_utf8_lossy(field.value());
            let media = value.split(';').next().unwrap_or_default();
            let (kind, subtype) = media.split_once('/').unwrap_or_default();
            pim_media_type(kind.trim().as_bytes(), subtype.trim().as_bytes())
        }
        None => match &part.body {
            MimeBodyNode::Message(_) => String::from("message/rfc822"),
            _ => String::from("text/plain"),
        },
    };

    let MimeBodyNode::Multipart(multipart) = &part.body else {
        let disposition = part.disposition().map(|disposition| disposition.kind);
        let content_id = part.header.get("Content-ID").is_some_and(|field| {
            let id = String::from_utf8_lossy(field.value());
            let id = id.trim().strip_prefix('<').unwrap_or(id.trim());
            !id.strip_suffix('>').unwrap_or(id).trim().is_empty()
        });
        let disposition = disposition.as_deref().map(str::as_bytes);
        return pim_part_marks_attachment(&mime, disposition, content_id, protocol);
    };

    let subtype = mime.strip_prefix("multipart/").unwrap_or_default();
    let mut parts = multipart.parts.iter().enumerate();
    parts.any(|(index, part)| {
        let protocol = pim_part_is_protocol(subtype.as_bytes(), index + 1);
        has_attachment(&part.entity, protocol)
    })
}

/// The flag of a Maildir letter, the keyword it stands for in its
/// canonical spelling; a custom keyword as spelled.
fn flag(flag: &MaildirFlag) -> PimFlag {
    PimFlag::from_iana(match flag {
        MaildirFlag::Seen => PimFlagIana::Seen,
        MaildirFlag::Replied => PimFlagIana::Answered,
        MaildirFlag::Flagged => PimFlagIana::Flagged,
        MaildirFlag::Draft => PimFlagIana::Draft,
        MaildirFlag::Trashed => PimFlagIana::Deleted,
        MaildirFlag::Passed => PimFlagIana::Forwarded,
        MaildirFlag::Keyword(keyword) => return PimFlag::from_raw(keyword.clone()),
    })
}

/// A mailbox argument no Maildir answers to, under `mailbox-not-found`.
fn resolve(err: MaildirResolveError) -> PimError {
    match err.is_not_found() {
        true => PimError::caused(PimErrorCode::MailboxNotFound, &err),
        false => failed(err),
    }
}

/// A coroutine failure, under `backend`, its causes kept.
fn failed(err: impl std::error::Error) -> PimError {
    PimError::caused(PimErrorCode::Backend, &err)
}

/// A coroutine failure, under `backend`.
fn backend(err: impl ToString) -> PimError {
    PimError::new(PimErrorCode::Backend, err)
}

#[cfg(test)]
mod tests {
    use std::{
        fs::{self, Permissions},
        os::unix::fs::PermissionsExt,
        path::Path,
    };

    use io_free::{app, run::Run};
    use io_maildir::store::MaildirStore;
    use tempfile::TempDir;

    use crate::{
        maildir::MaildirBackend,
        pim::{
            PimAddress, PimEnvelopeList, PimEnvelopes, PimFlag, PimFlagIana, PimMailboxList,
            PimMailboxRole, PimMailboxes, PimMessageAdd, Result,
        },
    };

    app! {
        fs: io_fs_std;
    }

    /// A root holding the Maildirs `names`, `""` for the root itself.
    fn root(names: &[&str]) -> TempDir {
        let root = tempfile::tempdir().unwrap();
        for name in names {
            for dir in ["cur", "new", "tmp"] {
                fs::create_dir_all(root.path().join(name).join(dir)).unwrap();
            }
        }
        root
    }

    /// The path of `name` under `root` as a string, `""` for the root.
    fn path(root: &Path, name: &str) -> String {
        let path = match name {
            "" => root.to_path_buf(),
            name => root.join(name),
        };
        path.to_str().unwrap().to_string()
    }

    /// The backend of the store at `root`, keywords off.
    fn backend(root: &Path) -> MaildirBackend {
        let root = root.to_str().unwrap().into();
        MaildirBackend {
            store: MaildirStore {
                root,
                maildirpp: false,
                separator: ':',
            },
            options: Default::default(),
        }
    }

    /// The mailboxes under `root`, listed through a real host.
    fn list(root: &Path) -> Result<PimMailboxes> {
        let mut backend = backend(root);
        App::new(&()).run(|io| backend.mailbox_list(io, false))
    }

    /// Page `page` of `size` envelopes of `mailbox` under `root`, listed
    /// through a real host.
    fn envelopes(root: &Path, mailbox: &str, page: u32, size: Option<u32>) -> Result<PimEnvelopes> {
        let mut backend = backend(root);
        App::new(&()).run(|io| backend.envelope_list(io, mailbox, page, size, false))
    }

    /// Writes the message `raw` as the file `name` in `cur` of the root.
    fn message(root: &Path, name: &str, raw: impl AsRef<[u8]>) {
        fs::write(root.join("cur").join(name), raw).unwrap();
    }

    /// A message from `a@x.org` dated `date`, none for `""`.
    fn dated(date: &str) -> String {
        let date = match date {
            "" => String::new(),
            date => format!("Date: {date}\r\n"),
        };
        format!("From: a@x.org\r\n{date}\r\nbody\r\n")
    }

    /// The ids of the envelopes listed.
    fn ids(listing: &PimEnvelopes) -> Vec<&str> {
        Vec::from_iter(listing.envelopes.iter().map(|e| e.id.as_str()))
    }

    /// Envelopes sort by date, the most recent first, the undated last and
    /// ties in path order, then page in memory; the total counts them all;
    /// an empty subject is none.
    #[test]
    fn envelopes_sort_by_date_then_page_in_memory() {
        let root = root(&[""]);
        let a = dated("Tue, 10 Nov 2026 10:00:00 +0000");
        message(root.path(), "a:2,S", a);
        let b = dated("Tue, 10 Nov 2026 12:00:00 +0000");
        message(root.path(), "b:2,S", b);
        message(
            root.path(),
            "c:2,S",
            "From: a@x.org\r\nSubject: \r\n\r\nbody\r\n",
        );
        let d = dated("Tue, 10 Nov 2026 11:00:00 +0100");
        message(root.path(), "d:2,S", d);
        message(root.path(), "e:2,S", dated(""));

        let first = envelopes(root.path(), "inbox", 1, Some(2)).unwrap();
        let first = (ids(&first), first.more, first.total);
        assert_eq!(first, (vec!["b", "a"], true, Some(5)));
        let second = envelopes(root.path(), "inbox", 2, Some(2)).unwrap();
        assert_eq!((ids(&second), second.more), (vec!["d", "c"], true));
        assert_eq!(second.envelopes[1].subject, None);
        let third = envelopes(root.path(), "inbox", 3, Some(2)).unwrap();
        assert_eq!((ids(&third), third.more), (vec!["e"], false));
        let past = envelopes(root.path(), "inbox", 4, Some(2)).unwrap();
        assert_eq!((ids(&past), past.more), (vec![], false));
        let all = envelopes(root.path(), "inbox", 2, None).unwrap();
        assert_eq!(
            (ids(&all), all.more),
            (vec!["b", "a", "d", "c", "e"], false)
        );
    }

    /// An envelope reads its headers: encoded words joined across a split
    /// character, raw bytes as Windows-1252, every mailbox of a group, the
    /// ids without brackets, the date with its offset, the flags of the
    /// file name in keyword order.
    #[test]
    fn an_envelope_reads_its_headers() {
        let root = root(&[""]);
        let raw = b"Message-ID: <m2@x.org>\r\n\
            In-Reply-To: <m1@x.org>\r\n <m0@x.org>\r\n\
            From: =?UTF-8?Q?Ren=C3=A9?= <rene@x.org>, carol@x.org\r\n\
            To: Team: b@x.org, \"C, D\" <c@x.org>;\r\n\
            Subject: =?UTF-8?Q?caf=C3?=\r\n =?UTF-8?Q?=A9?= \x80 5\r\n\
            Date: Fri, 13 Nov 2026 08:00:00 +0200\r\n\r\nbody\r\n";
        message(root.path(), "m:2,SR", raw);

        let listing = envelopes(root.path(), "inbox", 1, None).unwrap();
        let [envelope] = &listing.envelopes[..] else {
            panic!("one envelope expected");
        };
        let addresses = |list: &[PimAddress]| {
            let list = list.iter().map(|a| (a.name.clone(), a.email.clone()));
            Vec::from_iter(list)
        };
        let flags = Vec::from_iter(
            envelope
                .flags
                .iter()
                .map(|flag| (flag.raw.as_str(), flag.iana)),
        );

        assert_eq!(envelope.id, "m");
        assert_eq!(envelope.message_id.as_deref(), Some("m2@x.org"));
        assert_eq!(envelope.in_reply_to, ["m1@x.org", "m0@x.org"]);
        assert_eq!(envelope.subject.as_deref(), Some("caf\u{e9} \u{20ac} 5"));
        let rene = (Some(String::from("Ren\u{e9}")), String::from("rene@x.org"));
        let carol = (None, String::from("carol@x.org"));
        assert_eq!(addresses(&envelope.from), [rene, carol]);
        let b = (None, String::from("b@x.org"));
        let c = (Some(String::from("C, D")), String::from("c@x.org"));
        assert_eq!(addresses(&envelope.to), [b, c]);
        let date = envelope.date.map(|date| date.to_rfc3339());
        assert_eq!(date.as_deref(), Some("2026-11-13T08:00:00+02:00"));
        assert_eq!(envelope.size, Some(raw.len() as u64));
        let seen = ("\\Seen", Some(PimFlagIana::Seen));
        assert_eq!(flags, [seen, ("\\Answered", Some(PimFlagIana::Answered))]);
    }

    /// With the dovecot-keywords file read, a keyword letter is a flag
    /// spelled as the file says, known keywords (`junk` read as `$Junk`)
    /// before the others.
    #[test]
    fn keywords_read_from_the_dovecot_file_sort_after_known_ones() {
        let root = root(&[""]);
        fs::write(root.path().join("dovecot-keywords"), "0 Work\n1 junk\n").unwrap();
        message(root.path(), "k:2,Sab", dated(""));
        let mut backend = backend(root.path());
        backend.options.dovecot_keywords = true;

        let listing = App::new(&()).run(|io| backend.envelope_list(io, "inbox", 1, None, false));
        let listing = listing.unwrap();
        let flags = listing.envelopes[0].flags.iter();
        let flags = Vec::from_iter(flags.map(|flag| (flag.raw.as_str(), flag.iana)));
        let junk = ("junk", Some(PimFlagIana::Junk));
        assert_eq!(
            flags,
            [("\\Seen", Some(PimFlagIana::Seen)), junk, ("Work", None)]
        );
    }

    /// Whether a message holds an attachment follows the mark rule: an
    /// attached file, a digest's message or an image with an empty
    /// `Content-ID` marks it, an inline image named by a `Content-ID`, a
    /// signature or plain text does not.
    #[test]
    fn an_attachment_is_told_by_the_mark_rule() {
        let root = root(&[""]);
        let mixed = |part: &str| {
            format!(
                "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\n\
                Content-Type: text/plain\r\n\r\nhi\r\n--b\r\n{part}\r\n\r\nx\r\n--b--\r\n"
            )
        };
        let pdf = "Content-Type: application/pdf\r\nContent-Disposition: attachment";
        message(root.path(), "pdf", mixed(pdf));
        message(
            root.path(),
            "png",
            mixed("Content-Type: image/png\r\nContent-ID: <i>"),
        );
        message(
            root.path(),
            "cid",
            mixed("Content-Type: image/png\r\nContent-ID: < >"),
        );
        let signed = "Content-Type: multipart/signed; boundary=b\r\n\r\n--b\r\n\
            Content-Type: text/plain\r\n\r\nhi\r\n--b\r\n\
            Content-Type: application/pgp-signature\r\n\
            Content-Disposition: attachment\r\n\r\nsig\r\n--b--\r\n";
        message(root.path(), "signed", signed);
        let digest = "Content-Type: multipart/digest; boundary=b\r\n\r\n--b\r\n\r\n\
            From: x@x.org\r\n\r\ninner\r\n--b--\r\n";
        message(root.path(), "digest", digest);
        message(
            root.path(),
            "plain",
            "Content-Type: text/plain\r\n\r\nhi\r\n",
        );

        let listing = envelopes(root.path(), "inbox", 1, None).unwrap();
        let marks = listing
            .envelopes
            .iter()
            .map(|e| (e.id.as_str(), e.has_attachment));
        let expected = [
            ("cid", Some(true)),
            ("digest", Some(true)),
            ("pdf", Some(true)),
            ("plain", Some(false)),
            ("png", Some(false)),
            ("signed", Some(false)),
        ];
        assert_eq!(Vec::from_iter(marks), expected);
    }

    /// An unreadable file then each file holding no header field (a name
    /// with a blank is none) are item errors of the first page only, the
    /// total counting them.
    #[test]
    fn unreadable_and_headerless_files_are_errors_of_the_first_page() {
        let root = root(&[""]);
        message(root.path(), "a:2,S", dated(""));
        message(root.path(), "b:2,S", "no header here\r\n");
        message(root.path(), "c:2,S", dated(""));
        message(root.path(), "d:2,S", "Not A Field: x\r\n\r\nbody\r\n");
        let locked = root.path().join("cur").join("c:2,S");
        fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();
        let first = envelopes(root.path(), "inbox", 1, Some(1));
        let second = envelopes(root.path(), "inbox", 2, Some(1));
        fs::set_permissions(&locked, Permissions::from_mode(0o644)).unwrap();

        let first = first.unwrap();
        let errors = first.errors.iter().map(|(id, err)| {
            let source = err.sources.first().map(String::as_str);
            (id.as_deref(), err.code.name(), err.text.as_str(), source)
        });
        let source = format!("Maildir filesystem request on {} failed", locked.display());
        let unreadable = "Cannot read the message file";
        let headerless = "Cannot parse the message: it holds no header field";
        let expected = [
            (
                Some("c"),
                "message-unreadable",
                unreadable,
                Some(source.as_str()),
            ),
            (Some("b"), "message-unreadable", headerless, None),
            (Some("d"), "message-unreadable", headerless, None),
        ];
        assert_eq!(Vec::from_iter(errors), expected);
        assert_eq!((ids(&first), first.total), (vec!["a"], Some(4)));
        assert!(second.unwrap().errors.is_empty());
    }

    /// A name no Maildir answers to is `mailbox-not-found`, `inbox` too
    /// when the root is no Maildir and no folder is named so.
    #[test]
    fn a_mailbox_no_maildir_answers_is_not_found() {
        let root = root(&["Sent"]);
        let error = |mailbox| {
            let err = envelopes(root.path(), mailbox, 1, None).err().unwrap();
            (err.code.name(), err.text)
        };

        let text = String::from("Maildir mailbox `Nope` not found");
        assert_eq!(error("Nope"), ("mailbox-not-found", text));
        let text = "Maildir mailbox `inbox` not found: no folder is named so and the root \
            is no Maildir; set `mailbox.alias.inbox`";
        assert_eq!(error("inbox"), ("mailbox-not-found", String::from(text)));
        assert!(envelopes(root.path(), "Sent", 1, None).is_ok());
    }

    /// The name, id and inbox role of each mailbox listed under `root`.
    fn rows(root: &Path) -> Vec<(String, String, bool)> {
        let listing = list(root).unwrap();
        let rows = listing.mailboxes.into_iter().map(|mailbox| {
            assert!(mailbox.total.is_none() && mailbox.unread.is_none());
            let inbox = matches!(mailbox.role, Some(PimMailboxRole::Inbox));
            (mailbox.name, mailbox.id, inbox)
        });
        rows.collect()
    }

    /// A root that is no directory fails the listing, rather than listing
    /// nothing.
    #[test]
    fn a_missing_root_is_refused() {
        let root = root(&[]);
        let missing = root.path().join("missing");
        let err = list(&missing).err().unwrap();
        let text = format!(
            "Maildir root `{}` does not exist or is not a directory",
            missing.display(),
        );
        assert_eq!((err.code.name(), err.text), ("backend", text));
    }

    /// The root lists as `INBOX`, or as `.` when an `inbox` folder in any
    /// case is the inbox; only the inbox has the role; rows sort by name.
    #[test]
    fn the_root_lists_as_the_inbox_or_as_dot() {
        let plain = root(&["", "Sent", "Archives/2026"]);
        let at = |name| path(plain.path(), name);
        let expected = [
            (String::from("Archives/2026"), at("Archives/2026"), false),
            (String::from("INBOX"), at(""), true),
            (String::from("Sent"), at("Sent"), false),
        ];
        assert_eq!(rows(plain.path()), expected);

        let inboxed = root(&["", "inBox"]);
        let at = |name| path(inboxed.path(), name);
        let expected = [
            (String::from("."), at(""), false),
            (String::from("inBox"), at("inBox"), true),
        ];
        assert_eq!(rows(inboxed.path()), expected);
    }

    /// A folder that cannot be read is an item error, the listing going
    /// on past it.
    #[test]
    fn an_unreadable_folder_is_an_item_error() {
        let root = root(&["", "Locked"]);
        let locked = root.path().join("Locked");
        fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();
        let listing = list(root.path());
        fs::set_permissions(&locked, Permissions::from_mode(0o755)).unwrap();
        let listing = listing.unwrap();

        let names: Vec<_> = listing.mailboxes.iter().map(|m| &m.name).collect();
        assert_eq!(names, ["INBOX"]);

        let locked = path(root.path(), "Locked");
        let [(id, err)] = &listing.errors[..] else {
            panic!("one item error expected");
        };
        let source = format!("Maildir filesystem request on {locked} failed");
        assert_eq!(
            (
                id.as_deref(),
                err.code.name(),
                err.text.as_str(),
                err.sources.as_slice()
            ),
            (
                Some(locked.as_str()),
                "mailbox-unreadable",
                "Cannot read the Maildir folder",
                [source].as_slice()
            ),
        );
    }

    /// Adds `raw` with `flags` to `mailbox` under `root`, through a real
    /// host.
    fn add(root: &Path, mailbox: &str, raw: &[u8], flags: &[PimFlag]) -> Result<Option<String>> {
        let mut backend = backend(root);
        App::new(&()).run(|io| backend.message_add(io, mailbox, raw, flags))
    }

    /// A message added lands as is in `cur/` of the Maildir the name
    /// resolves to, its flags in its file name, its id the unique name it
    /// got; a keyword is dropped when the options keep none.
    #[test]
    fn a_message_added_lands_in_cur_with_its_flags() {
        let root = root(&["", "Sent"]);
        let raw = b"From: a@x.org\r\nBcc: b@x.org\r\n\r\nhi\r\n";
        let flags = [
            PimFlag::from_iana(PimFlagIana::Seen),
            PimFlag::from_iana(PimFlagIana::Flagged),
            PimFlag::from_raw("Work"),
        ];

        let id = add(root.path(), "Sent", raw, &flags).unwrap().unwrap();

        let cur = root.path().join("Sent").join("cur");
        let names = fs::read_dir(&cur).unwrap();
        let names = Vec::from_iter(names.map(|e| e.unwrap().file_name().into_string().unwrap()));
        assert_eq!(names, [format!("{id}:2,FS")]);
        assert_eq!(fs::read(cur.join(&names[0])).unwrap(), raw);
    }

    /// A message added to a name no Maildir answers to is
    /// `mailbox-not-found`, nothing written.
    #[test]
    fn a_message_added_to_no_maildir_is_not_found() {
        let root = root(&[""]);

        let err = add(root.path(), "Sent", b"From: a@x.org\r\n\r\nhi\r\n", &[]).unwrap_err();

        let text = String::from("Maildir mailbox `Sent` not found");
        assert_eq!((err.code.name(), err.text), ("mailbox-not-found", text));
        assert_eq!(fs::read_dir(root.path().join("cur")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(root.path().join("tmp")).unwrap().count(), 0);
    }
}
