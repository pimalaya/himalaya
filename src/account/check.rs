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
#[cfg(any(backend, feature = "smtp", feature = "sieve"))]
use pimalaya_cli::account::BackendCheckTls;
use pimalaya_cli::{
    account::{AccountCheck, AccountCheckOutput, BackendCheck},
    error::PartialOutcome,
    printer::Printer,
};
#[cfg(network)]
use pimalaya_config::net::{RustlsCryptoConfig, TlsConfig, TlsProviderConfig};
#[cfg(any(
    feature = "imap",
    feature = "jmap",
    feature = "gmail",
    feature = "msgraph",
    feature = "smtp"
))]
use std::mem;

#[cfg(network)]
use crate::app::secret::SecretHost;
#[cfg(feature = "imap")]
use crate::config::imap::ImapConfig;
use crate::{cli::resolve_account, error::ErrorCode, unified::backend::Backend};

/// Validate the account configuration.
///
/// Every backend `--backend` allows is opened, which exercises the same
/// handshake and authentication paths a real command takes. The report
/// names each backend, whether it answered and, for a connection over
/// TLS, the TLS it was configured with: its own `tls` block over the
/// account's.
///
/// The report is printed whole, each backend with its outcome and, when it
/// failed, its code and why. A failed backend exits the command with
/// status 3, the report being the output rather than a failure object.
#[derive(Debug, Parser)]
pub struct AccountCheckCommand;

impl AccountCheckCommand {
    /// Checks every allowed backend of the account and prints the report,
    /// or fails naming every backend that did not answer.
    pub fn execute(
        self,
        printer: &mut impl Printer,
        config_paths: &[PathBuf],
        account_name: Option<&str>,
        backend: Backend,
    ) -> Result<()> {
        let (_, name, account_config) = resolve_account(config_paths, account_name)?;

        #[cfg_attr(
            not(any(
                feature = "imap",
                feature = "jmap",
                feature = "gmail",
                feature = "msgraph",
                feature = "maildir",
                feature = "mbox",
                feature = "pimdir",
                feature = "smtp",
                feature = "sieve"
            )),
            allow(unused_mut)
        )]
        let mut backends: Vec<BackendCheck<ErrorCode>> = Vec::new();

        #[cfg(network)]
        let mut secrets = SecretHost::default();

        #[cfg(feature = "imap")]
        if backend.allows_imap()
            && let Some(imap_config) = &account_config.imap
        {
            let result = connect_imap(imap_config, &mut secrets);
            let encrypted = crate::pim::imap::parse_imap_server(&imap_config.server)
                .is_ok_and(|server| server.scheme() == "imaps" || imap_config.starttls);
            backends.push(check(
                "imap",
                result,
                tls_check(&imap_config.tls, encrypted),
            ));
        }

        #[cfg(feature = "jmap")]
        if backend.allows_jmap()
            && let Some(jmap_config) = &account_config.jmap
        {
            let result = connect_jmap(jmap_config, &mut secrets);
            let encrypted = crate::pim::jmap::parse_jmap_server(&jmap_config.server)
                .is_ok_and(|server| server.scheme() == "https");
            backends.push(check(
                "jmap",
                result,
                tls_check(&jmap_config.tls, encrypted),
            ));
        }

        #[cfg(feature = "gmail")]
        if backend.allows_gmail()
            && let Some(gmail_config) = &account_config.gmail
        {
            let result = connect_gmail(gmail_config, &mut secrets);
            backends.push(check("gmail", result, tls_check(&gmail_config.tls, true)));
        }

        #[cfg(feature = "msgraph")]
        if backend.allows_msgraph()
            && let Some(msgraph_config) = &account_config.msgraph
        {
            let result = connect_msgraph(msgraph_config, &mut secrets);
            backends.push(check(
                "msgraph",
                result,
                tls_check(&msgraph_config.tls, true),
            ));
        }

        #[cfg(feature = "maildir")]
        if backend.allows_maildir()
            && let Some(maildir_config) = &account_config.maildir
        {
            let result = connect_maildir(maildir_config);
            backends.push(check("maildir", result, None));
        }

        #[cfg(feature = "mbox")]
        if backend.allows_mbox()
            && let Some(mbox_config) = &account_config.mbox
        {
            backends.push(check("mbox", connect_mbox(mbox_config), None));
        }

        #[cfg(feature = "pimdir")]
        if backend.allows_pimdir()
            && let Some(pimdir_config) = &account_config.pimdir
        {
            backends.push(check("pimdir", connect_pimdir(pimdir_config), None));
        }

        #[cfg(feature = "smtp")]
        if backend.allows_smtp()
            && let Some(smtp_config) = &account_config.smtp
        {
            let result = connect_smtp(smtp_config, &mut secrets);
            let encrypted = crate::pim::smtp::parse_smtp_server(&smtp_config.server)
                .is_ok_and(|server| server.scheme() == "smtps" || smtp_config.starttls);
            backends.push(check(
                "smtp",
                result,
                tls_check(&smtp_config.tls, encrypted),
            ));
        }

        #[cfg(feature = "sieve")]
        if backend.allows_sieve()
            && let Some(sieve_config) = &account_config.sieve
        {
            let result = connect_sieve(sieve_config, &mut secrets.resolver);
            let encrypted = crate::sieve::client::parse_sieve_server(&sieve_config.server)
                .is_ok_and(|server| {
                    let starttls = sieve_config.starttls.unwrap_or(server.scheme() == "sieve");
                    server.scheme() == "sieves" || starttls
                });
            backends.push(check(
                "sieve",
                result,
                tls_check(&sieve_config.tls, encrypted),
            ));
        }

        if backends.is_empty() {
            return Err(account_config.no_backend_error(&name, backend, Backend::COMPILED));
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

/// Opens an authenticated IMAP session through the binding and drops it,
/// the account's `secrets` taken back for the next backend.
#[cfg(feature = "imap")]
fn connect_imap(imap_config: &ImapConfig, secrets: &mut SecretHost) -> Result<()> {
    let (_, mut app) = crate::pim::imap::imap_open(imap_config.clone(), secrets)?;
    *secrets = mem::take(&mut app.modules.secret);
    Ok(())
}

/// Reads the JMAP session object through the binding, the account's
/// `secrets` taken back for the next backend.
#[cfg(feature = "jmap")]
fn connect_jmap(
    jmap_config: &crate::config::jmap::JmapConfig,
    secrets: &mut SecretHost,
) -> Result<()> {
    let (_, mut app) = crate::pim::jmap::jmap_open(jmap_config.clone(), secrets)?;
    *secrets = mem::take(&mut app.modules.secret);
    Ok(())
}

/// Builds the Gmail session through the binding and fetches the account
/// profile, the account's `secrets` taken back for the next backend.
#[cfg(feature = "gmail")]
fn connect_gmail(
    gmail_config: &crate::config::gmail::GmailConfig,
    secrets: &mut SecretHost,
) -> Result<()> {
    use io_free::run::Run;
    use io_gmail::v1::client::GmailRun;

    use crate::pim::{gmail::gmail_open, report};

    let (mut gmail, mut app) = gmail_open(gmail_config.clone(), secrets)?;
    *secrets = mem::take(&mut app.modules.secret);
    let session = app.run(|io| gmail.session(io)).map_err(report)?;
    app.gmail_profile_get(session)?;

    Ok(())
}

/// Builds the Microsoft Graph session through the binding and fetches the
/// signed-in user, the `secrets` taken back for the next backend.
#[cfg(feature = "msgraph")]
fn connect_msgraph(
    msgraph_config: &crate::config::msgraph::MsgraphConfig,
    secrets: &mut SecretHost,
) -> Result<()> {
    use io_free::run::Run;
    use io_msgraph::v1::client::MsgraphRun;

    use crate::pim::{msgraph::msgraph_open, report};

    let (mut msgraph, mut app) = msgraph_open(msgraph_config.clone(), secrets)?;
    *secrets = mem::take(&mut app.modules.secret);
    let session = app.run(|io| msgraph.session(io)).map_err(report)?;
    app.msgraph_user_get(session)?;

    Ok(())
}

/// Checks that the Maildir root is a directory and lists its Maildirs, so
/// a store the listing cannot walk fails here rather than on first use.
#[cfg(feature = "maildir")]
fn connect_maildir(maildir_config: &crate::config::maildir::MaildirConfig) -> Result<()> {
    use io_free::run::Run;
    use io_maildir::pim::MaildirPimBackend;
    use io_pim::mail::mailbox::PimMailboxList;

    use crate::{app::App, pim};

    let mut maildir = MaildirPimBackend::from(maildir_config.clone());
    let listed = App::local().run(|io| maildir.mailbox_list(io, false));
    listed.map_err(pim::report)?;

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

    use crate::pimdir::pim::PimdirPimBackend;

    let mut pimdir = PimdirPimBackend::new(pimdir_config.clone())?;
    pimdir.list_mailboxes(false)?;
    pimdir
        .producer()?
        .probe()
        .map_err(crate::error::pimdir_error)
        .with_context(|| format!("Probe pimdir store `{}`", pimdir_config.root.display()))
}

/// Opens an authenticated SMTP session through the binding and drops it,
/// the account's `secrets` taken back for the next backend.
#[cfg(feature = "smtp")]
fn connect_smtp(
    smtp_config: &crate::config::smtp::SmtpConfig,
    secrets: &mut SecretHost,
) -> Result<()> {
    let (mut app, _, _) = crate::pim::smtp::smtp_open(smtp_config.clone(), secrets)?;
    *secrets = mem::take(&mut app.modules.secret);
    Ok(())
}

/// Opens an authenticated ManageSieve session and drops it.
#[cfg(feature = "sieve")]
fn connect_sieve(
    sieve_config: &crate::config::sieve::SieveConfig,
    resolver: &mut pimalaya_config::secret::SecretResolver,
) -> Result<()> {
    let _client = crate::sieve::client::SieveClient::new(sieve_config.clone(), resolver)?;
    Ok(())
}

/// Folds a connection attempt to `backend` into its outcome, coded as a
/// one-shot run codes its failure, beside the TLS it went over.
#[cfg(any(
    feature = "imap",
    feature = "jmap",
    feature = "gmail",
    feature = "msgraph",
    feature = "maildir",
    feature = "mbox",
    feature = "pimdir",
    feature = "smtp",
    feature = "sieve"
))]
fn check(
    backend: &'static str,
    result: Result<()>,
    tls: Option<BackendCheckTls>,
) -> BackendCheck<ErrorCode> {
    let mut check = BackendCheck::new(backend, result.map_err(crate::error::coded));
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
        error::ErrorCode,
        unified::backend::Backend,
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
                Backend::Auto,
            );
            (result, printer.0)
        };

        let (result, out) = check();
        let err = result.unwrap_err();
        assert_eq!(partial_outcome_of(&err).map(|o| o.status()), Some(3));
        assert!(out.contains("\npimdir:   FAIL (No pimdir store"), "{out}");

        io_pimdir::client::PimdirStore::open(&store)
            .unwrap()
            .ensure_collection("imap/INBOX", "message/rfc822")
            .unwrap();
        let (result, out) = check();
        result.unwrap();
        assert_eq!(out, "Account:  test\npimdir:   OK\n");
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
    use io_maildir::pim::MaildirPimBackend;
    use io_pim::{error::PimErrorCode, mail::mailbox::PimMailboxList};

    use crate::{account::check::connect_maildir, app::App, config::maildir::MaildirConfig};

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
        let mut pim = MaildirPimBackend::from(config(dir.path()));
        let listed = App::local().run(|io| pim.mailbox_list(io, false));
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
