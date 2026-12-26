//! # Mailbox
//!
//! A mailbox shared across all protocols.

use std::fmt;

use anyhow::{Result, bail};
use io_pim::mail::mailbox::PimMailbox;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A mailbox, also known as a folder.
///
/// What is not first-class in every protocol (an IMAP delimiter, a Maildir
/// path) goes through the protocol-specific subcommands instead. The role
/// is optional, so a backend without one still fits.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Mailbox {
    /// The identifier a follow-up command names the mailbox by.
    ///
    /// JMAP exposes an opaque id of its own, where IMAP and Maildir
    /// repeat `name`.
    pub id: String,
    /// The human-readable name.
    pub name: String,
    /// The special-use role, from the backend or a `mailbox.alias.<role>`
    /// entry, `null` when neither names one.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub role: Option<MailboxRole>,
    /// Total message count, `null` when counts were not asked for or the
    /// backend cannot answer cheaply.
    #[serde(default)]
    pub total: Option<u64>,
    /// Unread message count, `null` on the same terms as `total`.
    #[serde(default)]
    pub unread: Option<u64>,
}

impl From<PimMailbox> for Mailbox {
    /// The mailbox a backend's io-pim mailbox prints as, the unified
    /// listing and the raw commands alike.
    fn from(mailbox: PimMailbox) -> Self {
        Self {
            id: mailbox.id,
            name: mailbox.name,
            role: mailbox.role.map(|role| MailboxRole::parse(role.name())),
            total: mailbox.total,
            unread: mailbox.unread,
        }
    }
}

/// Refuses a mailbox NAME no backend can take: an empty or blank one, or
/// one holding a control character.
pub fn validate_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        bail!("Mailbox name must not be empty");
    }

    if name.chars().any(char::is_control) {
        bail!(
            "Mailbox name `{}` must not hold a control character",
            name.escape_debug()
        );
    }

    Ok(())
}

/// Special-use role of a mailbox.
///
/// Mirrors the IANA IMAP Mailbox Name Attributes registry, shared by the
/// JMAP mailbox roles (RFC 8621) and the IMAP SPECIAL-USE attributes (RFC
/// 6154). Serialized as its lowercase wire spelling.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MailboxRole {
    /// The mailbox new mail arrives in.
    Inbox,
    /// The virtual mailbox holding every message.
    All,
    /// The mailbox archived messages are kept in.
    Archive,
    /// The mailbox unsent messages are kept in.
    Drafts,
    /// The mailbox flagged messages are gathered in.
    Flagged,
    /// The mailbox important messages are gathered in.
    Important,
    /// The mailbox junk is gathered in.
    Junk,
    /// The mailbox sent messages are kept in.
    Sent,
    /// The virtual mailbox holding the subscribed ones.
    Subscribed,
    /// The mailbox deleted messages are kept in.
    Trash,
    /// A role no registry knows, kept verbatim.
    Other(String),
}

impl MailboxRole {
    /// Reads a role off its wire spelling, one leading `\` stripped and
    /// case insensitive.
    pub fn parse(raw: &str) -> Self {
        match raw.trim_start_matches('\\').to_ascii_lowercase().as_str() {
            "inbox" => Self::Inbox,
            "all" => Self::All,
            "archive" => Self::Archive,
            "drafts" => Self::Drafts,
            "flagged" => Self::Flagged,
            "important" => Self::Important,
            "junk" | "spam" => Self::Junk,
            "sent" => Self::Sent,
            "subscribed" => Self::Subscribed,
            "trash" => Self::Trash,
            _ => Self::Other(raw.into()),
        }
    }

    /// Reads a role a user named, `None` for a name no registry knows.
    pub fn known(name: &str) -> Option<Self> {
        match Self::parse(name) {
            Self::Other(_) => None,
            role => Some(role),
        }
    }

    /// The lowercase wire spelling.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Inbox => "inbox",
            Self::All => "all",
            Self::Archive => "archive",
            Self::Drafts => "drafts",
            Self::Flagged => "flagged",
            Self::Important => "important",
            Self::Junk => "junk",
            Self::Sent => "sent",
            Self::Subscribed => "subscribed",
            Self::Trash => "trash",
            Self::Other(raw) => raw,
        }
    }
}

impl fmt::Display for MailboxRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for MailboxRole {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for MailboxRole {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::parse(&String::deserialize(deserializer)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_not_blank_and_holds_no_control_character() {
        assert!(validate_name("Été 2026").is_ok());
        for name in ["", " ", "a\nb", "a\u{7f}"] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn role_serializes_as_its_wire_spelling() {
        let json = serde_json::to_string(&[MailboxRole::Junk, MailboxRole::parse("\\Custom")]);
        assert_eq!(json.unwrap(), r#"["junk","\\Custom"]"#);
    }
}
