//! # JMAP command
//!
//! The `jmap` command, dispatching onto its subcommand groups over the
//! session io-jmap's binding reads, the one the unified commands read.

use anyhow::Result;
use clap::Subcommand;
use io_jmap::client::JmapClientState;
use pimalaya_cli::printer::Printer;

use crate::{
    app::App,
    client::{Client, endpoint, opened},
    error::refusal,
    jmap::{
        self, email::cli::JmapEmailCommand, identity::cli::JmapIdentityCommand,
        mailbox::cli::JmapMailboxCommand, query::JmapQueryCommand, request::JmapRequestCommand,
        submission::cli::JmapSubmissionCommand, thread::cli::JmapThreadCommand,
        vacation::cli::JmapVacationCommand,
    },
};

/// JMAP-specific API.
///
/// Each subcommand carries the name of its JMAP counterpart, grouped by
/// data type.
#[derive(Debug, Subcommand)]
#[command(rename_all = "kebab-case")]
pub enum JmapCommand {
    Request(JmapRequestCommand),
    /// Manage JMAP mailboxes.
    #[command(subcommand, visible_aliases = ["mbox"])]
    Mailbox(JmapMailboxCommand),
    /// Manage JMAP emails.
    #[command(subcommand)]
    Email(JmapEmailCommand),
    /// Manage JMAP threads.
    #[command(subcommand)]
    Thread(JmapThreadCommand),
    /// Manage JMAP sender identities.
    #[command(subcommand)]
    Identity(JmapIdentityCommand),
    /// Manage JMAP email submissions.
    #[command(subcommand)]
    Submission(JmapSubmissionCommand),
    /// Manage JMAP vacation response.
    #[command(subcommand, visible_alias = "vacation")]
    VacationResponse(JmapVacationCommand),

    #[command(hide = true)]
    Query(JmapQueryCommand),
}

/// The JMAP session a subcommand speaks on: the binding's, and the App it
/// runs on.
pub struct JmapRaw<'a> {
    /// The catalogue the session runs on.
    pub app: &'a mut App<'static>,
    /// The session the binding read: the connections, the credential and
    /// the session resource.
    pub state: &'a mut JmapClientState,
}

impl JmapCommand {
    /// Runs the subcommand on the session the binding keeps.
    pub fn execute(self, printer: &mut impl Printer, client: &mut Client) -> Result<()> {
        let state = opened(endpoint!(client, Jmap)?)?;
        let (account, app) = (&mut client.account, &mut client.app);
        let client = &mut JmapRaw { app, state };

        let result = match self {
            Self::Mailbox(cmd) => cmd.execute(printer, account, client),
            Self::Email(cmd) => cmd.execute(printer, account, client),
            Self::Thread(cmd) => cmd.execute(printer, account, client),
            Self::Identity(cmd) => cmd.execute(printer, account, client),
            Self::Submission(cmd) => cmd.execute(printer, account, client),
            Self::VacationResponse(cmd) => cmd.execute(printer, account, client),
            Self::Request(cmd) => cmd.execute(printer, client),
            Self::Query(cmd) => cmd.execute(printer, client),
        };

        refusal::print(printer, &[jmap::error::refusal], result)
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use crate::{cli::Cli, schema::registry};

    /// `request` is the family's HTTP escape hatch, one request object in,
    /// `{response}` out; the hidden `query` still takes a method-calls array.
    #[test]
    fn the_raw_request_is_jmap_request() {
        let mut cli = Cli::command();
        let help = cli
            .find_subcommand_mut("jmap")
            .unwrap()
            .render_help()
            .to_string();
        let listed = |name: &str| {
            help.lines()
                .any(|line| line.trim_start().starts_with(&format!("{name} ")))
        };
        assert!(listed("request"), "{help}");
        assert!(!listed("query"), "{help}");
        assert!(help.contains("Send a raw JMAP request"), "{help}");

        let request = ["himalaya", "jmap", "request", r#"{"methodCalls": []}"#];
        assert!(Cli::try_parse_from(request).is_ok());
        let query = ["himalaya", "jmap", "query", "[]", "--using", "urn:x"];
        assert!(Cli::try_parse_from(query).is_ok());
        let request = ["himalaya", "jmap", "request", "{}", "--using", "urn:x"];
        assert!(Cli::try_parse_from(request).is_err());

        let schemas = registry().schemas;
        let request = &schemas["himalaya-jmap-request"];
        assert!(request.to_string().contains("response"), "{request}");
        let query = &schemas["himalaya-jmap-query"];
        assert!(query.to_string().contains("methodResponses"), "{query}");
    }

    /// Blob downloads on a foreign authority over the raw commands' session
    /// run the credential command once, with the session, on one connection.
    #[test]
    fn blob_downloads_reuse_the_credential_and_the_connection() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
            thread,
        };

        use io_jmap::client::JmapRun;
        use serde_json::json;

        use io_pim_backends::BackendKind;

        use crate::{
            client::{Client, endpoint, opened},
            config::{Config, account::AccountConfig},
            session::LoadedAccount,
        };

        fn answer(listener: TcpListener, body: String, accepted: Arc<AtomicUsize>) {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                accepted.fetch_add(1, Ordering::SeqCst);
                let body = body.clone();
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut out = stream;
                    let mut line = String::new();
                    while reader.read_line(&mut line).unwrap_or(0) > 0 {
                        if line == "\r\n" {
                            let len = body.len();
                            let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json";
                            write!(out, "{head}\r\nContent-Length: {len}\r\n\r\n{body}").unwrap();
                        }
                        line.clear();
                    }
                });
            }
        }

        let api = TcpListener::bind("127.0.0.1:0").unwrap();
        let blobs = TcpListener::bind("127.0.0.1:0").unwrap();
        let api_url = format!("http://{}", api.local_addr().unwrap());
        let blob_url = format!("http://{}", blobs.local_addr().unwrap());
        let session = json!({
            "username": "user",
            "accounts": {},
            "primaryAccounts": { "urn:ietf:params:jmap:mail": "A" },
            "capabilities": { "urn:ietf:params:jmap:core": {}, "urn:ietf:params:jmap:mail": {} },
            "apiUrl": format!("{api_url}/api"),
            "downloadUrl": format!("{blob_url}/download/{{accountId}}/{{blobId}}"),
            "uploadUrl": format!("{api_url}/upload/{{accountId}}"),
            "eventSourceUrl": format!("{api_url}/events"),
            "state": "s",
        });
        let downloads = Arc::new(AtomicUsize::new(0));
        let accepted = downloads.clone();
        thread::spawn(move || answer(api, session.to_string(), Arc::default()));
        thread::spawn(move || answer(blobs, String::from("blob"), accepted));

        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs");
        let command = format!("echo run >> '{}'; echo token", runs.display());
        let config = format!(
            "jmap.server = \"{api_url}/session\"\njmap.auth.header.command = {command:?}\n"
        );
        let config: AccountConfig = toml::from_str(&config).unwrap();

        let loaded = LoadedAccount::new(Config::default(), String::from("a"), config);
        let mut client = Client::new(&loaded, None);
        for blob in ["B1", "B2"] {
            let url = url::Url::parse(&format!("{blob_url}/download/A/{blob}")).unwrap();
            client.open(BackendKind::Jmap).unwrap();
            let state = opened(endpoint!(client, Jmap).unwrap()).unwrap();
            let blob = client.app.jmap_blob_download(state, &url).unwrap();
            assert_eq!(blob, b"blob");
        }

        let runs = std::fs::read_to_string(runs).unwrap();
        assert_eq!(runs.lines().count(), 1, "{runs}");
        assert_eq!(downloads.load(Ordering::SeqCst), 1);
    }
}
