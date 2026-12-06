//! # IMAP send copy
//!
//! The built binary sending through a scripted SMTP server while its
//! storage is a scripted IMAP server, both on the loopback. The copy of a
//! sent message is filed on the storage's own session, its UID taken from
//! `APPENDUID` or found by its `Message-ID`; a copy the server refuses is
//! an item error of the receipt, exit 3; a refused send files nothing.

#![cfg(all(feature = "imap", feature = "smtp"))]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex},
    thread,
};

use serde_json::Value;
use tempfile::TempDir;

/// The lines each IMAP connection received, literals left out.
type Received = Arc<Mutex<Vec<Vec<String>>>>;

/// The UID the scripted IMAP server gives an appended message.
const UID: &str = "9";

/// A message to send, with a `Message-ID` to search.
const MESSAGE: &str = "From: t@example.org\r\nTo: bob@example.org\r\nSubject: Hi\r\n\
    Message-ID: <hi@example.org>\r\n\r\nhi\r\n";

/// Starts an SMTP server accepting every connection; a recipient whose
/// address starts with `refused` is refused.
fn serve_smtp() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            thread::spawn(move || smtp_session(stream));
        }
    });

    addr
}

fn smtp_session(stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    if out.write_all(b"220 test ESMTP\r\n").is_err() {
        return;
    }

    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let command = line.to_ascii_uppercase();
        let reply = if command.starts_with("EHLO") {
            "250-test\r\n250 8BITMIME\r\n"
        } else if command.starts_with("RCPT TO:<REFUSED") {
            "550 5.1.1 No such user\r\n"
        } else if command.starts_with("DATA") {
            let _ = out.write_all(b"354 go\r\n");
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == ".\r\n" {
                    break;
                }
            }
            "250 queued\r\n"
        } else if command.starts_with("QUIT") {
            let _ = out.write_all(b"221 bye\r\n");
            return;
        } else {
            "250 ok\r\n"
        };

        if out.write_all(reply.as_bytes()).is_err() {
            return;
        }
        line.clear();
    }
}

/// Starts an IMAP server greeting with PREAUTH, with `UIDPLUS` when
/// `uidplus`; a mailbox named `Missing` does not exist.
fn serve_imap(uidplus: bool) -> (String, Received) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let received = Received::default();
    let all = received.clone();

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let index = {
                let mut all = all.lock().unwrap();
                all.push(Vec::new());
                all.len() - 1
            };
            let all = all.clone();
            thread::spawn(move || imap_session(stream, uidplus, &all, index));
        }
    });

    (addr, received)
}

fn imap_session(stream: TcpStream, uidplus: bool, all: &Received, index: usize) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    let capabilities = match uidplus {
        true => "IMAP4rev1 UIDPLUS",
        false => "IMAP4rev1",
    };
    let greeting = format!("* PREAUTH [CAPABILITY {capabilities}] ready\r\n");
    if out.write_all(greeting.as_bytes()).is_err() {
        return;
    }

    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let text = line.trim_end().to_owned();
        line.clear();
        all.lock().unwrap()[index].push(text.clone());

        let words: Vec<&str> = text.split(' ').collect();
        let tag = words[0];
        let reply = match &words[1..] {
            ["CAPABILITY", ..] => format!("* CAPABILITY {capabilities}\r\n{tag} OK done\r\n"),
            ["LIST", ..] => format!(
                "* LIST (\\HasNoChildren \\Sent) \"/\" Sent\r\n\
                 * LIST (\\HasNoChildren) \"/\" INBOX\r\n{tag} OK done\r\n"
            ),
            ["APPEND", "Missing", ..] => format!("{tag} NO [TRYCREATE] no such mailbox\r\n"),
            ["APPEND", .., literal] => {
                let len: usize = literal.trim_matches(['{', '}', '+']).parse().unwrap_or(0);
                if !literal.ends_with("+}") && out.write_all(b"+ go\r\n").is_err() {
                    return;
                }
                let mut body = vec![0; len + 2];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                match uidplus {
                    true => format!("{tag} OK [APPENDUID 1 {UID}] stored\r\n"),
                    false => format!("{tag} OK stored\r\n"),
                }
            }
            ["SELECT", ..] => {
                format!("* 1 EXISTS\r\n* OK [UIDVALIDITY 1] ok\r\n{tag} OK [READ-WRITE] done\r\n")
            }
            ["UID", "SEARCH", ..] if text.contains("<hi@example.org>") => {
                format!("* SEARCH {UID}\r\n{tag} OK done\r\n")
            }
            ["UID", "SEARCH", ..] if text.contains("<unsearchable@example.org>") => {
                format!("{tag} NO search failed\r\n")
            }
            ["UID", "SEARCH", ..] => format!("* SEARCH\r\n{tag} OK done\r\n"),
            ["LOGOUT", ..] => {
                let _ = out.write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes());
                return;
            }
            _ => format!("{tag} OK done\r\n"),
        };

        if out.write_all(reply.as_bytes()).is_err() {
            return;
        }
    }
}

/// An account storing on the scripted IMAP server and sending over the
/// scripted SMTP one.
fn account(dir: &Path, uidplus: bool) -> (PathBuf, Received) {
    let (imap, received) = serve_imap(uidplus);
    let config = dir.join("config.toml");
    let lines = format!(
        "[accounts.t]\ndefault = true\nemail = \"t@example.org\"\n\
         imap.server = \"imap://{imap}\"\nsmtp.server = \"smtp://{}\"\n",
        serve_smtp(),
    );
    fs::write(&config, lines).unwrap();
    (config, received)
}

fn run(config: &Path, args: &[&str]) -> Output {
    let home = config.parent().unwrap();
    Command::new(env!("CARGO_BIN_EXE_himalaya"))
        .arg("-c")
        .arg(config)
        .arg("--json")
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env_remove("XDG_CONFIG_DIRS")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// The one JSON value the run printed, and its exit status.
fn single(output: &Output) -> (Value, Option<i32>) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut values = stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap());
    let value: Value = values.next().unwrap_or_default();
    assert!(values.next().is_none(), "{stdout}");
    (value, output.status.code())
}

/// The command words each IMAP connection received.
fn commands(received: &Received) -> Vec<Vec<String>> {
    received
        .lock()
        .unwrap()
        .iter()
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.split(' ').nth(1).unwrap_or_default().to_owned())
                .collect()
        })
        .collect()
}

/// The APPEND lines of every IMAP connection.
fn appends(received: &Received) -> Vec<String> {
    let received = received.lock().unwrap();
    let lines = received.iter().flatten();
    lines
        .filter(|line| line.contains(" APPEND "))
        .cloned()
        .collect()
}

/// The copy is filed on the storage's session, one IMAP connection for the
/// whole send, `\Seen`, under the UID `APPENDUID` names.
#[test]
fn a_sent_copy_is_filed_on_the_storage_session() {
    let dir = TempDir::new().unwrap();
    let (config, received) = account(dir.path(), true);

    let output = run(&config, &["message", "send", "--save", "Sent", MESSAGE]);
    let (json, code) = single(&output);

    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["id"], UID, "{json}");
    assert_eq!(json["saved"], true, "{json}");
    assert_eq!(json["sent"], true, "{json}");
    assert_eq!(commands(&received).len(), 1, "{:?}", commands(&received));

    let appends = appends(&received);
    assert_eq!(appends.len(), 1, "{appends:?}");
    assert!(appends[0].contains(" APPEND Sent (\\Seen) "), "{appends:?}");
}

/// Without `APPENDUID`, the copy's UID is found by its `Message-ID`.
#[test]
fn a_copy_without_appenduid_is_found_by_its_message_id() {
    let dir = TempDir::new().unwrap();
    let (config, received) = account(dir.path(), false);

    let output = run(&config, &["message", "send", "--save", "Sent", MESSAGE]);
    let (json, code) = single(&output);

    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["id"], UID, "{json}");
    let received = received.lock().unwrap();
    let search = received[0].iter().any(|line| line.contains(" UID SEARCH "));
    assert!(search, "{received:?}");
    assert_eq!(received.len(), 1, "{received:?}");
}

/// A copy filed without `APPENDUID` whose `Message-ID` search then fails
/// is still saved, under no id: the copy is in the mailbox, and calling it
/// unsaved would have a retry file it twice.
#[test]
fn a_filed_copy_whose_uid_lookup_fails_is_saved_without_an_id() {
    let dir = TempDir::new().unwrap();
    let (config, received) = account(dir.path(), false);
    let message = MESSAGE.replace("<hi@example.org>", "<unsearchable@example.org>");

    let output = run(&config, &["message", "send", "--save", "Sent", &message]);
    let (json, code) = single(&output);

    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["sent"], true, "{json}");
    assert_eq!(json["saved"], true, "{json}");
    assert_eq!(json["id"], Value::Null, "{json}");
    assert_eq!(appends(&received).len(), 1, "{:?}", appends(&received));
}

/// A copy the server refuses for want of its mailbox is an item error
/// coded `mailbox-not-found` beside the send's receipt, exit 3.
#[test]
fn a_copy_to_a_missing_mailbox_is_an_item_error_coded() {
    let dir = TempDir::new().unwrap();
    let (config, _) = account(dir.path(), true);

    let output = run(&config, &["message", "send", "--save", "Missing", MESSAGE]);
    let (json, code) = single(&output);

    assert_eq!(code, Some(3), "{json}");
    assert_eq!(json["sent"], true, "{json}");
    assert_eq!(json["saved"], false, "{json}");
    assert_eq!(json["errors"][0]["code"], "mailbox-not-found", "{json}");
}

/// A send the SMTP server refuses files no copy.
#[test]
fn a_refused_send_files_no_copy() {
    let dir = TempDir::new().unwrap();
    let (config, received) = account(dir.path(), true);
    let message = MESSAGE.replace("bob@", "refused@");

    let output = run(&config, &["message", "send", "--save", "Sent", &message]);

    assert_ne!(output.status.code(), Some(0));
    assert!(appends(&received).is_empty(), "{:?}", appends(&received));
}

/// `--no-save` sends without filing a copy.
#[test]
fn no_save_files_no_copy() {
    let dir = TempDir::new().unwrap();
    let (config, received) = account(dir.path(), true);

    let output = run(&config, &["message", "send", "--no-save", MESSAGE]);
    let (json, code) = single(&output);

    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["saved"], false, "{json}");
    assert!(appends(&received).is_empty(), "{:?}", appends(&received));
}
