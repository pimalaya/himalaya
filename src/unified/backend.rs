//! # Backend
//!
//! The backends Himalaya serves ([`BACKENDS`]), the `--backend` global
//! flag: which one the unified, cross-protocol commands target, and the
//! error of an account matching none.
//!
//! A backend is io-pim-backends' [`BackendKind`], which also names those of
//! contacts and calendars: Himalaya lists its own, never that enum.

use anyhow::{Error, anyhow};
use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
use io_pim_backends::BackendKind;
use pimalaya_cli::error::CodedError;

use crate::{config::account::AccountConfig, error::code::ErrorCode, unified::capability};

/// The backends Himalaya serves, compiled in or not, in the order it
/// lists them.
pub const BACKENDS: &[BackendKind] = &[
    BackendKind::Imap,
    BackendKind::Jmap,
    BackendKind::Gmail,
    BackendKind::Msgraph,
    BackendKind::Maildir,
    BackendKind::Mbox,
    BackendKind::Pimdir,
    BackendKind::Smtp,
    BackendKind::Sieve,
];

/// The backends of [`BACKENDS`] this build compiles, in the same order.
pub const COMPILED: &[BackendKind] = &[
    #[cfg(feature = "imap")]
    BackendKind::Imap,
    #[cfg(feature = "jmap")]
    BackendKind::Jmap,
    #[cfg(feature = "gmail")]
    BackendKind::Gmail,
    #[cfg(feature = "msgraph")]
    BackendKind::Msgraph,
    #[cfg(feature = "maildir")]
    BackendKind::Maildir,
    #[cfg(feature = "mbox")]
    BackendKind::Mbox,
    #[cfg(feature = "pimdir")]
    BackendKind::Pimdir,
    #[cfg(feature = "smtp")]
    BackendKind::Smtp,
    #[cfg(feature = "sieve")]
    BackendKind::Sieve,
];

/// The parser of `--backend`: a backend's name, `None` for the hidden
/// `auto`, which lets the command pick.
pub fn backend_parser() -> impl TypedValueParser<Value = Option<BackendKind>> {
    let names = BACKENDS.iter().map(|b| PossibleValue::new(b.name()));
    let auto = PossibleValue::new("auto").hide(true);
    let parser = PossibleValuesParser::new(names.chain([auto]));
    parser.map(|name| name.parse::<BackendKind>().ok())
}

impl AccountConfig {
    /// The error of account `name` where nothing matches `backend`, the
    /// caller being able to use `supported` alone.
    ///
    /// A `--backend` naming a block the account lacks is refused under
    /// `capability-missing`, as the routing refuses a verb the filter
    /// leaves unserved.
    pub fn no_backend_error(
        &self,
        name: &str,
        backend: Option<BackendKind>,
        supported: &[BackendKind],
    ) -> Error {
        let unbuilt: Vec<BackendKind> = match backend {
            None => {
                let configured = self.configured();
                let usable = configured.iter().any(|b| supported.contains(b));
                configured
                    .into_iter()
                    .filter(|b| !usable && !COMPILED.contains(b))
                    .collect()
            }
            Some(backend) if !COMPILED.contains(&backend) => vec![backend],
            Some(_) => Vec::new(),
        };

        if !unbuilt.is_empty() {
            return backend_not_built(&unbuilt);
        }

        let (reason, missing) = match backend {
            None => {
                let supported: Vec<String> = supported.iter().map(|b| format!("`{b}`")).collect();
                let supported = supported.join(", ");
                let reason =
                    format!("Account `{name}` configures no supported backend ({supported})");
                (reason, false)
            }
            Some(backend) if !supported.contains(&backend) => {
                let reason = format!("Backend `{backend}` is not supported by this command");
                (reason, false)
            }
            Some(backend) => (format!("Account `{name}` has no `{backend}` block"), true),
        };

        if missing {
            capability::missing(reason)
        } else {
            anyhow!(reason)
        }
    }

    /// The backends whose block the account holds, compiled in or not, in
    /// the order of [`BACKENDS`].
    pub(crate) fn configured(&self) -> Vec<BackendKind> {
        let blocks = [
            (BackendKind::Imap, self.imap.is_some()),
            (BackendKind::Jmap, self.jmap.is_some()),
            (BackendKind::Gmail, self.gmail.is_some()),
            (BackendKind::Msgraph, self.msgraph.is_some()),
            (BackendKind::Maildir, self.maildir.is_some()),
            (BackendKind::Mbox, self.mbox.is_some()),
            (BackendKind::Pimdir, self.pimdir.is_some()),
            (BackendKind::Smtp, self.smtp.is_some()),
            (BackendKind::Sieve, self.sieve.is_some()),
        ];

        blocks
            .into_iter()
            .filter_map(|(backend, present)| present.then_some(backend))
            .collect()
    }
}

/// The failure of a command needing `backends`, which this build leaves
/// out, coded `backend-not-built` and naming their cargo features.
fn backend_not_built(backends: &[BackendKind]) -> Error {
    let names: Vec<String> = backends.iter().map(|b| format!("`{b}`")).collect();
    let features: Vec<&str> = backends.iter().map(|b| b.name()).collect();
    let message = format!(
        "This build leaves out the {} backend, rebuild with `--features {}`",
        names.join(", "),
        features.join(","),
    );

    CodedError::new(ErrorCode::BackendNotBuilt, message).into()
}

#[cfg(test)]
mod tests {
    use clap::{Arg, Command};
    use io_pim_backends::BackendKind;

    use crate::unified::backend::backend_parser;

    /// Reads `--backend` as Himalaya's parser does.
    fn parse(value: &str) -> Result<Option<BackendKind>, clap::Error> {
        let arg = Arg::new("backend")
            .long("backend")
            .value_parser(backend_parser());
        let matches = Command::new("himalaya").arg(arg).try_get_matches_from([
            "himalaya",
            "--backend",
            value,
        ])?;
        Ok(matches
            .get_one::<Option<BackendKind>>("backend")
            .copied()
            .flatten())
    }

    /// A name pins its backend, `auto` lets the command pick as an absent
    /// flag does, and a name no backend of Himalaya has is refused.
    #[test]
    fn auto_reads_as_no_backend() {
        assert_eq!(parse("sieve").unwrap(), Some(BackendKind::Sieve));
        assert_eq!(parse("imap").unwrap(), Some(BackendKind::Imap));
        assert_eq!(parse("auto").unwrap(), None);
        assert!(parse("pop3").is_err());
        assert!(parse("carddav").is_err());
    }
}
