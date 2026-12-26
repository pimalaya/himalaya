//! # Microsoft live suite
//!
//! The binary against Microsoft Graph and Exchange Online. `anonymous`
//! runs the Microsoft Graph section of config.sample.toml and an Exchange
//! IMAP and SMTP account with a made-up token, touching no account. `credentialed` reads the test tenant's mailbox
//! through Graph and Exchange IMAP, with app-only tokens the suite mints
//! through the client credentials grant of a confidential registration,
//! read from `HIMALAYA_MICROSOFT_TENANT_ID`, `HIMALAYA_MICROSOFT_CLIENT_ID`
//! and `HIMALAYA_MICROSOFT_CLIENT_SECRET`; `HIMALAYA_MICROSOFT_USER` names
//! the mailbox. It reads, save `graph_writes`, which removes the draft it
//! makes.
//!
//! Run with `cargo test --test microsoft -- --ignored`. A failure never
//! shows a token: the binary reads it from its environment only.

#![cfg(all(feature = "msgraph", feature = "imap", feature = "smtp"))]

/// The helpers of this suite: the account configuration it writes, the
/// built binary run against it with an access token in its environment,
/// the provider sections of config.sample.toml, and the environment the
/// credentialed tests read their secrets from.
mod common {
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process::{self, Command, Output, Stdio},
        time::{SystemTime, UNIX_EPOCH},
    };

    use serde_json::Value;

    /// The variable the binary reads its access token from.
    pub const TOKEN_VAR: &str = "HIMALAYA_TEST_TOKEN";

    /// The token command of every account the suites write: the token
    /// reaches the binary through its environment, never its arguments nor
    /// its configuration.
    pub const TOKEN_COMMAND: &str = r#"["printenv", "HIMALAYA_TEST_TOKEN"]"#;

    /// A token no provider ever issued.
    pub const MADE_UP: &str = "made-up";

    /// Writes a configuration in `dir` holding `name` as the default
    /// account, made of `lines`, and returns its path.
    pub fn write_config(dir: &Path, name: &str, lines: &str) -> PathBuf {
        let config = dir.join("config.toml");
        let account = format!("[accounts.{name}]\ndefault = true\n{lines}\n");
        fs::write(&config, account).unwrap();
        config
    }

    /// Runs the built binary against `config`, `token` in its environment,
    /// the configuration's directory as its home and its stdin closed.
    pub fn himalaya(config: &Path, token: &str, args: &[&str]) -> Output {
        let home = config.parent().unwrap();

        Command::new(env!("CARGO_BIN_EXE_himalaya"))
            .arg("-c")
            .arg(config)
            .args(args)
            .env(TOKEN_VAR, token)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .env_remove("XDG_CONFIG_DIRS")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// What a run shows when an assertion fails: its exit code, its stdout,
    /// where failures are printed, and its stderr. The token is in neither,
    /// the binary reading it from its environment only.
    pub fn failure(out: &Output) -> String {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let code = out.status.code();
        format!("exit {code:?}, stdout: {stdout}, stderr: {stderr}")
    }

    /// The result a `--json` run printed, after its events, failing unless
    /// it exited with `code`.
    pub fn json(out: &Output, code: i32) -> Value {
        assert_eq!(out.status.code(), Some(code), "{}", failure(out));
        let stdout = String::from_utf8_lossy(&out.stdout);
        let result = stdout.lines().last().unwrap_or_default();
        serde_json::from_str(result).unwrap_or_else(|err| panic!("{err}: {}", failure(out)))
    }

    /// The failure object a `--json` run printed, failing unless it exited
    /// with 1 and its message holds `refusal`.
    pub fn json_failure(out: &Output, refusal: &str) -> Value {
        let error = json(out, 1);
        let message = error["error"].as_str().unwrap_or_default();
        assert!(message.contains(refusal), "{error}");
        assert!(error["sources"].is_array(), "{error}");
        error
    }

    /// The one account of the `account check` report a `--json` run printed,
    /// failing unless it exited with 3, the partial outcome, and every
    /// backend it names failed, `refusal` among their messages.
    pub fn json_check_failure(out: &Output, refusal: &str) -> Value {
        let report = json(out, 3);
        assert_eq!(
            report["accounts"].as_array().map(Vec::len),
            Some(1),
            "{report}"
        );
        let report = report["accounts"][0].clone();
        let backends = report["backends"].as_array().unwrap();
        assert!(!backends.is_empty(), "{report}");

        for backend in backends {
            let message = backend["error"].as_str().unwrap_or_default();
            assert_eq!(backend["ok"], false, "{report}");
            assert!(message.contains(refusal), "{report}");
        }

        report
    }

    /// Fails unless `list` is a `mailbox list` output naming each mailbox,
    /// one of them in the inbox role.
    pub fn assert_mailboxes(list: &Value) {
        let mailboxes = list["mailboxes"].as_array().unwrap();

        for mailbox in mailboxes {
            assert!(mailbox["id"].is_string(), "{mailbox}");
            assert!(mailbox["name"].is_string(), "{mailbox}");
        }

        let roles: Vec<_> = mailboxes.iter().map(|m| &m["role"]).collect();
        assert!(roles.iter().any(|role| *role == "inbox"), "{roles:?}");
    }

    /// Fails unless `list` is an `envelope list` output of one to `size`
    /// envelopes, each of the shape the binary prints. The test inboxes hold
    /// mail, so an empty page fails too.
    pub fn assert_envelopes(list: &Value, size: usize) {
        let envelopes = list["envelopes"].as_array().unwrap();
        let count = envelopes.len();
        assert!((1..=size).contains(&count), "{count} envelopes");

        for envelope in envelopes {
            let from = envelope["from"].as_array().unwrap();
            let to = envelope["to"].as_array().unwrap();
            let date = &envelope["date"];

            assert!(envelope["id"].is_string(), "{envelope}");
            assert!(envelope["flags"].is_array(), "{envelope}");
            let subject = &envelope["subject"];
            assert!(subject.is_string() || subject.is_null(), "{envelope}");
            assert!(date.is_string() || date.is_null(), "{envelope}");
            let size = &envelope["size"];
            assert!(size.is_u64() || size.is_null(), "{envelope}");

            for address in from.iter().chain(to) {
                assert!(address["email"].is_string(), "{envelope}");
            }
        }
    }

    /// The section `name` of config.sample.toml, the paragraph its `# name`
    /// heading opens, uncommented: the first line setting each field, a
    /// later alternative of it left out (a secret's `raw` after its
    /// `command`), each key of `overrides` set to its value instead.
    pub fn sample_section(name: &str, overrides: &[(&str, &str)]) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.sample.toml");
        let sample = fs::read_to_string(path).unwrap();
        let heading = format!("# {name}");

        let lines = sample.lines().skip_while(|line| *line != heading).skip(1);
        let mut fields = Vec::new();
        let mut section = String::new();

        for line in lines.take_while(|line| !line.is_empty()) {
            let code = line.split('\t').next().unwrap_or_default();
            let code = code.strip_prefix('#').unwrap_or(code);

            let Some((key, _)) = code.split_once(" = ") else {
                continue;
            };

            let secret = key.strip_suffix(".raw").or(key.strip_suffix(".command"));
            let field = secret.unwrap_or(key);

            if fields.contains(&field) {
                continue;
            }

            fields.push(field);

            match overrides.iter().find(|(k, _)| *k == key) {
                Some((key, value)) => section.push_str(&format!("{key} = {value}\n")),
                None => section.push_str(&format!("{code}\n")),
            }
        }

        assert!(
            !section.is_empty(),
            "no {name} section in config.sample.toml"
        );
        section
    }

    /// The environment variable `name`, an empty value counting as unset,
    /// since a workflow maps a missing secret to an empty one.
    pub fn env_var(name: &str) -> Option<String> {
        env::var(name).ok().filter(|value| !value.is_empty())
    }

    /// [`env_var`] of each of `names`, failing the test with every one of
    /// them unset.
    pub fn require_env<const N: usize>(names: [&str; N]) -> [String; N] {
        let values = names.map(env_var);
        let unset: Vec<_> = names
            .iter()
            .zip(&values)
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| *name)
            .collect();

        assert!(
            unset.is_empty(),
            "set {} to run this test",
            unset.join(", ")
        );
        values.map(Option::unwrap)
    }

    /// A message id no mailbox holds, given to a write beside a real one.
    pub const BOGUS_ID: &str = "bogus";

    /// A name no earlier run left behind, for the mailboxes and the message
    /// a write test makes.
    pub fn throwaway_tag() -> String {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        format!("himalaya-live-{}-{}", now.as_secs(), process::id())
    }

    /// A message from and to `address`, its subject `tag`.
    pub fn throwaway_message(tag: &str, address: &str) -> String {
        format!(
            "From: {address}\r\nTo: {address}\r\nSubject: {tag}\r\n\
             Date: Sat, 14 Nov 2026 12:00:00 +0000\r\n\
             Message-ID: <{tag}@himalaya.test>\r\n\r\nA throwaway message.\r\n"
        )
    }

    /// Fails unless `write` acted on `count` messages and names [`BOGUS_ID`]
    /// alone in its `errors`, under `message-not-found`.
    pub fn assert_bogus_id(write: &Value, count: u64) {
        assert_eq!(write["count"], count, "{write}");

        let errors = write["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{write}");
        assert_eq!(errors[0]["id"], BOGUS_ID, "{write}");
        assert_eq!(errors[0]["code"], "message-not-found", "{write}");
    }

    /// The commands undoing what a write test made, run when it ends,
    /// whether it passed or not, their failures ignored.
    pub struct Cleanup<'a> {
        run: &'a dyn Fn(&[&str]) -> Output,
        later: Vec<Vec<String>>,
    }

    impl<'a> Cleanup<'a> {
        /// A cleanup running its commands through `run`.
        pub fn new(run: &'a dyn Fn(&[&str]) -> Output) -> Self {
            Self {
                run,
                later: Vec::new(),
            }
        }

        /// Runs `args` when the test ends, the latest given first.
        pub fn later(&mut self, args: &[&str]) {
            self.later
                .push(args.iter().map(ToString::to_string).collect());
        }
    }

    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            for args in self.later.iter().rev() {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                (self.run)(&args);
            }
        }
    }
}

use crate::common::TOKEN_COMMAND;

/// The lines of an Exchange Online IMAP and SMTP account authenticating
/// `user`, a TOML string, with XOAUTH2, both tokens read through
/// [`TOKEN_COMMAND`].
fn exchange_account(user: &str) -> String {
    let token = TOKEN_COMMAND;

    format!(
        "imap.server = \"outlook.office365.com\"\n\
         imap.sasl.xoauth2.username = {user}\n\
         imap.sasl.xoauth2.token.command = {token}\n\
         smtp.server = \"smtp://smtp.office365.com:587\"\n\
         smtp.starttls = true\n\
         smtp.sasl.xoauth2.username = {user}\n\
         smtp.sasl.xoauth2.token.command = {token}"
    )
}

mod anonymous {
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use crate::{common::*, exchange_account};

    /// What Himalaya says of a request Graph refuses.
    const GRAPH_REFUSED: &str = "HTTP 401";

    /// What Himalaya says of an IMAP or SMTP authentication Exchange
    /// refuses.
    const XOAUTH2_REFUSED: &str = "XOAUTH2 failed";

    /// Writes the sample's Graph account, its token read through
    /// [`TOKEN_COMMAND`].
    fn write_graph_account(dir: &Path) -> PathBuf {
        let token = [("msgraph.auth.token.command", TOKEN_COMMAND)];
        let section = sample_section("Microsoft Graph", &token);
        write_config(dir, "microsoft", &section)
    }

    /// Writes an Exchange IMAP and SMTP account, both tokens read through
    /// [`TOKEN_COMMAND`].
    fn write_imap_account(dir: &Path) -> PathBuf {
        let account = exchange_account("\"alice@example.org\"");
        write_config(dir, "microsoft", &account)
    }

    /// The accounts the suite writes load, offline: a sample change
    /// breaking them fails here rather than against Microsoft.
    #[test]
    fn the_accounts_load() {
        let dir = TempDir::new().unwrap();
        let list = ["--json", "account", "list"];

        let config = write_graph_account(dir.path());
        json(&himalaya(&config, MADE_UP, &list), 0);

        let config = write_imap_account(dir.path());
        json(&himalaya(&config, MADE_UP, &list), 0);
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn graph_account_check_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_graph_account(dir.path());

        let out = himalaya(&config, MADE_UP, &["--json", "account", "check"]);
        let report = json_check_failure(&out, GRAPH_REFUSED);

        assert_eq!(report["backends"][0]["backend"], "msgraph", "{report}");
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn graph_envelope_list_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_graph_account(dir.path());

        let out = himalaya(&config, MADE_UP, &["--json", "envelope", "list"]);
        json_failure(&out, GRAPH_REFUSED);
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn imap_smtp_account_check_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path());

        let out = himalaya(&config, MADE_UP, &["--json", "account", "check"]);
        let report = json_check_failure(&out, XOAUTH2_REFUSED);

        let backends = &report["backends"];
        assert_eq!(backends[0]["backend"], "imap", "{report}");
        assert_eq!(backends[1]["backend"], "smtp", "{report}");
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn imap_envelope_list_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path());

        let out = himalaya(&config, MADE_UP, &["--json", "envelope", "list"]);
        json_failure(&out, XOAUTH2_REFUSED);
    }
}

mod credentialed {
    use std::{
        path::{Path, PathBuf},
        process::Output,
        sync::OnceLock,
    };

    use himalaya::app::App;
    use io_net_std::view::NetView;
    use io_oauth::{
        client::{Oauth20Run, Oauth20Session},
        rfc6749::client_credentials::Oauth20ClientCredentialsRequestParams,
    };
    use secrecy::{ExposeSecret, SecretString};
    use tempfile::TempDir;

    use crate::{common::*, exchange_account};

    /// The mailbox read when `HIMALAYA_MICROSOFT_USER` is unset.
    const USER: &str = "microsoft@pimalaya.onmicrosoft.com";

    /// The scope of an app-only Graph token.
    const GRAPH_SCOPE: &str = "https://graph.microsoft.com/.default";

    /// The scope of an app-only Exchange IMAP token.
    const IMAP_SCOPE: &str = "https://outlook.office365.com/.default";

    /// A token of the test registration for `scope`, through the client
    /// credentials grant.
    fn mint(scope: &str) -> String {
        let [tenant, client_id, secret] = require_env([
            "HIMALAYA_MICROSOFT_TENANT_ID",
            "HIMALAYA_MICROSOFT_CLIENT_ID",
            "HIMALAYA_MICROSOFT_CLIENT_SECRET",
        ]);
        let endpoint = format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token");

        let mut app = App::open(NetView::default());
        let mut session = Oauth20Session::new(endpoint.parse().unwrap(), client_id);
        session.client_secret = Some(SecretString::from(secret));

        let params = Oauth20ClientCredentialsRequestParams {
            scope: [scope.into()].into(),
        };

        match app.oauth20_client_credentials_request(&mut session, params) {
            Ok(Ok(success)) => success.access_token.expose_secret().to_owned(),
            Ok(Err(err)) => panic!("token refused: {:?}", err.error_description),
            Err(err) => panic!("token request failed: {err}"),
        }
    }

    /// A Graph token, minted once per run.
    fn graph_token() -> &'static str {
        static TOKEN: OnceLock<String> = OnceLock::new();
        TOKEN.get_or_init(|| mint(GRAPH_SCOPE))
    }

    /// An Exchange IMAP token, minted once per run.
    fn imap_token() -> &'static str {
        static TOKEN: OnceLock<String> = OnceLock::new();
        TOKEN.get_or_init(|| mint(IMAP_SCOPE))
    }

    /// The mailbox the suite reads.
    fn address() -> String {
        env_var("HIMALAYA_MICROSOFT_USER").unwrap_or_else(|| USER.to_owned())
    }

    /// The mailbox the suite reads, as a TOML string.
    fn user() -> String {
        format!("\"{}\"", address())
    }

    /// Writes the sample's Graph account on the test mailbox, its token
    /// read through [`TOKEN_COMMAND`].
    fn write_graph_account(dir: &Path) -> PathBuf {
        let user = user();
        let overrides = [
            ("msgraph.auth.token.command", TOKEN_COMMAND),
            ("msgraph.user-id", user.as_str()),
        ];

        let section = sample_section("Microsoft Graph", &overrides);
        write_config(dir, "microsoft", &section)
    }

    /// Writes an Exchange IMAP and SMTP account on the test mailbox, both
    /// tokens read through [`TOKEN_COMMAND`]. The suite never reaches SMTP.
    fn write_imap_account(dir: &Path) -> PathBuf {
        let account = exchange_account(&user());
        write_config(dir, "microsoft", &account)
    }

    #[test]
    #[ignore = "requires Microsoft credentials and --ignored"]
    fn graph_account_check() {
        let dir = TempDir::new().unwrap();
        let config = write_graph_account(dir.path());

        let out = himalaya(&config, graph_token(), &["--json", "account", "check"]);
        let report = json(&out, 0)["accounts"][0].clone();

        assert_eq!(report["backends"][0]["backend"], "msgraph", "{report}");
        assert_eq!(report["backends"][0]["ok"], true, "{report}");
    }

    #[test]
    #[ignore = "requires Microsoft credentials and --ignored"]
    fn graph_mailbox_list() {
        let dir = TempDir::new().unwrap();
        let config = write_graph_account(dir.path());

        let out = himalaya(&config, graph_token(), &["--json", "mailbox", "list"]);
        assert_mailboxes(&json(&out, 0));
    }

    #[test]
    #[ignore = "requires Microsoft credentials and --ignored"]
    fn graph_envelope_list() {
        let dir = TempDir::new().unwrap();
        let config = write_graph_account(dir.path());

        let args = ["--json", "envelope", "list", "-s", "5"];
        let out = himalaya(&config, graph_token(), &args);
        assert_envelopes(&json(&out, 0), 5);
    }

    /// The `msgraph` protocol commands print Graph's answers as Graph sent
    /// them: a folder, a page of messages and one of them, the next link
    /// lifted into `nextPage`, and a raw request.
    #[test]
    #[ignore = "requires Microsoft credentials and --ignored"]
    fn graph_protocol_reads_print_as_graph_sent_them() {
        let dir = TempDir::new().unwrap();
        let config = write_graph_account(dir.path());
        let run = |args: &[&str]| {
            let args = [&["--json", "msgraph"][..], args].concat();
            json(&himalaya(&config, graph_token(), &args), 0)
        };

        let inbox = run(&["mail-folders", "get", "inbox"]);
        assert!(inbox["id"].is_string(), "{inbox}");
        assert!(inbox["displayName"].is_string(), "{inbox}");

        let page = run(&["messages", "list", "-f", "inbox", "--top", "1"]);
        let first = &page["messages"][0];
        assert!(
            first["subject"].is_string() || first["subject"].is_null(),
            "{page}"
        );
        assert!(page.get("@odata.nextLink").is_none(), "{page}");
        let id = first["id"].as_str().unwrap();

        let message = run(&["messages", "get", id]);
        assert_eq!(message["id"], id, "{message}");
        assert!(message["@odata.etag"].is_string(), "{message}");

        if let Some(next) = page["nextPage"].as_str() {
            let resumed = run(&["messages", "list", "--page-token", next]);
            assert!(resumed["messages"].is_array(), "{resumed}");
        }

        let path = format!("users/{}/mailFolders/inbox", address());
        let raw = run(&["request", "get", &path]);
        assert_eq!(raw["response"]["id"], inbox["id"], "{raw}");
    }

    /// A throwaway draft is flagged beside an unknown id, moved to the
    /// archive, trashed, then deleted, each write through `$batch`; the
    /// message goes either way.
    #[test]
    #[ignore = "requires Microsoft credentials and --ignored"]
    fn graph_writes() {
        let dir = TempDir::new().unwrap();
        let config = write_graph_account(dir.path());
        let run = |args: &[&str]| himalaya(&config, graph_token(), args);
        let mut cleanup = Cleanup::new(&run);

        let tag = throwaway_tag();
        let raw = throwaway_message(&tag, &address());
        let args = [
            "--json", "msgraph", "messages", "create", "-f", "drafts", &raw,
        ];
        let created = json(&run(&args), 0);
        let id = created["id"].as_str().unwrap().to_owned();
        cleanup.later(&["msgraph", "messages", "delete", &id]);

        let args = ["--json", "flag", "add", "-m", "drafts", "--flag", "flagged"];
        let flagged = json(&run(&[&args[..], &[&id, BOGUS_ID]].concat()), 3);
        assert_bogus_id(&flagged, 1);

        let args = [
            "--json", "message", "move", "-f", "drafts", "-t", "archive", &id,
        ];
        let moved = json(&run(&args), 0);
        assert_eq!(moved["count"], 1, "{moved}");

        let id = find_by_subject(&run, "archive", &tag);
        cleanup.later(&["msgraph", "messages", "delete", &id]);

        let args = ["--json", "message", "delete", "-m", "archive", &id];
        let trashed = json(&run(&args), 0);
        assert_eq!(trashed["count"], 1, "{trashed}");

        let id = find_by_subject(&run, "trash", &tag);
        cleanup.later(&["msgraph", "messages", "delete", &id]);

        let args = ["--json", "message", "delete", "-m", "trash", &id];
        let deleted = json(&run(&args), 0);
        assert_eq!(deleted["count"], 1, "{deleted}");
    }

    /// The id of the message of `mailbox` whose subject is `subject`,
    /// among its most recent ones.
    fn find_by_subject(run: &dyn Fn(&[&str]) -> Output, mailbox: &str, subject: &str) -> String {
        let args = ["--json", "envelope", "list", "-m", mailbox, "-s", "50"];
        let list = json(&run(&args), 0);

        let envelopes = list["envelopes"].as_array().unwrap();
        let envelope = envelopes.iter().find(|e| e["subject"] == subject);
        let envelope = envelope.unwrap_or_else(|| panic!("no `{subject}` in {list}"));
        envelope["id"].as_str().unwrap().to_owned()
    }

    #[test]
    #[ignore = "requires Microsoft credentials and --ignored"]
    fn imap_account_check() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path());

        let args = ["--json", "--backend", "imap", "account", "check"];
        let report = json(&himalaya(&config, imap_token(), &args), 0)["accounts"][0].clone();

        assert_eq!(report["backends"][0]["backend"], "imap", "{report}");
        assert_eq!(report["backends"][0]["ok"], true, "{report}");
        assert_eq!(report["backends"].as_array().unwrap().len(), 1, "{report}");
    }

    #[test]
    #[ignore = "requires Microsoft credentials and --ignored"]
    fn imap_mailbox_list() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path());

        let out = himalaya(&config, imap_token(), &["--json", "mailbox", "list"]);
        assert_mailboxes(&json(&out, 0));
    }

    #[test]
    #[ignore = "requires Microsoft credentials and --ignored"]
    fn imap_envelope_list() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path());

        let args = ["--json", "envelope", "list", "-s", "5"];
        let out = himalaya(&config, imap_token(), &args);
        assert_envelopes(&json(&out, 0), 5);
    }
}
