//! # Capabilities
//!
//! Which backend of an account answers each unified verb, and the
//! `--help` footer of each unified leaf.
//!
//! The capabilities, their levels and the search options are io-pim's
//! ([`PimCapability`], [`PimSupport`]), named after pimdir STORAGE Annex
//! B without its domain word: himalaya's `message.move` is pimdir's
//! `mail.message.move`.
//!
//! Each backend declares the rows it serves; the build's backends hold
//! the rows of those it compiles.
//!
//! A verb runs on the first backend of the account serving it, io-pim's
//! routing ([`Routing`]); its arguments are checked against that backend.
//!
//! Two tiers decide. The static tier, the declared rows, is known without
//! connecting, so a verb no backend serves fails before credentials, TLS
//! or authentication.
//!
//! A row [`PimSupport::Server`] leaves the answer to what the server
//! advertises once connected, the binding refusing then.
//!
//! A backend this build leaves out declares nothing: the `--help` names it
//! with the feature building it.

#![cfg_attr(not(unified), allow(dead_code))]

use anyhow::Result;
use io_pim::capability::{PimCapability, PimSearchOption, PimSupport, pim_capability_support};
#[cfg(unified)]
use io_pim::{backends::PimBackends, capability::PimCapabilities, endpoint::PimSupports};
#[cfg(unified)]
use io_pim_backends::Backend;
use io_pim_backends::BackendKind;
use io_pimdir::search::query::PimdirQueryPredicate;
use pimalaya_cli::{capability::CapabilityLevel, error::CodedError};

#[cfg(unified)]
use crate::config::pim::AccountBackends;
use crate::{config::account::AccountConfig, error::code::ErrorCode, unified::backend::COMPILED};

use PimCapability as C;
use PimSearchOption as O;

/// The storage backends, in the order an account's first configured
/// one is picked: local before network.
pub const STORAGE_ORDER: &[BackendKind] = &[
    BackendKind::Maildir,
    BackendKind::Mbox,
    BackendKind::Pimdir,
    BackendKind::Jmap,
    BackendKind::Gmail,
    BackendKind::Msgraph,
    BackendKind::Imap,
];

/// The backends serving the unified commands, in the order the help lists
/// them.
const UNIFIED: &[BackendKind] = &[
    BackendKind::Imap,
    BackendKind::Jmap,
    BackendKind::Gmail,
    BackendKind::Msgraph,
    BackendKind::Maildir,
    BackendKind::Mbox,
    BackendKind::Pimdir,
    BackendKind::Smtp,
];

/// The sending backends filing every message they send in their sent
/// mailbox themselves, so a send keeping no copy is one they cannot make.
const FILES_SENT_COPY: &[BackendKind] = &[BackendKind::Msgraph];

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

#[cfg(feature = "pimdir")]
impl From<io_pimdir::client::pim::PimdirStoreSupport> for StoreSupport {
    fn from(support: io_pimdir::client::pim::PimdirStoreSupport) -> Self {
        use io_pimdir::client::pim::PimdirStoreLevel;

        let level = match support.level {
            PimdirStoreLevel::Full => CapabilityLevel::Full,
            PimdirStoreLevel::Partial => CapabilityLevel::Partial,
            PimdirStoreLevel::None => CapabilityLevel::None,
        };
        let detail = support.detail;
        Self { level, detail }
    }
}

/// The backends an account's capabilities route over, in its order.
#[cfg(unified)]
pub type Routing = PimBackends<Backend>;

/// No backend: this build compiles none serving a unified verb.
#[cfg(not(unified))]
pub struct Routing;

/// The routing of an account under `filter`, reading only which blocks
/// it configures, so nothing connects.
#[cfg(unified)]
pub fn routing(config: &AccountConfig, filter: Option<BackendKind>) -> Routing {
    AccountBackends::of(config, filter).pim
}

/// The routing of an account: none in this build.
#[cfg(not(unified))]
pub fn routing(_config: &AccountConfig, _filter: Option<BackendKind>) -> Routing {
    Routing
}

/// The capabilities the backend running `capability` is found by.
///
/// A flag, a search option, a copy filed on send and the trash are found
/// by those of the command they belong to.
fn route(capability: PimCapability) -> Vec<PimCapability> {
    match capability {
        C::Search(_) => vec![C::EnvelopeSearch],
        C::SubmitCopy => vec![C::Submit],
        C::MessageTrash => vec![C::MessageTrash, C::MessageRemove],
        capability if FLAGS.contains(&capability) => FLAGS.to_vec(),
        capability => vec![capability],
    }
}

/// The backends running `capability` for the account, in order, and how
/// the first, the first serving its route, serves it.
///
/// A send keeping its copy names the sender, then the backend filing it
/// when the sender does not, as io-pim's send picks them. Without one
/// serving it, the storage (none for a send), which refuses it.
#[cfg(unified)]
pub fn serving(routing: &Routing, capability: PimCapability) -> (Vec<BackendKind>, PimSupport) {
    let mut backends = routing.iter().map(|(_, backend)| backend);

    let backend = match routing.position(&route(capability)) {
        Ok(position) => backends.nth(position),
        Err(_) if sends(capability) => None,
        Err(_) => backends.find(|b| STORAGE_ORDER.contains(&b.kind())),
    };

    let Some(backend) = backend else {
        return (Vec::new(), PimSupport::None("no transport"));
    };

    let support = binding_support(backend, capability);
    let mut kinds = vec![backend.kind()];

    if capability == C::SubmitCopy && !backend.supports(C::MessageFile) {
        let mut backends = routing.iter().map(|(_, backend)| backend);
        let storage = match routing.position(&[C::MessageFile]) {
            Ok(position) => backends.nth(position),
            Err(_) => None,
        };
        kinds.extend(storage.map(|storage| storage.kind()));
    }

    (kinds, support)
}

/// The backends running `capability`: none in this build.
#[cfg(not(unified))]
pub fn serving(_routing: &Routing, _capability: PimCapability) -> (Vec<BackendKind>, PimSupport) {
    (Vec::new(), PimSupport::None("no transport"))
}

/// How `backend` serves `capability`, as its configuration reads it: the
/// keyword flags of a Maildir follow `maildir.keywords.dovecot`.
#[cfg(unified)]
#[allow(irrefutable_let_patterns)]
fn binding_support(backend: &Backend, capability: PimCapability) -> PimSupport {
    #[cfg(feature = "maildir")]
    if let Backend::Maildir(maildir) = backend {
        let support = maildir.config.support(capability);
        return support.unwrap_or(PimSupport::None("not implemented"));
    }

    support(backend.kind(), capability)
}

/// Refuses the first of `capabilities` the backend running it does not
/// serve, before anything connects.
///
/// A search option is refused as a search, under `search-unsupported`,
/// any other capability under `capability-missing`.
pub fn require(
    account: &str,
    filter: Option<BackendKind>,
    routing: &Routing,
    capabilities: &[PimCapability],
) -> Result<()> {
    for capability in capabilities {
        let (backends, support) = serving(routing, *capability);

        let Some(backend) = backends.first() else {
            return Err(no_transport(account, filter, *capability));
        };

        let PimSupport::None(detail) = support else {
            continue;
        };

        if let C::Search(option) = capability {
            let word = option.word();
            let message = format!("Cannot search `{word}` over {backend}: {detail}");
            return Err(CodedError::new(ErrorCode::SearchUnsupported, message).into());
        }

        let message = format!("Account `{account}` cannot `{capability}` over {backend}: {detail}");
        return Err(missing(message));
    }

    Ok(())
}

/// The sending backend filing every message it sends in its sent mailbox
/// itself, `None` when the account sends otherwise.
pub fn files_sent_copy(routing: &Routing) -> Option<BackendKind> {
    let (backends, _) = serving(routing, C::Submit);
    let sender = backends.first().copied();
    sender.filter(|backend| FILES_SENT_COPY.contains(backend))
}

/// Refuses `--no-save` when the sending backend files every sent message
/// itself, which would keep a copy anyway.
pub fn require_no_copy(account: &str, routing: &Routing) -> Result<()> {
    let Some(backend) = files_sent_copy(routing) else {
        return Ok(());
    };

    let detail = "it files every message it sends in its sent mailbox itself";
    Err(missing(format!(
        "Account `{account}` cannot send keeping no copy (`--no-save`) over {backend}: {detail}"
    )))
}

/// The refusal of a capability no backend of the account answers.
fn no_transport(
    account: &str,
    filter: Option<BackendKind>,
    capability: PimCapability,
) -> anyhow::Error {
    let kind = if sends(capability) {
        "sending backend (JMAP, Gmail, Graph, pimdir or SMTP)"
    } else if is_account_feature(capability) {
        "backend serving it"
    } else {
        "storage backend"
    };
    let filter = match filter {
        None => String::new(),
        Some(filter) => format!(" that `--backend {filter}` allows"),
    };

    missing(format!(
        "Account `{account}` cannot `{capability}`: it configures no {kind}{filter}"
    ))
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
    pub fn is_served(&self, routing: &Routing) -> bool {
        self.capabilities.is_empty()
            || self
                .capabilities
                .iter()
                .any(|capability| serving(routing, *capability).1.is_served())
    }

    /// The arguments whose capability the account does not serve.
    pub fn unserved_args(&self, routing: &Routing) -> Vec<&'static str> {
        self.optional
            .iter()
            .filter(|(_, capability)| !serving(routing, *capability).1.is_served())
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
pub fn declared(backend: BackendKind) -> &'static [(PimCapability, PimSupport)] {
    match backend {
        #[cfg(feature = "imap")]
        BackendKind::Imap => io_imap::pim::ImapPimConfig::CAPABILITIES,
        #[cfg(feature = "jmap")]
        BackendKind::Jmap => io_jmap::pim::JmapPimConfig::CAPABILITIES,
        #[cfg(feature = "gmail")]
        BackendKind::Gmail => io_gmail::pim::GmailPimConfig::CAPABILITIES,
        #[cfg(feature = "msgraph")]
        BackendKind::Msgraph => io_msgraph::pim::MsgraphPimConfig::CAPABILITIES,
        #[cfg(feature = "maildir")]
        BackendKind::Maildir => io_maildir::pim::MaildirPimConfig::CAPABILITIES,
        #[cfg(feature = "mbox")]
        BackendKind::Mbox => io_mbox::pim::MboxPimConfig::CAPABILITIES,
        #[cfg(feature = "pimdir")]
        BackendKind::Pimdir => io_pimdir::client::pim::PimdirPimConfig::CAPABILITIES,
        #[cfg(feature = "smtp")]
        BackendKind::Smtp => io_smtp::pim::SmtpPimConfig::CAPABILITIES,
        _ => &[],
    }
}

/// The backends of the unified commands, in the order the help lists
/// them, each with the rows it declares when this build compiles it.
fn declarations() -> Vec<(&'static str, &'static [(PimCapability, PimSupport)])> {
    let compiled = UNIFIED.iter().filter(|b| COMPILED.contains(b));
    compiled.map(|b| (b.name(), declared(*b))).collect()
}

/// The backends of the unified commands this build leaves out, in the
/// order the help lists them.
fn left_out() -> Vec<&'static str> {
    let left_out = UNIFIED.iter().filter(|b| !COMPILED.contains(b));
    left_out.map(|b| b.name()).collect()
}

/// How `backend` serves `capability`, `none` for a row it does not
/// declare.
pub fn support(backend: BackendKind, capability: PimCapability) -> PimSupport {
    let declared = pim_capability_support(declared(backend), capability);
    declared.unwrap_or(PimSupport::None("not implemented"))
}

/// A refusal under `capability-missing`, raised by the routing up front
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
/// routing enforces. Empty for a leaf reaching no transport.
pub fn help(group: &str, leaf: &str) -> String {
    let Some(leaf) = self::leaf(group, leaf) else {
        return String::new();
    };

    #[cfg(unified)]
    let (declared, left_out) = (declarations(), self::left_out());
    #[cfg(not(unified))]
    let declared: Vec<(&str, &[(PimCapability, PimSupport)])> = Vec::new();
    #[cfg(not(unified))]
    let left_out: Vec<&str> = Vec::new();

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
pub(crate) fn allows(filter: Option<BackendKind>, backend: BackendKind) -> bool {
    filter.is_none_or(|filter| filter == backend)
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
pub(crate) fn configures(config: &AccountConfig, backend: BackendKind) -> bool {
    match backend {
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
    use crate::unified::{backend::BACKENDS, capability::*};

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
        let compiled = STORAGE_ORDER.iter().filter(|b| COMPILED.contains(b));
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
        for backend in BACKENDS {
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
            BackendKind::Pimdir,
            #[cfg(feature = "jmap")]
            BackendKind::Jmap,
            #[cfg(feature = "gmail")]
            BackendKind::Gmail,
            #[cfg(feature = "msgraph")]
            BackendKind::Msgraph,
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
mod routing_tests {
    use crate::unified::capability::*;

    /// The routing of an account configuring `blocks`, its paths and
    /// servers never reached.
    fn account(blocks: &str, filter: Option<BackendKind>) -> Routing {
        let config: AccountConfig = toml::from_str(blocks).unwrap();
        routing(&config, filter)
    }

    /// The backend running `capability`.
    fn backend(routing: &Routing, capability: PimCapability) -> Option<BackendKind> {
        serving(routing, capability).0.first().copied()
    }

    const MAILDIR_BLOCK: &str = "maildir.root = \"/nowhere\"\n";
    const IMAP_BLOCK: &str = "imap.server = \"imap://127.0.0.1:1\"\n";
    const JMAP_BLOCK: &str =
        "jmap.server = \"https://127.0.0.1:1\"\njmap.auth.bearer.token.command = \"false\"\n";
    const SMTP_BLOCK: &str = "smtp.server = \"127.0.0.1:1\"\n";

    #[test]
    fn the_ids_of_two_storage_backends_never_mix() {
        let blocks = format!("{IMAP_BLOCK}{MAILDIR_BLOCK}");
        let routing = account(&blocks, None);

        for capability in [
            C::MailboxList,
            C::EnvelopeList,
            C::MessageRead,
            C::FlagsSeen,
        ] {
            assert_eq!(backend(&routing, capability), Some(BackendKind::Maildir));
        }

        let pinned = account(&blocks, Some(BackendKind::Imap));
        assert_eq!(backend(&pinned, C::MessageRead), Some(BackendKind::Imap));
        assert_eq!(backend(&pinned, C::EnvelopeList), Some(BackendKind::Imap));
    }

    #[test]
    fn the_auto_reply_runs_on_the_backend_keeping_it() {
        let routing = account(&format!("{MAILDIR_BLOCK}{JMAP_BLOCK}"), None);
        assert_eq!(
            backend(&routing, C::EnvelopeList),
            Some(BackendKind::Maildir)
        );
        assert_eq!(backend(&routing, C::Vacation), Some(BackendKind::Jmap));

        let imap = account(IMAP_BLOCK, None);
        assert_eq!(backend(&imap, C::Vacation), Some(BackendKind::Imap));
        let refused = require("a", None, &imap, &[C::Vacation]).unwrap_err();
        let refused = refused.to_string();
        assert!(
            refused.contains("no auto-reply; a sieve script"),
            "{refused}"
        );
    }

    #[test]
    fn a_maildir_keyword_flag_needs_the_dovecot_keywords_file() {
        use pimalaya_cli::error::code_of;

        use crate::error::code::ErrorCode;

        let blocks = format!("{MAILDIR_BLOCK}maildir.keywords.header = \"x-label\"\n");
        let routing = account(&blocks, None);
        let err = require("a", None, &routing, &[C::FlagsImportant]).unwrap_err();
        assert_eq!(
            code_of::<ErrorCode>(&err),
            Some(ErrorCode::CapabilityMissing)
        );
        assert!(
            err.to_string().contains("maildir.keywords.dovecot"),
            "{err}"
        );

        let blocks = format!("{MAILDIR_BLOCK}maildir.keywords.dovecot = true\n");
        let routing = account(&blocks, None);
        let flags = [C::FlagsImportant, C::FlagsJunk];
        assert!(require("a", None, &routing, &flags).is_ok());
    }

    #[test]
    fn sending_runs_on_the_first_backend_sending() {
        let imap = account(&format!("{IMAP_BLOCK}{SMTP_BLOCK}"), None);
        assert_eq!(backend(&imap, C::EnvelopeList), Some(BackendKind::Imap));
        assert_eq!(backend(&imap, C::Submit), Some(BackendKind::Smtp));

        let blocks = format!("{JMAP_BLOCK}{SMTP_BLOCK}");
        let jmap = account(&blocks, None);
        assert_eq!(backend(&jmap, C::Submit), Some(BackendKind::Jmap));

        let smtp_only = account(&blocks, Some(BackendKind::Smtp));
        assert_eq!(backend(&smtp_only, C::EnvelopeList), None);
        assert_eq!(backend(&smtp_only, C::Submit), Some(BackendKind::Smtp));
    }

    /// A send keeping its copy names the sender, then the backend filing
    /// the copy when the sender does not file it itself.
    #[test]
    fn a_sent_copy_names_the_sender_then_the_backend_filing_it() {
        use BackendKind::{Imap, Jmap, Smtp};

        let imap = account(&format!("{IMAP_BLOCK}{SMTP_BLOCK}"), None);
        assert_eq!(serving(&imap, C::SubmitCopy).0, [Smtp, Imap]);
        assert_eq!(serving(&imap, C::Submit).0, [Smtp]);

        let jmap = account(&format!("{JMAP_BLOCK}{SMTP_BLOCK}"), None);
        assert_eq!(serving(&jmap, C::SubmitCopy).0, [Jmap]);

        let smtp_only = account(SMTP_BLOCK, None);
        assert_eq!(serving(&smtp_only, C::SubmitCopy).0, [Smtp]);

        let none = account(MAILDIR_BLOCK, None);
        assert!(serving(&none, C::SubmitCopy).0.is_empty());
    }

    /// A verb the storage backend does not serve runs on the next backend
    /// serving it; one no backend serves is refused over the storage.
    #[test]
    fn a_verb_runs_on_the_next_backend_serving_it() {
        use pimalaya_cli::error::code_of;

        use crate::error::code::ErrorCode;

        let routing = account(&format!("{MAILDIR_BLOCK}{JMAP_BLOCK}"), None);
        assert_eq!(backend(&routing, C::Submit), Some(BackendKind::Jmap));
        assert!(require("a", None, &routing, &[C::SubmitCopy, C::Submit]).is_ok());

        let maildir = account(MAILDIR_BLOCK, None);
        let err = require("a", None, &maildir, &[C::Vacation]).unwrap_err();
        assert_eq!(
            code_of::<ErrorCode>(&err),
            Some(ErrorCode::CapabilityMissing)
        );
        assert!(err.to_string().contains("over maildir"), "{err}");

        let err = require("a", None, &maildir, &[C::Submit]).unwrap_err();
        assert!(err.to_string().contains("no sending backend"), "{err}");
    }
}
