//! # Mbox JSON Schemas
//!
//! The schemas of the `mbox` commands' `--json` outputs, registered
//! under their invocation keys (see `crate::schema`).

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;

use crate::{
    mbox::{
        flag::list::MboxFlagListOutput, list::MboxListOutput, message::add::MboxMessageAddOutput,
    },
    utils::id::{IdReceipt, IdsReceipt},
};

/// Registers the schemas of the `mbox` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<MboxListOutput>("himalaya-mbox-list");
    registry.insert::<MboxFlagListOutput>("himalaya-mbox-flag-list");
    registry.insert::<MboxMessageAddOutput>("himalaya-mbox-message-add");

    for key in [
        "himalaya-mbox-create",
        "himalaya-mbox-delete",
        "himalaya-mbox-rename",
    ] {
        registry.insert::<IdReceipt>(key);
    }

    for key in [
        "himalaya-mbox-flag-add",
        "himalaya-mbox-flag-remove",
        "himalaya-mbox-flag-set",
        "himalaya-mbox-message-copy",
        "himalaya-mbox-message-move",
    ] {
        registry.insert::<IdsReceipt>(key);
    }
}
