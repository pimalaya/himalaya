//! # Parser
//!
//! Top-level clap parser and subcommand dispatcher, running each command
//! over the [`Session`] client it needs, and the account resolution and
//! first-run welcome every command starts from.

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};
use io_pim_backends::BackendKind;
use pimalaya_cli::{
    clap::{
        args::{AccountFlag, ConfigFlags, JsonFlag, LogFlags},
        commands::{
            completion::CompletionCommand, json_schema::JsonSchemaCommand, manual::ManualCommand,
        },
    },
    footer, long_version,
    mcp::exit_on_failure,
    printer::{Printer, StdoutPrinter},
    welcome::{Welcome, is_wanted},
};
use pimalaya_config::toml::{ConfigMissingError, TomlConfig};

#[cfg(feature = "gmail")]
use crate::gmail::cli::GmailCommand;
#[cfg(feature = "imap")]
use crate::imap::cli::ImapCommand;
#[cfg(feature = "jmap")]
use crate::jmap::cli::JmapCommand;
#[cfg(feature = "maildir")]
use crate::maildir::cli::MaildirCommand;
#[cfg(feature = "mbox")]
use crate::mbox::cli::MboxCommand;
#[cfg(feature = "msgraph")]
use crate::msgraph::cli::MsgraphCommand;
#[cfg(feature = "pimdir")]
use crate::pimdir::cli::PimdirCommand;
#[cfg(feature = "sieve")]
use crate::sieve::cli::SieveCommand;
#[cfg(feature = "smtp")]
use crate::smtp::cli::SmtpCommand;
#[cfg(unified)]
use crate::unified::message::cli::MessageCommand;
#[cfg(unified)]
use crate::unified::{
    attachment::cli::AttachmentCommand, envelope::cli::EnvelopeCommand, flag::cli::FlagCommand,
    mailbox::cli::MailboxCommand, vacation::cli::VacationCommand,
};
use crate::{
    account::cli::AccountCommand,
    config::{Config, account::AccountConfig},
    error::{code::ErrorCode, report},
    mcp::McpCommand,
    repl::ReplCommand,
    schema,
    session::Session,
    unified::backend::backend_parser,
};

/// The sample configuration as a raw file, for `curl` to fetch.
const SAMPLE_RAW_URL: &str =
    "https://raw.githubusercontent.com/pimalaya/himalaya/master/config.sample.toml";

/// Top-level command-line interface parser.
#[derive(Parser, Debug)]
#[command(name = env!("CARGO_PKG_NAME"))]
#[command(author, version, about)]
#[command(long_version = long_version!())]
#[command(after_help = footer!())]
#[command(propagate_version = true, infer_subcommands = true)]
pub struct Cli {
    /// The subcommand to run, a bare `himalaya` showing this help.
    #[command(subcommand)]
    pub cmd: Option<Command>,
    #[command(flatten)]
    pub config: ConfigFlags,
    #[command(flatten)]
    pub account: AccountFlag,
    /// Force a specific backend for cross-protocol commands.
    ///
    /// Only the unified commands read it, the protocol-specific ones always
    /// using their own backend. Left out, the command picks the first
    /// configured backend it supports; a value bails when the account has
    /// no such block, or the command no such implementation.
    #[arg(short, long, global = true)]
    #[arg(value_parser = backend_parser(), default_value = "auto")]
    #[arg(hide_default_value = true)]
    pub backend: std::option::Option<BackendKind>,
    #[command(flatten)]
    pub json: JsonFlag,
    #[command(flatten)]
    pub log: LogFlags,
}

/// Top-level subcommands.
///
/// The version it carries is what a `-V` or `--version` line of a session
/// prints, as the command line does.
///
/// NOTE: parsed once per run, so the size of its largest variant, which
/// depends on the features built, costs nothing worth a box.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Subcommand)]
#[command(version, long_version = long_version!())]
pub enum Command {
    #[cfg(unified)]
    #[command(subcommand, alias = "mailboxes")]
    Mailbox(MailboxCommand),
    #[cfg(unified)]
    #[command(subcommand, alias = "envelopes")]
    Envelope(EnvelopeCommand),
    #[cfg(unified)]
    #[command(subcommand, alias = "flags")]
    Flag(FlagCommand),
    #[cfg(unified)]
    #[command(subcommand, visible_alias = "msg", alias = "messages")]
    Message(MessageCommand),
    #[cfg(unified)]
    #[command(subcommand, alias = "attachments")]
    Attachment(AttachmentCommand),
    #[cfg(unified)]
    #[command(subcommand)]
    Vacation(VacationCommand),
    #[cfg(feature = "imap")]
    #[command(subcommand)]
    Imap(ImapCommand),
    #[cfg(feature = "jmap")]
    #[command(subcommand)]
    Jmap(JmapCommand),
    #[cfg(feature = "gmail")]
    #[command(subcommand)]
    Gmail(GmailCommand),
    #[cfg(feature = "msgraph")]
    #[command(subcommand)]
    Msgraph(MsgraphCommand),
    #[cfg(feature = "maildir")]
    #[command(subcommand)]
    Maildir(MaildirCommand),
    #[cfg(feature = "mbox")]
    #[command(subcommand)]
    Mbox(MboxCommand),
    #[cfg(feature = "pimdir")]
    #[command(subcommand)]
    Pimdir(PimdirCommand),
    #[cfg(feature = "smtp")]
    #[command(subcommand)]
    Smtp(SmtpCommand),
    #[cfg(feature = "sieve")]
    #[command(subcommand)]
    Sieve(SieveCommand),
    Repl(ReplCommand),
    Mcp(McpCommand),
    #[command(subcommand)]
    Account(AccountCommand),
    #[command(alias = "completions")]
    Completion(CompletionCommand),
    #[command(alias = "manuals")]
    Manual(ManualCommand),
    #[command(alias = "json-schemas")]
    JsonSchema(JsonSchemaCommand),
}

/// Resolves the account a command runs against, returning the leftover
/// global config, the account name and its config.
///
/// A missing configuration fails with a [`ConfigMissingError`] naming the
/// path looked at, which is where `-c` pointed, so a mistyped path shows
/// up as itself and `main` can meet a person with the welcome.
pub fn resolve_account(
    config_paths: &[PathBuf],
    account_name: Option<&str>,
) -> Result<(Config, String, AccountConfig)> {
    let mut config = Config::load(config_paths)?;
    let (name, account_config) = config.take_account(account_name)?;
    Ok((config, name, account_config))
}

/// The welcome shown when no configuration exists at `path`: how to create
/// it from the shipped `sample` or download it, then `envelope list`.
pub fn welcome<'a>(
    path: &'a Path,
    config_paths: &'a [PathBuf],
    sample: Option<&'a Path>,
) -> Welcome<'a> {
    Welcome {
        bin: "himalaya",
        intro: "Welcome to Himalaya, the CLI to manage emails.",
        path,
        config_paths,
        sample,
        sample_url: SAMPLE_RAW_URL,
        next: "Edit it and uncomment the options you need, then list your envelopes:",
        command: "envelope list",
    }
}

impl Command {
    /// Runs the subcommand over the session's client for it, built on
    /// first use against the account `-a` names, or the default one.
    ///
    /// A failure forgets the account and the secrets read by command
    /// ([`Session::forget`]).
    pub fn execute(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        let result = self.dispatch(printer, session);

        if result.is_err() {
            session.forget();
        }

        result
    }

    /// [`Self::execute`] on the standard output, what the binary calls.
    ///
    /// Compiled here, beside the capturing printer of the REPL and the MCP
    /// server: called from the binary, [`Self::execute`] would compile
    /// every coroutine a second time in it, a fifth of its size.
    #[inline(never)]
    pub fn execute_stdout(self, printer: &mut StdoutPrinter, session: &mut Session) -> Result<()> {
        self.execute(printer, session)
    }

    /// Runs the subcommand over the session's client for it: a raw
    /// namespace on the raw client, over the session of its backend.
    fn dispatch(self, printer: &mut impl Printer, session: &mut Session) -> Result<()> {
        match self {
            #[cfg(unified)]
            Self::Mailbox(MailboxCommand::List(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Mailbox(MailboxCommand::Create(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Mailbox(MailboxCommand::Rename(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Mailbox(MailboxCommand::Delete(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Envelope(EnvelopeCommand::List(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Envelope(EnvelopeCommand::Search(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Message(MessageCommand::Send(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Message(MessageCommand::Add(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Message(MessageCommand::Copy(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Message(MessageCommand::Move(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Message(MessageCommand::Delete(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Flag(cmd) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Message(MessageCommand::Parse(cmd)) => cmd.execute(printer),
            #[cfg(unified)]
            Self::Message(MessageCommand::Read(cmd)) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Message(cmd) => cmd.compose(printer, session),
            #[cfg(unified)]
            Self::Attachment(cmd) => cmd.execute(printer, session),
            #[cfg(unified)]
            Self::Vacation(cmd) => cmd.execute(printer, session),

            #[cfg(feature = "imap")]
            Self::Imap(cmd) => {
                cmd.check()?;
                session.raw(BackendKind::Imap, |client| cmd.execute(printer, client))
            }
            #[cfg(feature = "jmap")]
            Self::Jmap(cmd) => {
                session.raw(BackendKind::Jmap, |client| cmd.execute(printer, client))
            }
            #[cfg(feature = "gmail")]
            Self::Gmail(cmd) => {
                cmd.check()?;
                session.raw(BackendKind::Gmail, |client| cmd.execute(printer, client))
            }
            #[cfg(feature = "msgraph")]
            Self::Msgraph(cmd) => {
                cmd.check()?;
                session.raw(BackendKind::Msgraph, |client| cmd.execute(printer, client))
            }
            #[cfg(feature = "maildir")]
            Self::Maildir(cmd) => {
                session.raw(BackendKind::Maildir, |client| cmd.execute(printer, client))
            }
            #[cfg(feature = "mbox")]
            Self::Mbox(cmd) => {
                session.raw(BackendKind::Mbox, |client| cmd.execute(printer, client))
            }
            #[cfg(feature = "pimdir")]
            Self::Pimdir(cmd) => {
                session.raw(BackendKind::Pimdir, |client| cmd.execute(printer, client))
            }
            #[cfg(feature = "smtp")]
            Self::Smtp(cmd) => {
                cmd.check()?;
                session.raw(BackendKind::Smtp, |client| cmd.execute(printer, client))
            }
            #[cfg(feature = "sieve")]
            Self::Sieve(cmd) => {
                session.raw(BackendKind::Sieve, |client| cmd.execute(printer, client))
            }

            Self::Repl(cmd) => cmd.execute(&*printer, session),
            Self::Mcp(cmd) => match cmd.execute(session) {
                Err(err) if err.is::<ConfigMissingError>() && is_wanted(&*printer) => Err(err),
                result => {
                    exit_on_failure::<ErrorCode, _>(result.map_err(report::coded));
                    Ok(())
                }
            },
            Self::Account(cmd) => {
                let source = &session.source;
                cmd.execute(printer, source.config_paths, source.name, session.backend)
            }
            Self::Completion(cmd) => cmd.execute(printer, Cli::command()),
            Self::Manual(cmd) => cmd.execute(printer, Cli::command()),
            Self::JsonSchema(cmd) => cmd.execute(printer, schema::registry()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::PathBuf, process};

    use clap::Parser;
    use pimalaya_config::toml::{AccountError, ConfigMissingError};
    use tempfile::TempDir;

    use crate::cli::{Cli, resolve_account};

    /// A directory that is never created, so the paths below it keep the
    /// spelling they were given instead of being canonicalized.
    fn absent_dir() -> PathBuf {
        env::temp_dir().join(format!("himalaya-config-paths-{}", process::id()))
    }

    fn paths(args: &[&str]) -> Vec<PathBuf> {
        Cli::try_parse_from([&["himalaya"], args].concat())
            .expect("parse")
            .config
            .paths
    }

    /// Writes `toml` as the only configuration file of a fresh directory.
    fn config(toml: &str) -> (TempDir, Vec<PathBuf>) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, toml).unwrap();
        (dir, vec![path])
    }

    #[test]
    fn a_config_path_is_never_split() {
        let path = absent_dir().join("config.toml");

        assert_eq!(
            paths(&["-c", path.to_str().unwrap(), "account", "list"]),
            [path]
        );
    }

    /// A value is one path whatever it holds, `$PATH`'s delimiters
    /// included; several paths take one `-c` each.
    #[test]
    fn a_delimited_config_value_stays_one_path() {
        let dir = absent_dir();
        let given = dir.join("one.toml:two.toml;three.toml");
        let args = ["-c", given.to_str().unwrap(), "account", "list"];
        assert_eq!(paths(&args), [given]);

        let (one, two) = (dir.join("one.toml"), dir.join("two.toml"));
        let (one_str, two_str) = (one.to_str().unwrap(), two.to_str().unwrap());
        let args = ["-c", one_str, "-c", two_str, "account", "list"];
        assert_eq!(paths(&args), [one, two]);
    }

    /// `main` meets a person with the welcome by downcasting this error,
    /// so it has to come typed, naming the path `-c` gave.
    #[test]
    fn a_missing_configuration_is_typed_for_the_welcome() {
        let paths = [absent_dir().join("config.toml")];
        let err = resolve_account(&paths, None).unwrap_err();
        let missing = err.downcast_ref::<ConfigMissingError>().unwrap();
        assert_eq!(missing.path, paths[0]);
    }

    #[test]
    fn an_unknown_account_lists_the_held_ones() {
        let (_dir, paths) = config("[accounts.work]\n[accounts.perso]\n");
        let err = resolve_account(&paths, Some("nope")).unwrap_err();

        match err.downcast_ref::<AccountError>() {
            Some(AccountError::Missing { name, names }) => {
                assert_eq!(name, "nope");
                assert_eq!(names, &["perso", "work"]);
            }
            _ => panic!("{err:?}"),
        }

        let message = err.to_string();
        assert!(message.ends_with("holds: perso, work"), "{message}");
    }

    /// The config layers make the case easy to reach, an rc file marking
    /// one account the default while the platform file marks another.
    #[test]
    fn several_default_accounts_are_refused_naming_them() {
        let account = |name: &str| format!("[accounts.{name}]\ndefault = true\n");
        let (_dir, paths) = config(&(account("work") + &account("perso")));
        let err = resolve_account(&paths, None).unwrap_err();

        match err.downcast_ref::<AccountError>() {
            Some(AccountError::SeveralDefaults(names)) => assert_eq!(names, &["perso", "work"]),
            _ => panic!("{err:?}"),
        }

        let (_, name, _) = resolve_account(&paths, Some("work")).unwrap();
        assert_eq!(name, "work");
    }

    #[cfg(bindings)]
    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from([&["himalaya"], args].concat()).expect("parse")
    }

    /// An option after a pimdir query is the option, never a query word: a
    /// trailing `--dry-run` once made `pimdir tag` stage for real.
    #[cfg(feature = "pimdir")]
    #[test]
    fn an_option_after_a_pimdir_query_is_the_option() {
        use crate::{cli::Command, pimdir::cli::PimdirCommand};

        let cli = parse(&["pimdir", "tag", "--add", "x", "from:a", "--dry-run"]);
        let Some(Command::Pimdir(PimdirCommand::Tag(tag))) = cli.cmd else {
            panic!("{:?}", cli.cmd);
        };
        assert!(tag.dry_run);
        assert_eq!(tag.query, ["from:a"]);

        let cli = parse(&["pimdir", "search", "q", "-s", "3", "r", "--json"]);
        assert!(cli.json.enabled);
        let Some(Command::Pimdir(PimdirCommand::Search(search))) = cli.cmd else {
            panic!("{:?}", cli.cmd);
        };
        assert_eq!(search.page_size, Some(3));
        assert_eq!(search.query, ["q", "r"]);

        let cli = parse(&["pimdir", "count", "kind:mail", "--json"]);
        assert!(cli.json.enabled);
        let Some(Command::Pimdir(PimdirCommand::Count(count))) = cli.cmd else {
            panic!("{:?}", cli.cmd);
        };
        assert_eq!(count.query, ["kind:mail"]);

        let cli = parse(&["pimdir", "count", "q", "--", "-from:a"]);
        let Some(Command::Pimdir(PimdirCommand::Count(count))) = cli.cmd else {
            panic!("{:?}", cli.cmd);
        };
        assert_eq!(count.query, ["q", "-from:a"]);

        let args = ["himalaya", "pimdir", "count", "q", "-from:a"];
        assert!(Cli::try_parse_from(args).is_err());
    }

    /// An option after a message, a Sieve script or a JMAP call array is
    /// the option, never one more word of it.
    #[cfg(unified)]
    #[test]
    fn an_option_after_a_message_is_the_option() {
        use crate::{cli::Command, unified::message::cli::MessageCommand};

        let message = "From: a@x.test\\n\\nx";
        let cli = parse(&["message", "send", message, "--save", "Sent", "--json"]);
        assert!(cli.json.enabled);
        let Some(Command::Message(MessageCommand::Send(send))) = cli.cmd else {
            panic!("{:?}", cli.cmd);
        };
        assert_eq!(send.message.raw, [message]);
        assert_eq!(send.save.as_deref(), Some("Sent"));
    }

    #[cfg(feature = "sieve")]
    #[test]
    fn an_option_after_a_sieve_script_is_the_option() {
        use crate::{cli::Command, sieve::cli::SieveCommand};

        let cli = parse(&["sieve", "put", "name", "keep;", "--json"]);
        assert!(cli.json.enabled);
        let Some(Command::Sieve(SieveCommand::Put(put))) = cli.cmd else {
            panic!("{:?}", cli.cmd);
        };
        assert_eq!(put.script.script, ["keep;"]);
    }

    #[cfg(feature = "jmap")]
    #[test]
    fn an_option_after_jmap_method_calls_is_the_option() {
        use crate::{cli::Command, jmap::cli::JmapCommand};

        let cli = parse(&["jmap", "query", "[]", "--using", "urn:x", "--json"]);
        assert!(cli.json.enabled);
        let Some(Command::Jmap(JmapCommand::Query(request))) = cli.cmd else {
            panic!("{:?}", cli.cmd);
        };
        assert_eq!(request.method_calls, ["[]"]);
        assert_eq!(request.using, ["urn:x"]);
    }

    /// Renders the help of the `message` group of a raw namespace.
    #[cfg(any(feature = "maildir", feature = "mbox"))]
    fn message_help(namespace: &str) -> String {
        use clap::CommandFactory;

        Cli::command()
            .find_subcommand_mut(namespace)
            .unwrap()
            .find_subcommand_mut("message")
            .unwrap()
            .render_help()
            .to_string()
    }

    /// `add` creates an item across the family (pimalaya-cli
    /// commands.md), `save` staying a hidden alias.
    #[cfg(feature = "maildir")]
    #[test]
    fn a_maildir_message_is_added() {
        use crate::{
            cli::Command,
            maildir::{cli::MaildirCommand, message::cli::MaildirMessageCommand},
        };

        for verb in ["add", "save"] {
            let cli = parse(&["maildir", "message", verb, "-m", "INBOX", "m.eml"]);
            let Some(Command::Maildir(MaildirCommand::Message(MaildirMessageCommand::Add(_)))) =
                cli.cmd
            else {
                panic!("{verb}: {:?}", cli.cmd);
            };
        }

        let help = message_help("maildir");
        assert!(help.contains("  add "), "{help}");
        assert!(!help.contains("save"), "{help}");
    }

    /// `add` creates an item across the family (pimalaya-cli
    /// commands.md), `save` staying a hidden alias.
    #[cfg(feature = "mbox")]
    #[test]
    fn an_mbox_message_is_added() {
        use crate::{
            cli::Command,
            mbox::{cli::MboxCommand, message::cli::MboxMessageCommand},
        };

        for verb in ["add", "save"] {
            let cli = parse(&["mbox", "message", verb, "-m", "INBOX", "m.eml"]);
            let Some(Command::Mbox(MboxCommand::Message(MboxMessageCommand::Add(_)))) = cli.cmd
            else {
                panic!("{verb}: {:?}", cli.cmd);
            };
        }

        let help = message_help("mbox");
        assert!(help.contains("  add "), "{help}");
        assert!(!help.contains("save"), "{help}");
    }
}
