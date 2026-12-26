//! # Unified JSON Schemas
//!
//! The schemas of the unified commands' `--json` outputs, registered under
//! their invocation keys (see `crate::schema`).

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;
use serde_json::Value;

use crate::{
    schema::{TemplateOrRoute, ViewOrRaw},
    unified::{
        attachment::{download::AttachmentDownloadOutput, list::AttachmentListOutput},
        envelope::output::EnvelopeListOutput,
        flag::cli::FlagOutput,
        mailbox::{
            create::MailboxCreateOutput, delete::MailboxDeleteOutput, list::MailboxListOutput,
            rename::MailboxRenameOutput,
        },
        message::{
            copy::CopyOutput,
            delete::DeleteOutput,
            handler::{MessageRouteOutput, MessageTemplateOutput},
            parse::MessageParseOutput,
            read::MessageReadOutput,
        },
        vacation::{get::VacationGetOutput, set::VacationSetOutput},
    },
};

/// Registers the schemas of the unified commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<MailboxListOutput>("himalaya-mailbox-list");
    registry.insert::<MailboxCreateOutput>("himalaya-mailbox-create");
    registry.insert::<MailboxRenameOutput>("himalaya-mailbox-rename");
    registry.insert::<MailboxDeleteOutput>("himalaya-mailbox-delete");
    registry.insert::<EnvelopeListOutput>("himalaya-envelope-list");
    registry.insert::<EnvelopeListOutput>("himalaya-envelope-search");

    for (op, done) in [("add", "added"), ("set", "set"), ("remove", "removed")] {
        let key = format!("himalaya-flag-{op}");
        registry.insert::<FlagOutput>(&key);
        let mut title = format!("Flag{op}Output");
        title[4..5].make_ascii_uppercase();
        let text = format!("The `flag {op}` output, naming the flags that were {done}.");
        describe(registry, &key, &title, &text, None);
    }

    registry.insert::<MessageRouteOutput>("himalaya-message-add");

    for (op, done) in [("copy", "copied"), ("move", "moved")] {
        let key = format!("himalaya-message-{op}");
        registry.insert::<CopyOutput>(&key);
        let mut title = format!("Message{op}Output");
        title[7..8].make_ascii_uppercase();
        let text = format!("The `message {op}` output: how many messages were {done}.");
        let count = format!("How many of the given messages were {done}.");
        describe(registry, &key, &title, &text, Some(&count));
    }

    registry.insert::<MessageRouteOutput>("himalaya-message-send");
    registry.insert::<ViewOrRaw<MessageReadOutput>>("himalaya-message-read");
    registry.insert::<MessageParseOutput>("himalaya-message-parse");
    registry.insert::<DeleteOutput>("himalaya-message-delete");

    for key in [
        "himalaya-message-compose",
        "himalaya-message-reply",
        "himalaya-message-forward",
    ] {
        registry.insert::<TemplateOrRoute<MessageTemplateOutput, MessageRouteOutput>>(key);
    }

    registry.insert::<AttachmentListOutput>("himalaya-attachment-list");
    registry.insert::<AttachmentDownloadOutput>("himalaya-attachment-download");
    registry.insert::<VacationGetOutput>("himalaya-vacation-get");
    registry.insert::<VacationSetOutput>("himalaya-vacation-set");
}

/// Gives the schema of `key` the `title` and `description` of the output
/// its command printed on its own, for an output several commands share.
///
/// Its `count` property gets the `count` description.
fn describe(
    registry: &mut JsonSchemaRegistry,
    key: &str,
    title: &str,
    description: &str,
    count: Option<&str>,
) {
    let Some(Value::Object(schema)) = registry.schemas.get_mut(key) else {
        return;
    };

    schema.insert("title".into(), title.into());
    schema.insert("description".into(), description.into());

    let property = schema
        .get_mut("properties")
        .and_then(|p| p.get_mut("count"));
    if let (Some(count), Some(Value::Object(property))) = (count, property) {
        property.insert("description".into(), count.into());
    }
}
