//! # Google live suite
//!
//! The binary against the Gmail API and Gmail's IMAP server. `anonymous`
//! runs a made-up token, touching no account. `credentialed` reads the
//! test Workspace's mailbox with a token the suite mints for a service
//! account acting as `HIMALAYA_GOOGLE_SERVICE_ACCOUNT_SUBJECT` (RFC 7523
//! section 2.1), its key read from `HIMALAYA_GOOGLE_SERVICE_ACCOUNT_KEY`
//! or the file `HIMALAYA_GOOGLE_SERVICE_ACCOUNT_KEY_FILE` names. It reads,
//! save `gmail_writes`, which removes the labels and the message it makes.
//!
//! The Gmail API account is the Gmail section of config.sample.toml. The
//! sample has no Gmail IMAP section, so that account is written here.
//!
//! Run with `cargo test --test google -- --ignored`. A failure never shows
//! a token: the binary reads it from its environment only.

#![cfg(all(feature = "gmail", feature = "imap"))]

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

    /// The content of the file the `{name}_FILE` variable names, or else of
    /// the variable `name`.
    pub fn env_content(name: &str) -> Option<String> {
        match env_var(&format!("{name}_FILE")) {
            Some(path) => Some(fs::read_to_string(path).unwrap()),
            None => env_var(name),
        }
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
        first: Vec<Vec<String>>,
        later: Vec<Vec<String>>,
    }

    impl<'a> Cleanup<'a> {
        /// A cleanup running its commands through `run`.
        pub fn new(run: &'a dyn Fn(&[&str]) -> Output) -> Self {
            Self {
                run,
                first: Vec::new(),
                later: Vec::new(),
            }
        }

        /// Runs `args` before the commands given to [`Self::later`].
        pub fn first(&mut self, args: &[&str]) {
            self.first
                .push(args.iter().map(ToString::to_string).collect());
        }

        /// Runs `args` last, the latest given first.
        pub fn later(&mut self, args: &[&str]) {
            self.later
                .push(args.iter().map(ToString::to_string).collect());
        }
    }

    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let later = self.later.iter().rev();

            for args in self.first.iter().chain(later) {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                (self.run)(&args);
            }
        }
    }
}

use std::path::{Path, PathBuf};

use crate::common::*;

/// Writes the sample's Gmail API account, its token read through
/// [`TOKEN_COMMAND`].
fn write_gmail_account(dir: &Path) -> PathBuf {
    let token = [("gmail.auth.token.command", TOKEN_COMMAND)];
    write_config(dir, "google", &sample_section("Gmail", &token))
}

/// Writes a Gmail IMAP account authenticating `user` with XOAUTH2, its
/// token read through [`TOKEN_COMMAND`].
fn write_imap_account(dir: &Path, user: &str) -> PathBuf {
    let lines = format!(
        "imap.server = \"imap.gmail.com\"\nimap.sasl.xoauth2.username = \"{user}\"\nimap.sasl.xoauth2.token.command = {TOKEN_COMMAND}"
    );
    write_config(dir, "google", &lines)
}

mod anonymous {
    use tempfile::TempDir;

    use crate::{common::*, write_gmail_account, write_imap_account};

    /// What Himalaya says of a request the Gmail API refuses.
    const GMAIL_REFUSED: &str = "HTTP 401";

    /// What Himalaya says of an IMAP authentication Gmail refuses.
    const IMAP_REFUSED: &str = "AUTHENTICATE XOAUTH2 failed";

    /// The user the made-up token claims to be.
    const USER: &str = "alice@example.org";

    /// The accounts the suite writes load, offline: a sample change
    /// breaking them fails here rather than against Google.
    #[test]
    fn the_accounts_load() {
        let dir = TempDir::new().unwrap();
        let list = ["--json", "account", "list"];

        let config = write_gmail_account(dir.path());
        json(&himalaya(&config, MADE_UP, &list), 0);

        let config = write_imap_account(dir.path(), USER);
        json(&himalaya(&config, MADE_UP, &list), 0);
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn gmail_account_check_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_gmail_account(dir.path());

        let out = himalaya(&config, MADE_UP, &["--json", "account", "check"]);
        let report = json_check_failure(&out, GMAIL_REFUSED);

        assert_eq!(report["backends"][0]["backend"], "gmail", "{report}");
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn gmail_envelope_list_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_gmail_account(dir.path());

        let out = himalaya(&config, MADE_UP, &["--json", "envelope", "list"]);
        json_failure(&out, GMAIL_REFUSED);
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn imap_account_check_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path(), USER);

        let out = himalaya(&config, MADE_UP, &["--json", "account", "check"]);
        let report = json_check_failure(&out, IMAP_REFUSED);

        assert_eq!(report["backends"][0]["backend"], "imap", "{report}");
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn imap_envelope_list_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path(), USER);

        let out = himalaya(&config, MADE_UP, &["--json", "envelope", "list"]);
        json_failure(&out, IMAP_REFUSED);
    }
}

mod credentialed {
    use std::{collections::BTreeSet, sync::OnceLock, time::Duration};

    use himalaya::app::App;
    use io_net_std::view::NetView;
    use io_oauth::{
        client::{Oauth20Run, Oauth20Session},
        rfc7523::{
            assertion::{Oauth20JwtBearerClaims, Oauth20JwtBearerKey},
            auth_grant::Oauth20JwtBearerGrantRequestParams,
        },
    };
    use secrecy::ExposeSecret;
    use serde_json::Value;
    use tempfile::TempDir;

    use crate::{common::*, write_gmail_account, write_imap_account};

    /// The user acted as when `HIMALAYA_GOOGLE_SERVICE_ACCOUNT_SUBJECT` is
    /// unset.
    const SUBJECT: &str = "google@pimalaya.org";

    /// The scope both the Gmail API and IMAP accept.
    const SCOPE: &str = "https://mail.google.com/";

    /// The variable holding the service account key.
    const KEY_VAR: &str = "HIMALAYA_GOOGLE_SERVICE_ACCOUNT_KEY";

    /// The user the service account acts as.
    fn subject() -> String {
        env_var("HIMALAYA_GOOGLE_SERVICE_ACCOUNT_SUBJECT").unwrap_or_else(|| SUBJECT.to_owned())
    }

    /// A token of the service account acting as [`subject`], minted once
    /// per run. A failure never shows the key, nor what it signed.
    fn token() -> &'static str {
        static TOKEN: OnceLock<String> = OnceLock::new();

        TOKEN.get_or_init(|| {
            let Some(key) = env_content(KEY_VAR) else {
                panic!("set {KEY_VAR} or {KEY_VAR}_FILE to run this test");
            };
            let key: Value = serde_json::from_str(&key)
                .unwrap_or_else(|_| panic!("{KEY_VAR} is not a service account key"));
            let (Some(email), Some(pem), Some(endpoint)) = (
                key["client_email"].as_str(),
                key["private_key"].as_str(),
                key["token_uri"].as_str(),
            ) else {
                panic!("{KEY_VAR} is not a service account key");
            };
            let signer = Oauth20JwtBearerKey::from_pkcs8_pem(pem)
                .unwrap_or_else(|_| panic!("{KEY_VAR} holds no PKCS#8 key"));

            let mut app = App::open(NetView::default());
            let mut session = Oauth20Session::new(endpoint.parse().unwrap(), email);

            let subject = subject();
            let claims = Oauth20JwtBearerClaims {
                iss: email.into(),
                sub: Some(subject.as_str().into()),
                scope: [SCOPE.into()].into(),
                ..Default::default()
            };
            let validity = Duration::from_secs(600);
            let assertion = session
                .jwt_bearer_assertion_sign(&signer, claims, None, validity)
                .unwrap_or_else(|_| panic!("cannot sign the assertion"));

            let params = Oauth20JwtBearerGrantRequestParams {
                assertion,
                scope: BTreeSet::new(),
            };

            match app.oauth20_jwt_bearer_grant_request(&mut session, params) {
                Ok(Ok(success)) => success.access_token.expose_secret().to_owned(),
                Ok(Err(err)) => panic!("token refused: {:?}", err.error_description),
                Err(err) => panic!("token request failed: {err}"),
            }
        })
    }

    #[test]
    #[ignore = "requires Google credentials and --ignored"]
    fn gmail_account_check() {
        let dir = TempDir::new().unwrap();
        let config = write_gmail_account(dir.path());

        let out = himalaya(&config, token(), &["--json", "account", "check"]);
        let report = json(&out, 0)["accounts"][0].clone();

        assert_eq!(report["backends"][0]["backend"], "gmail", "{report}");
        assert_eq!(report["backends"][0]["ok"], true, "{report}");
    }

    #[test]
    #[ignore = "requires Google credentials and --ignored"]
    fn gmail_mailbox_list() {
        let dir = TempDir::new().unwrap();
        let config = write_gmail_account(dir.path());

        let out = himalaya(&config, token(), &["--json", "mailbox", "list"]);
        assert_mailboxes(&json(&out, 0));
    }

    #[test]
    #[ignore = "requires Google credentials and --ignored"]
    fn gmail_envelope_list() {
        let dir = TempDir::new().unwrap();
        let config = write_gmail_account(dir.path());

        let args = ["--json", "envelope", "list", "-s", "5"];
        let out = himalaya(&config, token(), &args);
        assert_envelopes(&json(&out, 0), 5);
    }

    /// A throwaway message added under a throwaway label is flagged beside
    /// an unknown id, moved to a second label, trashed, then deleted, each
    /// write through a batch; the labels and the message go either way.
    #[test]
    #[ignore = "requires Google credentials and --ignored"]
    fn gmail_writes() {
        let dir = TempDir::new().unwrap();
        let config = write_gmail_account(dir.path());
        let run = |args: &[&str]| himalaya(&config, token(), args);
        let mut cleanup = Cleanup::new(&run);

        let tag = throwaway_tag();
        let from = format!("{tag}-a");
        let to = format!("{tag}-b");

        for name in [&from, &to] {
            let created = json(&run(&["--json", "mailbox", "create", name]), 0);
            let id = created["id"].as_str().unwrap().to_owned();
            cleanup.later(&["mailbox", "delete", &id]);
        }

        let raw = throwaway_message(&tag, &subject());
        let added = json(&run(&["--json", "message", "add", "-m", &from, &raw]), 0);
        let id = added["id"].as_str().unwrap().to_owned();
        cleanup.first(&["gmail", "messages", "delete", &id]);

        let args = ["--json", "flag", "add", "-m", &from, "--flag", "flagged"];
        let flagged = json(&run(&[&args[..], &[&id, BOGUS_ID]].concat()), 3);
        assert_bogus_id(&flagged, 1);

        let args = ["--json", "message", "move", "-f", &from, "-t", &to, &id];
        let moved = json(&run(&args), 0);
        assert_eq!(moved["count"], 1, "{moved}");

        let trashed = json(&run(&["--json", "message", "delete", "-m", &to, &id]), 0);
        assert_eq!(trashed["count"], 1, "{trashed}");

        let args = ["--json", "message", "delete", "-m", "trash", &id];
        let deleted = json(&run(&args), 0);
        assert_eq!(deleted["count"], 1, "{deleted}");
    }

    /// The `gmail` protocol commands print Gmail's answers as Gmail sent
    /// them: the profile, the labels, a page of messages, one message and
    /// its thread, the POP settings and a raw request.
    #[test]
    #[ignore = "requires Google credentials and --ignored"]
    fn gmail_protocol_reads_print_as_gmail_sent_them() {
        let dir = TempDir::new().unwrap();
        let config = write_gmail_account(dir.path());
        let run = |args: &[&str]| {
            let args = [&["--json", "gmail"][..], args].concat();
            json(&himalaya(&config, token(), &args), 0)
        };

        let profile = run(&["profile", "get"]);
        assert_eq!(profile["emailAddress"], subject(), "{profile}");
        assert!(profile["historyId"].is_string(), "{profile}");

        let labels = run(&["labels", "list"]);
        let listed = labels["labels"].as_array().unwrap();
        assert!(listed.iter().any(|l| l["id"] == "INBOX"), "{labels}");

        let inbox = run(&["labels", "get", "INBOX"]);
        assert_eq!(inbox["id"], "INBOX", "{inbox}");
        assert_eq!(inbox["type"], "system", "{inbox}");

        let page = run(&["messages", "list", "-l", "INBOX", "-s", "1"]);
        assert!(page["resultSizeEstimate"].is_u64(), "{page}");
        assert!(page.get("nextPageToken").is_none(), "{page}");
        let first = &page["messages"][0];
        let id = first["id"].as_str().unwrap();
        let thread_id = first["threadId"].as_str().unwrap();

        let args = [
            "messages", "get", id, "--format", "metadata", "--header", "Subject",
        ];
        let message = run(&args);
        assert_eq!(message["id"], id, "{message}");
        let headers = message["payload"]["headers"].as_array().unwrap();
        assert!(headers.iter().all(|h| h["name"] == "Subject"), "{message}");

        let thread = run(&["threads", "get", thread_id, "--format", "minimal"]);
        assert_eq!(thread["id"], thread_id, "{thread}");
        assert!(thread["messages"].is_array(), "{thread}");

        let pop = run(&["settings", "pop", "get"]);
        assert!(pop["accessWindow"].is_string(), "{pop}");

        let raw = run(&["request", "get", "users/me/labels/INBOX"]);
        assert_eq!(raw["response"]["id"], "INBOX", "{raw}");
    }

    #[test]
    #[ignore = "requires Google credentials and --ignored"]
    fn imap_account_check() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path(), &subject());

        let out = himalaya(&config, token(), &["--json", "account", "check"]);
        let report = json(&out, 0)["accounts"][0].clone();

        assert_eq!(report["backends"][0]["backend"], "imap", "{report}");
        assert_eq!(report["backends"][0]["ok"], true, "{report}");
    }

    #[test]
    #[ignore = "requires Google credentials and --ignored"]
    fn imap_mailbox_list() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path(), &subject());

        let out = himalaya(&config, token(), &["--json", "mailbox", "list"]);
        assert_mailboxes(&json(&out, 0));
    }

    #[test]
    #[ignore = "requires Google credentials and --ignored"]
    fn imap_envelope_list() {
        let dir = TempDir::new().unwrap();
        let config = write_imap_account(dir.path(), &subject());

        let args = ["--json", "envelope", "list", "-s", "5"];
        let out = himalaya(&config, token(), &args);
        assert_envelopes(&json(&out, 0), 5);
    }
}
