//! # Raw sessions
//!
//! `himalaya repl` over a scripted IMAP server: the raw commands keep a
//! session apart from the unified ones, so the mailbox they select stays
//! selected, and a failed raw command drops the raw sessions, whatever
//! their backend. The raw SMTP commands share a session too, over a
//! scripted SMTP server.

#![cfg(all(feature = "imap", feature = "smtp"))]

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
};

use tempfile::TempDir;

/// The commands the scripted server was sent, each after the number of
/// its connection, its tag dropped.
type Log = Arc<Mutex<Vec<(usize, String)>>>;

/// Starts an IMAP server answering `OK` to every command but a `SELECT`
/// of `Nope`, finding message 5, the session authenticated from its
/// greeting.
fn serve_imap() -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let log = Log::default();
    let sent = log.clone();

    thread::spawn(move || {
        for (connection, stream) in listener.incoming().flatten().enumerate() {
            let sent = sent.clone();
            thread::spawn(move || imap_session(connection, stream, sent));
        }
    });

    (addr, log)
}

/// Answers one connection.
fn imap_session(connection: usize, stream: TcpStream, log: Log) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    let mut reply = String::from("* PREAUTH [CAPABILITY IMAP4rev1 UIDPLUS] ready\r\n");
    let mut line = String::new();

    while out.write_all(reply.as_bytes()).is_ok() {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }

        let (tag, command) = line.trim_end().split_once(' ').unwrap();
        log.lock().unwrap().push((connection, command.to_owned()));
        reply = match command.split_once(' ') {
            Some(("SELECT", name)) if name.contains("Nope") => format!("{tag} NO unknown\r\n"),
            Some(("SELECT", _)) => format!("* 1 EXISTS\r\n{tag} OK [READ-WRITE] done\r\n"),
            _ if command.starts_with("UID SEARCH") => format!("* SEARCH 5\r\n{tag} OK done\r\n"),
            _ => format!("{tag} OK done\r\n"),
        };
    }
}

/// Starts an SMTP server answering `250` to every command.
fn serve_smtp() -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let log = Log::default();
    let sent = log.clone();

    thread::spawn(move || {
        for (connection, mut stream) in listener.incoming().flatten().enumerate() {
            let sent = sent.clone();
            thread::spawn(move || {
                let reader = BufReader::new(stream.try_clone().unwrap());
                stream.write_all(b"220 ready\r\n").unwrap();
                for line in reader.lines().map_while(Result::ok) {
                    sent.lock().unwrap().push((connection, line));
                    let _ = stream.write_all(b"250 done\r\n");
                }
            });
        }
    });

    (addr, log)
}

/// An address nothing listens on.
fn closed() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().to_string()
}

/// Runs a piped session over `lines`, the account's servers at `imap` and
/// `smtp`.
fn run(lines: &str, imap: &str, smtp: &str) {
    let dir = TempDir::new().unwrap();
    let config = dir.path().join("config.toml");
    let account = format!(
        "[accounts.a]\ndefault = true\nemail = \"a@example.org\"\n\
         imap.server = \"imap://{imap}\"\nsmtp.server = \"smtp://{smtp}\"\n"
    );
    fs::write(&config, account).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_himalaya"))
        .args(["-c", config.to_str().unwrap(), "repl"])
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", dir.path())
        .env_remove("XDG_CONFIG_DIRS")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(lines.as_bytes()).unwrap();
    drop(stdin);
    child.wait().unwrap();
}

/// The connection each command starting with `name` was sent on.
fn connections(sent: &[(usize, String)], name: &str) -> Vec<usize> {
    let sent = sent.iter().filter(|(_, command)| command.starts_with(name));
    sent.map(|(connection, _)| *connection).collect()
}

/// The purge runs where `Spam` is selected, not where the flag command
/// selected `Archive`.
#[test]
fn a_raw_selection_survives_a_unified_command() {
    let (imap, log) = serve_imap();
    let lines = "imap select Spam\n\
         flag add -m Archive --flag seen 5\n\
         imap expunge Spam --no-select\n";
    run(lines, &imap, &closed());
    let sent = log.lock().unwrap().to_vec();

    let selected = connections(&sent, "SELECT Spam");
    assert_eq!(selected.len(), 1, "{sent:?}");
    assert_eq!(connections(&sent, "EXPUNGE"), selected, "{sent:?}");
    let archive = connections(&sent, "SELECT Archive");
    assert_eq!(archive.len(), 1, "{sent:?}");
    assert_ne!(archive, selected, "{sent:?}");
}

/// A failed unified command leaves the raw session alone, the purge still
/// running where `Spam` is selected.
#[test]
fn a_raw_selection_survives_a_failed_unified_command() {
    let (imap, log) = serve_imap();
    let lines = "imap select Spam\n\
         flag add -m Nope --flag seen 5\n\
         imap expunge Spam --no-select\n";
    run(lines, &imap, &closed());
    let sent = log.lock().unwrap().to_vec();

    assert_eq!(connections(&sent, "SELECT Spam"), [0], "{sent:?}");
    assert_eq!(connections(&sent, "SELECT Nope"), [1], "{sent:?}");
    assert_eq!(connections(&sent, "EXPUNGE"), [0], "{sent:?}");
}

/// The SMTP failure closes the IMAP session, as the IMAP one does, so the
/// purge runs where nothing is selected.
#[test]
fn a_failed_raw_command_drops_the_sessions_of_every_backend() {
    let (imap, log) = serve_imap();
    let lines = "imap select Spam\n\
         smtp raw -- NOOP\n\
         imap expunge Spam --no-select\n\
         imap select Nope\n\
         imap select Spam\n";
    run(lines, &imap, &closed());
    let sent = log.lock().unwrap().to_vec();

    assert_eq!(connections(&sent, "EXPUNGE"), [1], "{sent:?}");
    assert_eq!(connections(&sent, "SELECT Nope"), [1], "{sent:?}");
    assert_eq!(connections(&sent, "SELECT Spam"), [0, 2], "{sent:?}");
}

/// Two raw SMTP commands run on the session the first one opened, ended
/// with `QUIT`.
#[test]
fn raw_smtp_commands_share_a_session() {
    let (smtp, log) = serve_smtp();
    run("smtp raw -- NOOP\nsmtp raw -- RSET\n", &closed(), &smtp);

    let sent = log.lock().unwrap().to_vec();
    let sent = Vec::from_iter(sent.iter().map(|(n, line)| (*n, line.as_str())));
    let (greeting, commands) = sent.split_first().unwrap();
    assert!(greeting.1.starts_with("EHLO"), "{sent:?}");
    assert_eq!(commands, [(0, "NOOP"), (0, "RSET"), (0, "QUIT")]);
}
