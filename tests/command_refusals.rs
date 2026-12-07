//! # Command refusals
//!
//! The built binary against a scripted IMAP server and a scripted
//! ManageSieve server, both on the loopback, each answering one command
//! with the completion a test chooses and any other with OK. An `imap` or
//! `sieve` command the server refuses prints the completion as its result
//! and exits 3; a failure that is no refusal of the command itself stays
//! the failure object, exit 1.

#![cfg(all(feature = "imap", feature = "sieve"))]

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

/// What the scripted ManageSieve server greets with, and answers
/// CAPABILITY with.
const SIEVE_GREETING: &str = "\"IMPLEMENTATION\" \"fake\"\r\n\"SIEVE\" \"fileinto\"\r\n\
    \"VERSION\" \"1.0\"\r\nOK\r\n";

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

/// Starts a ManageSieve server answering the command `word` with
/// `completion` and any other with OK; a line that is no command, the
/// text of a literal, is read and left unanswered.
fn serve_sieve(word: &str, completion: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let word = word.to_owned();
    let completion = completion.to_owned();

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            sieve_session(stream, &word, &completion);
        }
    });

    addr
}

fn sieve_session(stream: TcpStream, word: &str, completion: &str) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    if out.write_all(SIEVE_GREETING.as_bytes()).is_err() {
        return;
    }

    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let text = line.trim_end().to_owned();
        line.clear();

        let reply = match text.split(' ').next().unwrap_or_default() {
            command if command == word => format!("{completion}\r\n"),
            "CAPABILITY" => SIEVE_GREETING.to_owned(),
            "LISTSCRIPTS" => String::from("\"main\" ACTIVE\r\nOK\r\n"),
            "GETSCRIPT" => String::from("{5}\r\nkeep;\r\nOK\r\n"),
            "HAVESPACE" | "PUTSCRIPT" | "CHECKSCRIPT" | "SETACTIVE" | "DELETESCRIPT"
            | "RENAMESCRIPT" | "NOOP" | "LOGOUT" => String::from("OK\r\n"),
            _ => continue,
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

/// Runs a `sieve` command against a server answering `word` with
/// `completion`.
fn sieve(word: &str, completion: &str, args: &[&str]) -> (Value, Option<i32>) {
    let addr = serve_sieve(word, completion);
    let lines = format!("sieve.server = \"sieve://{addr}\"\nsieve.starttls = false");
    run(&lines, args)
}

/// The failure object of a command failing on `error` alone, with no
/// code and no source.
fn failure(error: &str) -> Value {
    json!({"backtrace": null, "code": null, "error": error, "sources": []})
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

/// A BAD is a refusal as a NO is, under its own status.
#[test]
fn an_imap_command_answered_bad_prints_its_completion() {
    let (json, code) = imap(CAPABILITIES, "LSUB", "BAD Parse Error", &["imap", "list"]);

    assert_eq!(json, json!({"status": "BAD", "text": "Parse Error"}));
    assert_eq!(code, Some(3));
}

/// A failure that is no refusal of the command itself stays the failure:
/// the SEARCH a client-side sort runs in place of SORT, and a BYE.
#[test]
fn an_imap_failure_that_is_no_refusal_stays_the_failure() {
    let (json, code) = imap(
        "IMAP4rev1",
        "SEARCH",
        "NO SEARCH refused",
        &["imap", "sort"],
    );
    assert_eq!(json, failure("IMAP SEARCH failed: NO SEARCH refused"));
    assert_eq!(code, Some(1));

    let (json, code) = imap(CAPABILITIES, "SELECT", "BYE", &["imap", "select", "INBOX"]);
    assert_eq!(json, failure("IMAP SELECT failed: BYE closing"));
    assert_eq!(code, Some(1));
}

/// Every `sieve` command the server answers NO to prints the completion
/// as its result and exits 3, whichever command of its exchange was
/// refused.
#[test]
fn a_refused_sieve_command_prints_its_completion() {
    let commands: &[(&str, &[&str])] = &[
        ("CAPABILITY", &["sieve", "capability"]),
        ("LISTSCRIPTS", &["sieve", "list"]),
        ("GETSCRIPT", &["sieve", "get", "main"]),
        ("HAVESPACE", &["sieve", "put", "main", "keep;"]),
        ("PUTSCRIPT", &["sieve", "put", "main", "keep;"]),
        ("CHECKSCRIPT", &["sieve", "check", "keep;"]),
        ("RENAMESCRIPT", &["sieve", "rename", "main", "spare"]),
        ("DELETESCRIPT", &["sieve", "delete", "main"]),
        ("SETACTIVE", &["sieve", "activate", "main"]),
        ("LISTSCRIPTS", &["sieve", "deactivate"]),
        ("SETACTIVE", &["sieve", "deactivate"]),
    ];

    for (word, args) in commands {
        let completion = format!("NO (NONEXISTENT) \"{word} refused\"");
        let (json, code) = sieve(word, &completion, args);
        let text = format!("{word} refused");
        let refusal = json!({"status": "NO", "code": "NONEXISTENT", "text": text});

        assert_eq!(json, refusal, "{args:?}");
        assert_eq!(code, Some(3), "{args:?}");
    }
}

/// A BYE is a refusal as a NO is, under its own status.
#[test]
fn a_sieve_command_answered_bye_prints_its_completion() {
    let completion = "BYE \"going down\"";
    let (json, code) = sieve("DELETESCRIPT", completion, &["sieve", "delete", "main"]);

    let refusal = json!({"status": "BYE", "code": null, "text": "going down"});
    assert_eq!(json, refusal);
    assert_eq!(code, Some(3));
}

/// A failure that is no refusal stays the failure: a GETSCRIPT answered
/// OK without a script.
#[test]
fn a_sieve_failure_that_is_no_refusal_stays_the_failure() {
    let (json, code) = sieve("GETSCRIPT", "OK", &["sieve", "get", "main"]);
    let error = "ManageSieve GETSCRIPT failed: server returned no script";
    assert_eq!(json, failure(error));
    assert_eq!(code, Some(1));
}
