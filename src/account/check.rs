//! # Account check
//!
//! The `account check` command, opening one connection per configured
//! backend so a credential or an endpoint fails here rather than in the
//! middle of a real command.

#[cfg(feature = "mbox")]
use std::fs::File;
use std::path::PathBuf;

use anyhow::Result;
#[cfg(feature = "mbox")]
use anyhow::bail;
use clap::Parser;
use io_pim_backends::BackendKind;
#[cfg(bindings)]
use pimalaya_cli::account::BackendCheckTls;
use pimalaya_cli::{
    account::{AccountCheck, AccountCheckEvent, AccountCheckOutput, BackendCheck},
    error::PartialOutcome,
    printer::Printer,
};
#[cfg(network)]
use pimalaya_config::net::{RustlsCryptoConfig, TlsConfig, TlsProviderConfig};

#[cfg(bindings)]
use crate::client::Client;
#[cfg(any(feature = "jmap", feature = "gmail", feature = "msgraph"))]
use crate::client::{endpoint, opened};
use crate::{
    config::account::AccountConfig,
    error::code::ErrorCode,
    session::LoadedAccount,
    unified::{backend::COMPILED, capability::allows},
};

/// Validate the account configuration.
///
/// Every backend `--backend` allows is opened, which exercises the same
/// handshake and authentication paths a real command takes. The report
/// names each backend, whether it answered and, for a connection over
/// TLS, the TLS it was configured with: its own `tls` block over the
/// account's.
///
/// Each backend prints an event as soon as it is checked, a sentence such
/// as `Checking imap… OK, TLS` or `… FAIL (<why>)` on a terminal (none
/// when stdout is redirected), then a blank line and the report: how many
/// backends answered, then each failed one and why. A failed backend
/// exits the command with status 3, the report being the output rather
/// than a failure object.
///
/// JSON output: one `{"event": "backend-checked", "account", "backend",
/// "ok", "code", "error", "tls"}` line per backend as it is checked, then
/// `{"accounts": [{"account", "backends": [{"backend", "ok", "code",
/// "error", "tls"}]}]}`.
#[derive(Debug, Parser)]
pub struct AccountCheckCommand;

impl AccountCheckCommand {
    /// Checks every allowed backend of the account, printing each as soon
    /// as it is checked, then the report, failing when one did not answer.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        config_paths: &[PathBuf],
        account_name: Option<&str>,
        backend: Option<BackendKind>,
    ) -> Result<()> {
        let loaded = LoadedAccount::load(config_paths, account_name)?;
        let (name, account_config) = (loaded.name.clone(), &loaded.config);

        let kinds = COMPILED.iter().copied();
        let kinds = kinds.filter(|kind| allows(backend, *kind) && declares(account_config, *kind));
        let kinds = Vec::from_iter(kinds);

        if kinds.is_empty() {
            return Err(account_config.no_backend_error(&name, backend, COMPILED));
        }

        #[cfg(bindings)]
        let mut client = Client::new(&loaded, None);
        #[cfg(not(bindings))]
        let mut client = ();
        let mut backends: Vec<BackendCheck<ErrorCode>> = Vec::new();

        for kind in &kinds {
            let Some(check) = check_backend(*kind, account_config, &mut client) else {
                continue;
            };

            printer.event(AccountCheckEvent::BackendChecked {
                account: name.clone(),
                check: check.clone(),
                last: backends.len() + 1 == kinds.len(),
            })?;
            backends.push(check);
        }

        let output = AccountCheckOutput {
            accounts: vec![AccountCheck {
                account: name,
                backends,
            }],
        };

        let ok = output.ok();
        printer.out(output)?;

        if !ok {
            return Err(PartialOutcome::default().into());
        }

        Ok(())
    }
}

/// Whether the account declares a block for `kind`.
#[cfg_attr(not(bindings), allow(unused_variables))]
fn declares(config: &AccountConfig, kind: BackendKind) -> bool {
    match kind {
        #[cfg(feature = "imap")]
        BackendKind::Imap => config.imap.is_some(),
        #[cfg(feature = "jmap")]
        BackendKind::Jmap => config.jmap.is_some(),
        #[cfg(feature = "gmail")]
        BackendKind::Gmail => config.gmail.is_some(),
        #[cfg(feature = "msgraph")]
        BackendKind::Msgraph => config.msgraph.is_some(),
        #[cfg(feature = "maildir")]
        BackendKind::Maildir => config.maildir.is_some(),
        #[cfg(feature = "mbox")]
        BackendKind::Mbox => config.mbox.is_some(),
        #[cfg(feature = "pimdir")]
        BackendKind::Pimdir => config.pimdir.is_some(),
        #[cfg(feature = "smtp")]
        BackendKind::Smtp => config.smtp.is_some(),
        #[cfg(feature = "sieve")]
        BackendKind::Sieve => config.sieve.is_some(),
        _ => false,
    }
}

/// Checks the block the account declares for `kind`, `None` when it
/// declares none.
#[cfg_attr(not(network), allow(unused_variables))]
fn check_backend(
    kind: BackendKind,
    config: &AccountConfig,
    #[cfg(bindings)] client: &mut Client,
    #[cfg(not(bindings))] _client: &mut (),
) -> Option<BackendCheck<ErrorCode>> {
    match kind {
        #[cfg(feature = "imap")]
        BackendKind::Imap => {
            let imap_config = config.imap.as_ref()?;
            let result = client.open(BackendKind::Imap);
            let encrypted = crate::config::pim::parse_imap_server(&imap_config.server)
                .is_ok_and(|server| server.scheme() == "imaps" || imap_config.starttls);
            let tls = tls_check(&imap_config.tls, encrypted);
            Some(check("imap", result, tls))
        }
        #[cfg(feature = "jmap")]
        BackendKind::Jmap => {
            let jmap_config = config.jmap.as_ref()?;
            let result = connect_jmap(client);
            let encrypted = crate::config::pim::parse_jmap_server(&jmap_config.server)
                .is_ok_and(|server| server.scheme() == "https");
            let tls = tls_check(&jmap_config.tls, encrypted);
            Some(check("jmap", result, tls))
        }
        #[cfg(feature = "gmail")]
        BackendKind::Gmail => {
            let gmail_config = config.gmail.as_ref()?;
            let result = connect_gmail(client);
            Some(check("gmail", result, tls_check(&gmail_config.tls, true)))
        }
        #[cfg(feature = "msgraph")]
        BackendKind::Msgraph => {
            let msgraph_config = config.msgraph.as_ref()?;
            let result = connect_msgraph(client);
            let tls = tls_check(&msgraph_config.tls, true);
            Some(check("msgraph", result, tls))
        }
        #[cfg(feature = "maildir")]
        BackendKind::Maildir => {
            let maildir_config = config.maildir.as_ref()?;
            Some(check("maildir", connect_maildir(maildir_config), None))
        }
        #[cfg(feature = "mbox")]
        BackendKind::Mbox => {
            let mbox_config = config.mbox.as_ref()?;
            Some(check("mbox", connect_mbox(mbox_config), None))
        }
        #[cfg(feature = "pimdir")]
        BackendKind::Pimdir => {
            let pimdir_config = config.pimdir.as_ref()?;
            Some(check("pimdir", connect_pimdir(pimdir_config), None))
        }
        #[cfg(feature = "smtp")]
        BackendKind::Smtp => {
            let smtp_config = config.smtp.as_ref()?;
            let result = client.open(BackendKind::Smtp);
            let encrypted = crate::config::pim::parse_smtp_server(&smtp_config.server)
                .is_ok_and(|server| server.scheme() == "smtps" || smtp_config.starttls);
            let tls = tls_check(&smtp_config.tls, encrypted);
            Some(check("smtp", result, tls))
        }
        #[cfg(feature = "sieve")]
        BackendKind::Sieve => {
            let sieve_config = config.sieve.as_ref()?;
            let result = client.open(BackendKind::Sieve);
            let encrypted = crate::sieve::client::parse_sieve_server(&sieve_config.server)
                .is_ok_and(|server| {
                    let starttls = sieve_config.starttls.unwrap_or(server.scheme() == "sieve");
                    server.scheme() == "sieves" || starttls
                });
            let tls = tls_check(&sieve_config.tls, encrypted);
            Some(check("sieve", result, tls))
        }
        _ => None,
    }
}

/// Opens the JMAP session, then asks an echo (RFC 8620 §4) of the API it
/// names: one out of reach fails every command, so it fails the check.
#[cfg(feature = "jmap")]
fn connect_jmap(client: &mut Client) -> Result<()> {
    use io_jmap::{
        client::JmapRun,
        rfc8620::{JMAP_CORE_CAPABILITY, request::JmapRequest},
    };
    use serde_json::json;

    client.open(BackendKind::Jmap)?;
    let session = opened(endpoint!(client, Jmap)?)?;
    let echo = JmapRequest {
        using: vec![String::from(JMAP_CORE_CAPABILITY)],
        method_calls: vec![(String::from("Core/echo"), json!({}), String::from("c0"))],
        created_ids: None,
    };
    client.app.jmap_raw(session, echo)?;

    Ok(())
}

/// Opens the Gmail session and fetches the account profile.
#[cfg(feature = "gmail")]
fn connect_gmail(client: &mut Client) -> Result<()> {
    use io_gmail::v1::client::GmailRun;

    client.open(BackendKind::Gmail)?;
    let session = opened(endpoint!(client, Gmail)?)?;
    client.app.gmail_profile_get(session)?;

    Ok(())
}

/// Opens the Microsoft Graph session and fetches the signed-in user.
#[cfg(feature = "msgraph")]
fn connect_msgraph(client: &mut Client) -> Result<()> {
    use io_msgraph::v1::client::MsgraphRun;

    client.open(BackendKind::Msgraph)?;
    let session = opened(endpoint!(client, Msgraph)?)?;
    client.app.msgraph_user_get(session)?;

    Ok(())
}

/// Checks that the Maildir root is a directory and lists its Maildirs, so
/// a store the listing cannot walk fails here rather than on first use.
#[cfg(feature = "maildir")]
fn connect_maildir(maildir_config: &crate::config::maildir::MaildirConfig) -> Result<()> {
    use io_free::run::Run;
    use io_pim::mail::mailbox::{PimMailboxList, PimMailboxListParams};

    use crate::{app::App, error::pim::report};

    let maildir = crate::config::pim::maildir_config(maildir_config);
    let params = PimMailboxListParams {
        counts: false,
        aliases: &[],
    };
    let mut session = ();
    let listed = App::local().run(|io| maildir.mailbox_list(io, &mut session, &params));
    listed.map_err(report)?;

    Ok(())
}

/// Checks that the mbox root is a directory and the spool, when set, a
/// readable file, not a directory.
#[cfg(feature = "mbox")]
fn connect_mbox(mbox_config: &crate::config::mbox::MboxConfig) -> Result<()> {
    if !mbox_config.root.is_dir() {
        bail!(
            "Mbox root `{}` does not exist or is not a directory",
            mbox_config.root.display()
        );
    }

    let Some(inbox) = &mbox_config.inbox else {
        return Ok(());
    };

    if inbox.is_dir() {
        bail!(
            "Mbox spool `{}` is a directory: set `mbox.inbox` to the spool file",
            inbox.display()
        );
    }

    if let Err(err) = File::open(inbox) {
        bail!("Cannot open mbox spool `{}`: {err}", inbox.display());
    }

    Ok(())
}

/// Opens the pimdir store as a reader and a probed producer, so a missing,
/// foreign or busy store fails here rather than on the first read or write.
///
/// The probe takes and releases the staging lock without waiting on a
/// collector, and the database's write lock, writing nothing.
#[cfg(feature = "pimdir")]
fn connect_pimdir(pimdir_config: &crate::config::pimdir::PimdirConfig) -> Result<()> {
    use anyhow::Context;
    use io_pim::capability::PimDomain;
    use io_pimdir::client::pim::PimdirPimSession;

    use crate::{config::pim, error::pimdir::pimdir_failure};

    let config = pim::pimdir_config(pimdir_config);
    let pimdir = PimdirPimSession::open(&config).map_err(pimdir_failure)?;
    pimdir.account(PimDomain::Mail).map_err(pimdir_failure)?;
    pimdir.list_mailboxes(false).map_err(pimdir_failure)?;
    pimdir
        .producer(PimDomain::Mail)
        .map_err(pimdir_failure)?
        .probe()
        .map_err(crate::error::pimdir::pimdir_error)
        .with_context(|| format!("Probe pimdir store `{}`", pimdir_config.root.display()))
}

/// Folds a connection attempt to `backend` into its outcome, coded as a
/// one-shot run codes its failure, beside the TLS it went over.
#[cfg(bindings)]
fn check(
    backend: &'static str,
    result: Result<()>,
    tls: Option<BackendCheckTls>,
) -> BackendCheck<ErrorCode> {
    let mut check = BackendCheck::new(backend, result.map_err(crate::error::report::coded));
    check.tls = tls;
    check
}

/// The TLS `tls` configures for an `encrypted` connection, each part
/// `null` where the build's default answers; `null` for a cleartext one.
#[cfg(network)]
fn tls_check(tls: &TlsConfig, encrypted: bool) -> Option<BackendCheckTls> {
    if !encrypted {
        return None;
    }

    let provider = tls.provider.as_ref().map(|provider| match provider {
        TlsProviderConfig::Rustls => "rustls",
        TlsProviderConfig::NativeTls => "native-tls",
    });
    let crypto = tls.rustls.crypto.as_ref().map(|crypto| match crypto {
        RustlsCryptoConfig::Aws => "aws",
        RustlsCryptoConfig::Ring => "ring",
    });

    Some(BackendCheckTls {
        provider: provider.map(String::from),
        crypto: crypto.map(String::from),
        cert: tls.cert.as_ref().map(|cert| cert.display().to_string()),
        client_cert: tls.client.as_ref().map(|c| c.cert.display().to_string()),
    })
}

#[cfg(all(test, feature = "pimdir"))]
mod tests {
    use std::{
        fmt,
        fs::{self, OpenOptions},
    };

    use anyhow::Result;
    use io_pimdir::client::PimdirStore;
    use pimalaya_cli::{
        error::{code_of, partial_outcome_of},
        output::Bytes,
        printer::Printer,
    };
    use serde::Serialize;

    use crate::{
        account::check::{AccountCheckCommand, connect_pimdir},
        config::pimdir::PimdirConfig,
        error::code::ErrorCode,
    };

    /// A printer keeping what it is handed, as text.
    #[derive(Default)]
    struct Capture(String);

    impl Printer for Capture {
        fn out<T: fmt::Display + Serialize>(&mut self, data: T) -> Result<()> {
            self.0.push_str(&data.to_string());
            Ok(())
        }

        fn event<T: fmt::Display + Serialize>(&mut self, event: T) -> Result<()> {
            self.0.push_str(&event.to_string());
            Ok(())
        }

        fn out_bytes(&mut self, bytes: Bytes) -> Result<()> {
            self.0.push_str(&String::from_utf8_lossy(&bytes.data));
            Ok(())
        }

        fn is_json(&self) -> bool {
            false
        }
    }

    /// A pimdir-only account is checked, not refused as backendless; a
    /// dead store is reported with why and exits with the partial status.
    #[test]
    fn a_pimdir_account_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        let config = dir.path().join("config.toml");
        std::fs::write(
            &config,
            format!(
                "[accounts.test]\ndefault = true\npimdir.root = {:?}\n",
                store.display().to_string(),
            ),
        )
        .unwrap();
        let check = || {
            let mut printer = Capture::default();
            let result = AccountCheckCommand.execute(
                &mut printer,
                std::slice::from_ref(&config),
                None,
                None,
            );
            (result, printer.0)
        };

        let (result, out) = check();
        let err = result.unwrap_err();
        assert_eq!(partial_outcome_of(&err).map(|o| o.status()), Some(3));
        let failed = "Checking pimdir… FAIL (No pimdir store";
        assert!(out.starts_with(failed), "{out}");
        let report = "\n\n0/1 backends of test answered, failed:\npimdir:  FAIL (No pimdir store";
        assert!(out.contains(report), "{out}");

        io_pimdir::client::PimdirStore::open(&store)
            .unwrap()
            .ensure_collection("imap/INBOX", "message/rfc822")
            .unwrap();
        let (result, out) = check();
        result.unwrap();
        let expected = "Checking pimdir… OK\n\n1/1 backends of test answered\n";
        assert_eq!(out, expected);
    }

    /// A collector holding the staging lock fails the check at once with
    /// `store-busy`, and the check stages nothing into the blob tree.
    #[test]
    fn a_held_staging_lock_fails_the_check_as_busy() {
        let dir = tempfile::tempdir().unwrap();
        PimdirStore::open(dir.path())
            .unwrap()
            .ensure_collection("imap/INBOX", "message/rfc822")
            .unwrap();
        let collector = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.path().join("objects.lock"))
            .unwrap();
        collector.try_lock().unwrap();

        let config = PimdirConfig {
            root: dir.path().to_path_buf(),
            account: None,
        };
        let err = connect_pimdir(&config).unwrap_err();
        assert_eq!(code_of(&err), Some(ErrorCode::StoreBusy), "{err:#}");

        drop(collector);
        connect_pimdir(&config).unwrap();

        let objects = dir.path().join("objects");
        let left: Vec<_> = match fs::read_dir(&objects) {
            Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        };
        assert!(left.is_empty(), "{left:?}");
    }
}

#[cfg(all(test, feature = "mbox"))]
mod mbox_tests {
    use crate::{
        account::check::connect_mbox,
        config::mbox::{MboxConfig, MboxFormatConfig},
    };

    #[test]
    fn a_spool_directory_fails_the_check_naming_the_key() {
        let root = tempfile::tempdir().unwrap();
        let config = MboxConfig {
            root: root.path().to_path_buf(),
            inbox: Some(root.path().to_path_buf()),
            format: MboxFormatConfig::Mboxrd,
            thunderbird: false,
            lock: Default::default(),
        };

        let err = connect_mbox(&config).unwrap_err().to_string();
        assert!(err.contains("`mbox.inbox`"), "{err}");
    }
}

#[cfg(all(test, feature = "maildir"))]
mod maildir_tests {
    use std::{fs, path::Path};

    use io_free::run::Run;
    use io_pim::{
        error::PimErrorCode,
        mail::mailbox::{PimMailboxList, PimMailboxListParams},
    };

    use crate::{
        account::check::connect_maildir,
        app::App,
        config::{maildir::MaildirConfig, pim::maildir_config},
    };

    /// The configuration of the store at `root`.
    fn config(root: &Path) -> MaildirConfig {
        MaildirConfig {
            root: root.to_path_buf(),
            keywords: Default::default(),
            layout: Default::default(),
        }
    }

    /// Makes the empty Maildir `name` under the store at `root`.
    fn maildir(root: &Path, name: &str) {
        for subdir in ["cur", "new", "tmp"] {
            fs::create_dir_all(root.join(name).join(subdir)).unwrap();
        }
    }

    #[test]
    fn a_store_with_dovecot_files_checks_and_a_missing_root_fails() {
        let dir = tempfile::tempdir().unwrap();
        maildir(dir.path(), "A");
        fs::write(dir.path().join("A/dovecot-uidlist"), b"").unwrap();
        fs::write(dir.path().join("A/dovecot-keywords"), b"").unwrap();
        connect_maildir(&config(dir.path())).unwrap();

        let missing = config(&dir.path().join("missing"));
        let err = connect_maildir(&missing).unwrap_err().to_string();
        assert!(err.contains("does not exist"), "{err}");
    }

    /// An unreadable folder does not fail the check, the listing naming it
    /// as an item error.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_folder_is_an_item_error() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        maildir(dir.path(), "A");
        maildir(dir.path(), "Locked");
        let locked = dir.path().join("Locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        if fs::read_dir(&locked).is_ok() {
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }

        let checked = connect_maildir(&config(dir.path()));
        let pim = maildir_config(&config(dir.path()));
        let params = PimMailboxListParams {
            counts: false,
            aliases: &[],
        };
        let listed =
            App::local().run(|io| async move { pim.mailbox_list(io, &mut (), &params).await });
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        checked.unwrap();
        let listed = listed.unwrap();

        let names: Vec<_> = listed.mailboxes.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["A"]);
        let [(Some(id), error)] = listed.errors.as_slice() else {
            panic!("{:?}", listed.errors);
        };
        assert!(id.ends_with("Locked"), "{id}");
        assert!(matches!(error.code, PimErrorCode::MailboxUnreadable));
    }
}
