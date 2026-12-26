//! # Maildir JSON Schemas
//!
//! The schemas of the `maildir` commands' `--json` outputs, registered
//! under their invocation keys (see `crate::schema`).

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;

use crate::{
    maildir::{
        flag::list::MaildirFlagListOutput, list::MaildirListOutput,
        message::add::MaildirMessageAddOutput,
    },
    utils::id::{IdReceipt, IdsReceipt},
};

/// Registers the schemas of the `maildir` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<MaildirListOutput>("himalaya-maildir-list");
    registry.insert::<MaildirFlagListOutput>("himalaya-maildir-flag-list");
    registry.insert::<MaildirMessageAddOutput>("himalaya-maildir-message-add");

    for key in [
        "himalaya-maildir-create",
        "himalaya-maildir-delete",
        "himalaya-maildir-rename",
    ] {
        registry.insert::<IdReceipt>(key);
    }

    for key in [
        "himalaya-maildir-flag-add",
        "himalaya-maildir-flag-remove",
        "himalaya-maildir-flag-set",
        "himalaya-maildir-message-copy",
        "himalaya-maildir-message-move",
    ] {
        registry.insert::<IdsReceipt>(key);
    }
}
