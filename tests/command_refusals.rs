//! # Command refusals
//!
//! The built binary against a scripted IMAP server on the loopback,
//! answering one command with the completion a test chooses and any other
//! with OK. Every `imap` command the server refuses prints the completion
//! as its result and exits 3.

#![cfg(feature = "imap")]

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    process::{Command, Stdio},
    thread,
};

use serde_json::{Value, json};
use tempfile::TempDir;

/// The capabilities the scripted IMAP server advertises unless told
/// otherwise.
const CAPABILITIES: &str = "IMAP4rev1 ID SORT THREAD=REFERENCES MOVE UIDPLUS UNSELECT";

/// A message to append.
const MESSAGE: &str = "From: t@example.org\r\nTo: bob@example.org\r\nSubject: Hi\r\n\r\nhi\r\n";

/// Starts an IMAP server greeting with PREAUTH and `capabilities`,
/// answering the command `word` with `completion` and any other with OK.
/// The completion `BYE` closes the session on an untagged BYE.
fn serve_imap(capabilities: &str, word: &str, completion: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let capabilities = capabilities.to_owned();
    let word = word.to_owned();
    let completion = completion.to_owned();

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            imap_session(stream, &capabilities, &word, &completion);
        }
    });

    addr
}

fn imap_session(stream: TcpStream, capabilities: &str, word: &str, completion: &str) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    let greeting = format!("* PREAUTH [CAPABILITY {capabilities}] ready\r\n");
    if out.write_all(greeting.as_bytes()).is_err() {
        return;
    }

    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let text = line.trim_end().to_owned();
        line.clear();

        let mut words = text.split(' ');
        let tag = words.next().unwrap_or_default();
        let command = match words.next() {
            Some("UID") => words.next(),
            command => command,
        };

        let reply = match command.unwrap_or_default() {
            command if command == word && completion == "BYE" => {
                let _ = out.write_all(b"* BYE closing\r\n");
                return;
            }
            command if command == word => format!("{tag} {completion}\r\n"),
            "CAPABILITY" => format!("* CAPABILITY {capabilities}\r\n{tag} OK done\r\n"),
            "SELECT" => {
                format!("* 1 EXISTS\r\n* OK [UIDVALIDITY 1] ok\r\n{tag} OK [READ-WRITE] done\r\n")
            }
            "SEARCH" => format!("* SEARCH 1\r\n{tag} OK done\r\n"),
            "THREAD" => format!("* THREAD (1)\r\n{tag} OK done\r\n"),
            "LOGOUT" => {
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

/// Runs the built binary with `args` on an account made of `lines`, and
/// returns the one JSON value it printed beside its exit status.
fn run(lines: &str, args: &[&str]) -> (Value, Option<i32>) {
    let dir = TempDir::new().unwrap();
    let config = dir.path().join("config.toml");
    let account = format!("[accounts.t]\ndefault = true\nemail = \"t@example.org\"\n{lines}\n");
    fs::write(&config, account).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_himalaya"))
        .arg("-c")
        .arg(&config)
        .arg("--json")
        .args(args)
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", dir.path())
        .env_remove("XDG_CONFIG_DIRS")
        .stdin(Stdio::null())
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut values = stdout.lines().map(|line| {
        serde_json::from_str(line).unwrap_or_else(|err| panic!("{err}: {stdout}, {stderr}"))
    });
    let value: Value = values.next().unwrap_or_default();
    assert!(values.next().is_none(), "{args:?}: {stdout}");

    (value, output.status.code())
}

/// Runs an `imap` command against a server answering `word` with
/// `completion`.
fn imap(capabilities: &str, word: &str, completion: &str, args: &[&str]) -> (Value, Option<i32>) {
    let addr = serve_imap(capabilities, word, completion);
    run(&format!("imap.server = \"imap://{addr}\""), args)
}

/// Every `imap` command the server answers NO to prints the completion as
/// its result and exits 3, whichever command of its exchange was refused.
#[test]
fn a_refused_imap_command_prints_its_completion() {
    let commands: &[(&str, &[&str])] = &[
        ("ID", &["imap", "id"]),
        ("SELECT", &["imap", "select", "INBOX"]),
        ("CREATE", &["imap", "create", "X"]),
        ("DELETE", &["imap", "delete", "X"]),
        ("RENAME", &["imap", "rename", "X", "Y"]),
        ("SUBSCRIBE", &["imap", "subscribe", "X"]),
        ("UNSUBSCRIBE", &["imap", "unsubscribe", "X"]),
        ("LIST", &["imap", "list", "--all"]),
        ("LSUB", &["imap", "list"]),
        ("STATUS", &["imap", "status", "INBOX"]),
        ("CLOSE", &["imap", "close"]),
        ("UNSELECT", &["imap", "unselect"]),
        ("SELECT", &["imap", "expunge", "INBOX"]),
        ("EXPUNGE", &["imap", "expunge", "INBOX"]),
        ("SEARCH", &["imap", "search"]),
        ("SORT", &["imap", "sort"]),
        ("THREAD", &["imap", "thread"]),
        ("FETCH", &["imap", "thread"]),
        ("STORE", &["imap", "store", "1", "--flag", "\\Seen"]),
        ("SELECT", &["imap", "flag", "INBOX"]),
        ("FETCH", &["imap", "fetch", "1"]),
        ("APPEND", &["imap", "append", "INBOX", MESSAGE]),
        ("COPY", &["imap", "copy", "1", "X"]),
        ("MOVE", &["imap", "move", "1", "X"]),
    ];

    for (word, args) in commands {
        let completion = format!("NO {word} refused");
        let (json, code) = imap(CAPABILITIES, word, &completion, args);
        let refusal = json!({"status": "NO", "text": format!("{word} refused")});

        assert_eq!(json, refusal, "{args:?}");
        assert_eq!(code, Some(3), "{args:?}");
    }
}
