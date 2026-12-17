//! # Capabilities
//!
//! Which configured transport answers each unified verb for an account,
//! and the `--help` footer of each unified leaf.
//!
//! The capabilities, their levels and the search options are io-pim's
//! ([`PimCapability`], [`PimSupport`]), named after pimdir STORAGE Annex
//! B without its domain word: himalaya's `message.move` is pimdir's
//! `mail.message.move`.
//!
//! Each backend declares the rows it serves; the build's backends hold
//! the rows of those it compiles.
//!
//! Two tiers decide. The static tier, the declared rows, is known without
//! connecting, so a verb a backend cannot serve fails before credentials,
//! TLS or authentication.
//!
//! A row [`PimSupport::Server`] leaves the answer to what the server
//! advertises once connected, the binding refusing then.
//!
//! A backend this build leaves out declares nothing: the `--help` names it
//! with the feature building it.

#![cfg_attr(not(any(backend, feature = "smtp")), allow(dead_code))]

use anyhow::Result;
use io_pim::capability::{PimCapability, PimSearchOption, PimSupport, pim_capability_support};
use io_pimdir::search::query::PimdirQueryPredicate;
use pimalaya_cli::{capability::CapabilityLevel, error::CodedError};

#[cfg(any(backend, feature = "smtp"))]
use crate::pim::backend::Backends;
use crate::{config::AccountConfig, error::ErrorCode, unified::backend::Backend};

use PimCapability as C;
use PimSearchOption as O;

/// The storage backends, in the order an account's first configured
/// one is picked: local before network.
pub const STORAGE_ORDER: &[Backend] = &[
    Backend::Maildir,
    Backend::Mbox,
    Backend::Pimdir,
    Backend::Jmap,
    Backend::Gmail,
    Backend::Msgraph,
    Backend::Imap,
];

/// Why a Maildir account without dovecot keywords refuses a keyword flag.
const MAILDIR_NO_KEYWORD: &str =
    "a keyword is kept only in the dovecot-keywords file; set `maildir.keywords.dovecot = true`";

/// The sending backends filing every message they send in their sent
/// mailbox themselves, so a send keeping no copy is one they cannot make.
const FILES_SENT_COPY: &[Backend] = &[Backend::Msgraph];

/// What the composers reach beyond what they read: a send, a save.
const COMPOSED: &[(&str, PimCapability)] = &[
    ("send", C::Submit),
    ("no-save", C::Submit),
    ("save", C::MessageAdd),
];

/// The flag capabilities, which `flag add`, `set` and `remove` reach.
const FLAGS: &[PimCapability] = &[
    C::FlagsSeen,
    C::FlagsAnswered,
    C::FlagsFlagged,
    C::FlagsDraft,
    C::FlagsImportant,
    C::FlagsJunk,
];

/// `envelope search` and the options of its query.
const SEARCH: &[PimCapability] = &[
    C::EnvelopeSearch,
    C::Search(O::Text),
    C::Search(O::Title),
    C::Search(O::Body),
    C::Search(O::From),
    C::Search(O::To),
    C::Search(O::Cc),
    C::Search(O::Bcc),
    C::Search(O::With),
    C::Search(O::IsRead),
    C::Search(O::IsFlagged),
    C::Search(O::IsAnswered),
    C::Search(O::IsDraft),
    C::Search(O::Tag),
    C::Search(O::HasAttachment),
    C::Search(O::Date),
    C::Search(O::DateInstant),
    C::Search(O::Mid),
    C::Search(O::SortNewestFirst),
    C::Search(O::SortOldestFirst),
    C::Search(O::SortTitle),
    C::Search(O::SortSender),
    C::Search(O::SortRelevance),
];

/// Every unified leaf reaching a transport.
pub const LEAVES: &[Leaf] = &[
    Leaf::new("mailbox", "list", &[C::MailboxList]),
    Leaf::new("mailbox", "create", &[C::MailboxCreate]),
    Leaf::new("mailbox", "rename", &[C::MailboxRename]),
    Leaf::new("mailbox", "delete", &[C::MailboxDelete]),
    Leaf::new("envelope", "list", &[C::EnvelopeList]),
    Leaf::new("envelope", "search", SEARCH),
    Leaf::new("flag", "add", FLAGS),
    Leaf::new("flag", "set", FLAGS),
    Leaf::new("flag", "remove", FLAGS),
    Leaf::new("message", "add", &[C::MessageAdd]),
    Leaf::new("message", "copy", &[C::MessageCopy]),
    Leaf::new("message", "move", &[C::MessageMove]),
    Leaf::new(
        "message",
        "delete",
        &[C::MessageTrash, C::MessageMove, C::MessageRemove],
    ),
    Leaf::new("message", "read", &[C::MessageRead]),
    Leaf::new("message", "send", &[C::Submit, C::SubmitCopy]),
    Leaf::new("message", "compose", &[]).with(COMPOSED),
    Leaf::new("message", "reply", &[C::MessageRead]).with(COMPOSED),
    Leaf::new("message", "forward", &[C::MessageRead]).with(COMPOSED),
    Leaf::new("attachment", "list", &[C::AttachmentList]),
    Leaf::new("attachment", "download", &[C::AttachmentList]),
    Leaf::new("vacation", "get", &[C::Vacation]),
    Leaf::new("vacation", "set", &[C::Vacation]),
];

/// How a backend serves a capability as read at run time: what a pimdir
/// store's sources declare, which its static row leaves to the store.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoreSupport {
    /// The level, as [`level`] gives it.
    pub level: CapabilityLevel,
    /// What the level leaves out, `None` for a full one.
    pub detail: Option<String>,
}

impl From<PimSupport> for StoreSupport {
    fn from(support: PimSupport) -> Self {
        Self {
            level: level(support),
            detail: support.note().map(ToString::to_string),
        }
    }
}

/// The transports an account's unified verbs resolve to.
///
/// The verbs exchanging ids (mailbox, envelope, message, flag,
/// attachment) all resolve to the one storage backend, so an id one
/// returns is valid in the others; sending resolves on its own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resolution {
    /// The account's name, for the errors.
    pub account: String,
    /// The `--backend` filter it was resolved under.
    pub filter: Backend,
    /// The storage backend, the first of [`STORAGE_ORDER`] configured and
    /// allowed.
    pub storage: Option<Backend>,
    /// The sending transport: the storage backend when it sends, else
    /// SMTP when configured and allowed.
    pub sender: Option<Backend>,
    /// The first [`STORAGE_ORDER`] backend configured, allowed and serving
    /// the account's features, else the storage backend, which refuses.
    pub features: Option<Backend>,
    /// Whether a Maildir keeps keywords, in its dovecot-keywords file:
    /// `maildir.keywords.dovecot`, the header mode reading only.
    pub maildir_keywords: bool,
}

impl Resolution {
    /// Resolves an account's transports, reading only which blocks it
    /// configures, so nothing connects.
    pub fn of(account: &str, config: &AccountConfig, filter: Backend) -> Self {
        let storage = STORAGE_ORDER
            .iter()
            .copied()
            .find(|backend| allows(filter, *backend) && configures(config, *backend));

        let sender = match storage {
            Some(storage) if support(storage, C::Submit).is_served() => Some(storage),
            _ if allows(filter, Backend::Smtp) && configures(config, Backend::Smtp) => {
                Some(Backend::Smtp)
            }
            _ => None,
        };

        let features = STORAGE_ORDER
            .iter()
            .copied()
            .find(|backend| {
                allows(filter, *backend)
                    && configures(config, *backend)
                    && support(*backend, C::Vacation).is_served()
            })
            .or(storage);

        #[cfg(feature = "maildir")]
        let maildir_keywords = config
            .maildir
            .as_ref()
            .is_some_and(|maildir| maildir.keywords.dovecot);
        #[cfg(not(feature = "maildir"))]
        let maildir_keywords = false;

        Self {
            account: account.to_string(),
            filter,
            storage,
            sender,
            features,
            maildir_keywords,
        }
    }

    /// The transport answering `capability`, `None` when none is
    /// configured.
    pub fn transport(&self, capability: PimCapability) -> Option<Backend> {
        if sends(capability) {
            self.sender
        } else if is_account_feature(capability) {
            self.features
        } else {
            self.storage
        }
    }

    /// How the account serves `capability`, `none` when no transport
    /// answers it.
    pub fn support(&self, capability: PimCapability) -> PimSupport {
        match self.transport(capability) {
            Some(backend) => self.backend_support(backend, capability),
            None => PimSupport::None("no transport"),
        }
    }

    /// Refuses the first of `capabilities` the account does not serve.
    ///
    /// A search option is refused as a search, under `search-unsupported`,
    /// any other capability under `capability-missing`.
    pub fn require(&self, capabilities: &[PimCapability]) -> Result<()> {
        for capability in capabilities {
            let Some(backend) = self.transport(*capability) else {
                return Err(self.no_transport(*capability));
            };

            let PimSupport::None(detail) = self.backend_support(backend, *capability) else {
                continue;
            };

            if let C::Search(option) = capability {
                let word = option.word();
                let message = format!("Cannot search `{word}` over {backend}: {detail}");
                return Err(CodedError::new(ErrorCode::SearchUnsupported, message).into());
            }

            let account = &self.account;
            let message =
                format!("Account `{account}` cannot `{capability}` over {backend}: {detail}");
            return Err(missing(message));
        }

        Ok(())
    }

    /// Refuses `--no-save` when the transport files every sent message
    /// itself, which would keep a copy anyway.
    pub fn require_no_copy(&self) -> Result<()> {
        let Some(backend) = self.sender.filter(|b| FILES_SENT_COPY.contains(b)) else {
            return Ok(());
        };

        let account = &self.account;
        let detail = "it files every message it sends in its sent mailbox itself";
        Err(missing(format!(
            "Account `{account}` cannot send keeping no copy (`--no-save`) over {backend}: {detail}"
        )))
    }

    /// How `backend` serves `capability` for this account: its row, the
    /// Maildir keyword rows read from the account's configuration.
    fn backend_support(&self, backend: Backend, capability: PimCapability) -> PimSupport {
        let keyword = matches!(capability, C::FlagsImportant | C::FlagsJunk);
        if backend == Backend::Maildir && keyword && !self.maildir_keywords {
            return PimSupport::None(MAILDIR_NO_KEYWORD);
        }
        support(backend, capability)
    }

    /// The refusal of a capability no configured transport answers.
    fn no_transport(&self, capability: PimCapability) -> anyhow::Error {
        let account = &self.account;
        let kind = if sends(capability) {
            "sending backend (JMAP, Gmail, Graph, pimdir or SMTP)"
        } else if is_account_feature(capability) {
            "backend serving it"
        } else {
            "storage backend"
        };
        let filter = match self.filter {
            Backend::Auto => String::new(),
            filter => format!(" that `--backend {filter}` allows"),
        };

        missing(format!(
            "Account `{account}` cannot `{capability}`: it configures no {kind}{filter}"
        ))
    }
}

/// A unified leaf command and the capabilities it reaches, for the help
/// and the MCP tool list.
pub struct Leaf {
    /// The command group, `message`.
    pub group: &'static str,
    /// The leaf under it, `read`.
    pub leaf: &'static str,
    /// What it reaches, any one of which served making it usable; none
    /// for a leaf needing no transport.
    pub capabilities: &'static [PimCapability],
    /// What an argument reaches beyond them, by its long name (`send`):
    /// the argument is usable only where its capability is served.
    pub optional: &'static [(&'static str, PimCapability)],
}

impl Leaf {
    const fn new(
        group: &'static str,
        leaf: &'static str,
        capabilities: &'static [PimCapability],
    ) -> Self {
        Self {
            group,
            leaf,
            capabilities,
            optional: &[],
        }
    }

    const fn with(self, optional: &'static [(&'static str, PimCapability)]) -> Self {
        Self { optional, ..self }
    }

    /// Whether the account can run the leaf at all.
    pub fn is_served(&self, resolution: &Resolution) -> bool {
        self.capabilities.is_empty()
            || self
                .capabilities
                .iter()
                .any(|capability| resolution.support(*capability).is_served())
    }

    /// The arguments whose capability the account does not serve.
    pub fn unserved_args(&self, resolution: &Resolution) -> Vec<&'static str> {
        self.optional
            .iter()
            .filter(|(_, capability)| !resolution.support(*capability).is_served())
            .map(|(name, _)| *name)
            .collect()
    }
}

/// The search option a query term asks, `None` for a field no mail
/// backend serves (`kind:`, `status:`, `person:`, `location:`, ...).
pub fn search_option(predicate: &PimdirQueryPredicate) -> Option<PimSearchOption> {
    let name = predicate.name();
    PimSearchOption::CLAUSES
        .into_iter()
        .find(|option| option.word() == name)
}

/// The level of a support, as the help and `account capability` print
/// it.
pub fn level(support: PimSupport) -> CapabilityLevel {
    match support {
        PimSupport::Full => CapabilityLevel::Full,
        PimSupport::Partial(_) => CapabilityLevel::Partial,
        PimSupport::Server(_) => CapabilityLevel::Server,
        PimSupport::None(_) => CapabilityLevel::None,
    }
}

/// What a backend declares: its rows when this build compiles it, none
/// otherwise and for the ones serving no unified verb.
pub fn declared(backend: Backend) -> &'static [(PimCapability, PimSupport)] {
    #[cfg(any(backend, feature = "smtp"))]
    let declared = Backends::DECLARED;
    #[cfg(not(any(backend, feature = "smtp")))]
    let declared: &[(&str, &[(PimCapability, PimSupport)])] = &[];

    declared
        .iter()
        .find(|(name, _)| *name == backend.as_str())
        .map_or(&[], |(_, rows)| rows)
}

/// How `backend` serves `capability`, `none` for a row it does not
/// declare.
pub fn support(backend: Backend, capability: PimCapability) -> PimSupport {
    let declared = pim_capability_support(declared(backend), capability);
    declared.unwrap_or(PimSupport::None("not implemented"))
}

/// A refusal under `capability-missing`, raised by the resolver up front
/// or by an adapter once the server said what it lacks.
pub fn missing(message: impl Into<String>) -> anyhow::Error {
    CodedError::new(ErrorCode::CapabilityMissing, message.into()).into()
}

/// Every capability a unified leaf reaches, once each, in the order the
/// leaves list them.
pub fn all() -> Vec<PimCapability> {
    let mut all = Vec::new();

    let optional = LEAVES
        .iter()
        .flat_map(|leaf| leaf.optional.iter().map(|(_, capability)| capability));

    for capability in LEAVES
        .iter()
        .flat_map(|leaf| leaf.capabilities)
        .chain(optional)
    {
        if !all.contains(capability) {
            all.push(*capability);
        }
    }

    all
}

/// The leaf of `group leaf`, `None` for one reaching no transport.
pub fn leaf(group: &str, leaf: &str) -> Option<&'static Leaf> {
    LEAVES
        .iter()
        .find(|known| known.group == group && known.leaf == leaf)
}

/// The `--help` footer of `group leaf`: the compiled backends serving
/// each capability it reaches, by level, then those left out.
///
/// Generated from the declared rows, so it never drifts from what the
/// resolver enforces. Empty for a leaf reaching no transport.
pub fn help(group: &str, leaf: &str) -> String {
    let Some(leaf) = self::leaf(group, leaf) else {
        return String::new();
    };

    #[cfg(any(backend, feature = "smtp"))]
    let (declared, left_out) = (Backends::DECLARED, Backends::LEFT_OUT);
    #[cfg(not(any(backend, feature = "smtp")))]
    let declared: &[(&str, &[(PimCapability, PimSupport)])] = &[];
    #[cfg(not(any(backend, feature = "smtp")))]
    let left_out: &[&str] = &[];

    let mut help = String::from("Backends:");

    let mut reached: Vec<(&PimCapability, Vec<&str>)> = leaf
        .capabilities
        .iter()
        .map(|capability| (capability, Vec::new()))
        .collect();

    for (name, capability) in leaf.optional {
        match reached.iter_mut().find(|(known, _)| *known == capability) {
            Some((_, names)) => names.push(name),
            None => reached.push((capability, vec![name])),
        }
    }

    for (capability, args) in reached {
        let rows = declared.iter().filter_map(|(backend, rows)| {
            let support = pim_capability_support(rows, *capability)?;
            Some((*backend, support))
        });

        let mut levels: Vec<(CapabilityLevel, Vec<String>)> = Vec::new();
        let mut details: Vec<(&str, Vec<String>)> = Vec::new();

        for (backend, support) in rows {
            group_by(&mut levels, level(support), backend.to_string());
            if let Some(detail) = support.note() {
                group_by(&mut details, detail, backend.to_string());
            }
        }

        let levels: Vec<String> = levels
            .into_iter()
            .map(|(level, backends)| format!("{level} on {}", backends.join(", ")))
            .collect();

        let with = match args.as_slice() {
            [] => String::new(),
            names => format!(" (with --{})", names.join(", --")),
        };
        help.push_str(&format!("\n  {capability}{with}: {}", levels.join("; ")));

        for (detail, backends) in details {
            help.push_str(&format!("\n    {}: {detail}", backends.join(", ")));
        }
    }

    if !left_out.is_empty() {
        let names = left_out.join(", ");
        let features = left_out.join(",");
        help.push_str(&format!(
            "\n  Left out of this build: {names} (rebuild with `--features {features}`)"
        ));
    }

    help
}

/// Whether the sending transport answers it rather than the storage
/// backend.
fn sends(capability: PimCapability) -> bool {
    matches!(capability, C::Submit | C::SubmitCopy)
}

/// Whether it is an account feature, answered by the first configured
/// backend serving it whatever the storage backend.
fn is_account_feature(capability: PimCapability) -> bool {
    matches!(capability, C::Vacation)
}

/// Whether `--backend` lets `backend` serve a unified verb.
fn allows(filter: Backend, backend: Backend) -> bool {
    filter == Backend::Auto || filter == backend
}

/// Whether the account configures `backend`, always `false` for one
/// this build compiles out.
#[cfg_attr(
    not(all(
        feature = "imap",
        feature = "jmap",
        feature = "gmail",
        feature = "msgraph",
        feature = "maildir",
        feature = "mbox",
        feature = "pimdir",
        feature = "smtp"
    )),
    allow(unused_variables)
)]
fn configures(config: &AccountConfig, backend: Backend) -> bool {
    match backend {
        #[cfg(feature = "imap")]
        Backend::Imap => config.imap.is_some(),
        #[cfg(feature = "jmap")]
        Backend::Jmap => config.jmap.is_some(),
        #[cfg(feature = "gmail")]
        Backend::Gmail => config.gmail.is_some(),
        #[cfg(feature = "msgraph")]
        Backend::Msgraph => config.msgraph.is_some(),
        #[cfg(feature = "maildir")]
        Backend::Maildir => config.maildir.is_some(),
        #[cfg(feature = "mbox")]
        Backend::Mbox => config.mbox.is_some(),
        #[cfg(feature = "pimdir")]
        Backend::Pimdir => config.pimdir.is_some(),
        #[cfg(feature = "smtp")]
        Backend::Smtp => config.smtp.is_some(),
        _ => false,
    }
}

/// Pushes `item` under `key`, opening the group on first sight so the
/// groups keep the order they were met in.
fn group_by<K: PartialEq>(groups: &mut Vec<(K, Vec<String>)>, key: K, item: String) {
    match groups.iter_mut().find(|(known, _)| *known == key) {
        Some((_, items)) => items.push(item),
        None => groups.push((key, vec![item])),
    }
}

#[cfg(test)]
mod tests {
    use crate::unified::capability::*;

    /// The footer names the capability an argument reaches, after those
    /// the command reaches whatever it is given.
    #[test]
    fn the_footer_names_what_an_argument_reaches() {
        let help = help("message", "reply");
        let read = help.find("message.read:").unwrap();
        let send = help.find("submit (with --send, --no-save):").unwrap();
        assert!(read < send, "{help}");
        assert!(help.contains("message.add (with --save):"), "{help}");
    }

    #[test]
    fn every_storage_backend_declares_the_verbs_exchanging_ids() {
        let compiled = STORAGE_ORDER
            .iter()
            .filter(|b| Backend::COMPILED.contains(b));
        for backend in compiled {
            for capability in [C::MailboxList, C::EnvelopeList, C::MessageRead] {
                assert_eq!(
                    support(*backend, capability),
                    PimSupport::Full,
                    "{backend} {capability}"
                );
            }
        }
    }

    #[test]
    fn a_backend_declares_a_capability_once() {
        for backend in Backend::ALL {
            let rows = declared(*backend);
            for (i, (capability, _)) in rows.iter().enumerate() {
                let again = rows[i + 1..].iter().any(|(other, _)| other == capability);
                assert!(!again, "{backend} declares {capability} twice");
            }
        }
    }

    /// The storage backends sending mail themselves are those declaring
    /// `submit`, the others sending over SMTP.
    #[test]
    fn the_storage_backends_sending_are_those_declaring_submit() {
        let sending = Vec::from_iter(
            STORAGE_ORDER
                .iter()
                .filter(|backend| support(**backend, C::Submit).is_served()),
        );
        let expected = [
            #[cfg(feature = "pimdir")]
            Backend::Pimdir,
            #[cfg(feature = "jmap")]
            Backend::Jmap,
            #[cfg(feature = "gmail")]
            Backend::Gmail,
            #[cfg(feature = "msgraph")]
            Backend::Msgraph,
        ];
        assert_eq!(sending, Vec::from_iter(expected.iter()));
    }
}
#[cfg(all(
    test,
    feature = "imap",
    feature = "jmap",
    feature = "maildir",
    feature = "smtp"
))]
mod resolution_tests {
    use crate::unified::capability::*;

    /// An account configuring `blocks`, its paths and servers never
    /// reached.
    fn account(blocks: &str) -> AccountConfig {
        toml::from_str(blocks).unwrap()
    }

    const MAILDIR_BLOCK: &str = "maildir.root = \"/nowhere\"\n";
    const IMAP_BLOCK: &str = "imap.server = \"imap://127.0.0.1:1\"\n";
    const JMAP_BLOCK: &str =
        "jmap.server = \"https://127.0.0.1:1\"\njmap.auth.bearer.token.command = \"false\"\n";
    const SMTP_BLOCK: &str = "smtp.server = \"127.0.0.1:1\"\n";

    #[test]
    fn the_ids_of_two_storage_backends_never_mix() {
        let config = account(&format!("{IMAP_BLOCK}{MAILDIR_BLOCK}"));
        let resolution = Resolution::of("a", &config, Backend::Auto);

        for capability in [
            C::MailboxList,
            C::EnvelopeList,
            C::MessageRead,
            C::FlagsSeen,
        ] {
            assert_eq!(resolution.transport(capability), Some(Backend::Maildir));
        }

        let pinned = Resolution::of("a", &config, Backend::Imap);
        assert_eq!(pinned.transport(C::MessageRead), Some(Backend::Imap));
        assert_eq!(pinned.transport(C::EnvelopeList), Some(Backend::Imap));
    }

    #[test]
    fn the_auto_reply_resolves_to_the_backend_keeping_it() {
        let config = account(&format!("{MAILDIR_BLOCK}{JMAP_BLOCK}"));
        let resolution = Resolution::of("a", &config, Backend::Auto);
        assert_eq!(resolution.storage, Some(Backend::Maildir));
        assert_eq!(resolution.transport(C::Vacation), Some(Backend::Jmap));

        let imap = Resolution::of("a", &account(IMAP_BLOCK), Backend::Auto);
        assert_eq!(imap.transport(C::Vacation), Some(Backend::Imap));
        let refused = imap.require(&[C::Vacation]).unwrap_err().to_string();
        assert!(refused.contains("himalaya sieve"), "{refused}");
    }

    #[test]
    fn a_maildir_keyword_flag_needs_the_dovecot_keywords_file() {
        use pimalaya_cli::error::code_of;

        use crate::error::ErrorCode;

        let config = account(&format!(
            "{MAILDIR_BLOCK}maildir.keywords.header = \"x-label\"\n"
        ));
        let resolution = Resolution::of("a", &config, Backend::Auto);
        let err = resolution.require(&[C::FlagsImportant]).unwrap_err();
        assert_eq!(
            code_of::<ErrorCode>(&err),
            Some(ErrorCode::CapabilityMissing)
        );
        assert!(
            err.to_string().contains("maildir.keywords.dovecot"),
            "{err}"
        );

        let config = account(&format!("{MAILDIR_BLOCK}maildir.keywords.dovecot = true\n"));
        let resolution = Resolution::of("a", &config, Backend::Auto);
        assert!(
            resolution
                .require(&[C::FlagsImportant, C::FlagsJunk])
                .is_ok()
        );
    }

    #[test]
    fn sending_resolves_on_its_own() {
        let imap = account(&format!("{IMAP_BLOCK}{SMTP_BLOCK}"));
        let resolution = Resolution::of("a", &imap, Backend::Auto);
        assert_eq!(resolution.storage, Some(Backend::Imap));
        assert_eq!(resolution.sender, Some(Backend::Smtp));

        let jmap = account(&format!("{JMAP_BLOCK}{SMTP_BLOCK}"));
        let resolution = Resolution::of("a", &jmap, Backend::Auto);
        assert_eq!(resolution.sender, Some(Backend::Jmap));

        let smtp_only = Resolution::of("a", &jmap, Backend::Smtp);
        assert_eq!(smtp_only.storage, None);
        assert_eq!(smtp_only.sender, Some(Backend::Smtp));
    }
}
