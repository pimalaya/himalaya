//! Seeds a pimdir store the way a sync engine fills one, for the local
//! parity cases: `seed-pimdir <root> <corpus>`, the corpus holding a
//! directory per mailbox and a `<handle>.<flags>.eml` file per message
//! (Maildir flag letters, `N` for a new message, `_` for none, `M` for a
//! message the store knows by its summary alone, no body). A third
//! argument `declare` makes the `imap` source declare every mail
//! capability, so that the store's writes queue as a sync engine's would.

use std::{env, fs, os::unix::fs::DirBuilderExt, path::Path};

use io_pimdir::{
    capability::{self, PimdirCapability, PimdirSupport},
    change::PimdirWriteOp,
    client::{
        PimdirStore,
        search::{PimdirIndex, PimdirIndexRefreshOptions},
    },
    collection::PimdirCollectionId,
    hash,
    object::PimdirObject,
    placement::{
        PimdirBase, PimdirFlags, PimdirHandle, PimdirLevel, PimdirPlacement, PimdirStatus,
    },
    summary::{PimdirDerivation, mail},
};

/// The IMAP flags a Maildir flag letter stands for.
fn flags(letters: &str) -> PimdirFlags {
    letters
        .chars()
        .filter_map(|letter| match letter {
            'S' => Some("\\Seen"),
            'R' => Some("\\Answered"),
            'F' => Some("\\Flagged"),
            'D' => Some("\\Draft"),
            'T' => Some("\\Deleted"),
            _ => None,
        })
        .collect()
}

/// The role a seeded mailbox carries, by its name.
fn role(name: &str) -> Option<&'static str> {
    match name {
        "INBOX" => Some("inbox"),
        "Sent" => Some("sent"),
        "Drafts" => Some("drafts"),
        "Trash" => Some("trash"),
        "Archive" => Some("archive"),
        _ => None,
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let root = Path::new(&args[1]);
    let corpus = Path::new(&args[2]);
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(root)
        .unwrap();

    let mut store = PimdirStore::open(root).unwrap().for_account("work");
    if args.get(3).is_some_and(|arg| arg == "declare") {
        let names = capability::MAIL.iter().chain([
            &capability::MAIL_FLAGS_IMPORTANT,
            &capability::MAIL_FLAGS_JUNK,
        ]);
        let capabilities: Vec<_> = names
            .map(|name| PimdirCapability {
                collection: None,
                name: name.to_string(),
                support: PimdirSupport::Full,
                detail: None,
            })
            .collect();
        store.declare("imap", &capabilities).unwrap();
    }
    let mut store = store.for_source("imap").unwrap();

    let mut mailboxes: Vec<_> = fs::read_dir(corpus)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    mailboxes.sort();

    for name in mailboxes {
        let id = format!("imap/{name}");
        store.ensure_collection(&id, "message/rfc822").unwrap();
        store.set_collection_name(&id, &name).unwrap();
        store.set_collection_role(&id, role(&name)).unwrap();

        let mut files: Vec<_> = fs::read_dir(corpus.join(&name))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();

        for file in files {
            let mut parts = file.split('.');
            let handle = parts.next().unwrap().to_string();
            let letters = parts.next().unwrap();
            let body = fs::read(corpus.join(&name).join(&file)).unwrap();
            let hash = hash::hash(&body);
            let PimdirDerivation {
                link_id,
                summary,
                sort_key,
            } = mail::derive(&body);
            let meta = letters.contains('M');
            let object = (!meta).then(|| hash.clone());

            let mut ops = Vec::new();
            if !meta {
                ops.push(PimdirWriteOp::StoreObject {
                    object: PimdirObject {
                        hash: hash.clone(),
                        size: body.len(),
                    },
                    body: Some(body),
                });
            }
            ops.push(PimdirWriteOp::UpsertPlacement(PimdirPlacement {
                collection: PimdirCollectionId(id.clone()),
                handle: PimdirHandle(handle),
                link_id: Some(link_id),
                level: match meta {
                    true => PimdirLevel::Meta,
                    false => PimdirLevel::Full,
                },
                object: object.clone(),
                summary,
                server_object_id: None,
                sort_key,
                flags: flags(letters),
                status: PimdirStatus::Clean,
                conflict_revision: None,
                conflict_object: None,
                base: Some(PimdirBase {
                    flags: flags(letters),
                    revision: None,
                    object,
                }),
                origin: None,
            }));
            store.write(ops).unwrap();
        }
    }
    drop(store);

    PimdirIndex::open(root)
        .unwrap()
        .refresh(&PimdirIndexRefreshOptions::default())
        .unwrap();
}
