//! # Fastmail live suite
//!
//! The binary against Fastmail's JMAP server, on its session URL with a
//! made-up bearer token. Only a browser consent issues a Fastmail token, so
//! the suite is `anonymous` only and touches no account.
//!
//! Run with `cargo test --test fastmail -- --ignored`.

#![cfg(feature = "jmap")]

/// The helpers of this suite: the account configuration it writes and the
/// built binary run against it with an access token in its environment.
mod common {
    use std::{
        fs,
        path::{Path, PathBuf},
        process::{Command, Output, Stdio},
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
}

mod anonymous {
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use crate::common::*;

    /// What Himalaya says of a session the server refuses.
    const REFUSED: &str = "HTTP 401";

    /// Writes a Fastmail account, its token read through
    /// [`TOKEN_COMMAND`].
    fn write_account(dir: &Path) -> PathBuf {
        let lines = format!(
            "jmap.server = \"https://api.fastmail.com/jmap/session\"\njmap.auth.bearer.token.command = {TOKEN_COMMAND}"
        );
        write_config(dir, "fastmail", &lines)
    }

    /// The account the suite writes loads, offline.
    #[test]
    fn the_account_loads() {
        let dir = TempDir::new().unwrap();
        let config = write_account(dir.path());

        json(
            &himalaya(&config, MADE_UP, &["--json", "account", "list"]),
            0,
        );
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn jmap_account_check_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_account(dir.path());

        let out = himalaya(&config, MADE_UP, &["--json", "account", "check"]);
        let report = json_check_failure(&out, REFUSED);

        assert_eq!(report["backends"][0]["backend"], "jmap", "{report}");
    }

    #[test]
    #[ignore = "requires network and --ignored"]
    fn jmap_envelope_list_refused() {
        let dir = TempDir::new().unwrap();
        let config = write_account(dir.path());

        let out = himalaya(&config, MADE_UP, &["--json", "envelope", "list"]);
        json_failure(&out, REFUSED);
    }
}
