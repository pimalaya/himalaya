//! # Microsoft Graph JSON Schemas
//!
//! The schemas of the `msgraph` commands' `--json` outputs, registered
//! under their invocation keys (see `crate::schema`), each as a
//! [`Refusable`] the server may refuse.

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;

use crate::{
    error::refusal::Refusable,
    msgraph::{
        attachments::list::MsgraphAttachmentListOutput,
        mail_folders::{get::MsgraphMailFolderGetOutput, list::MsgraphMailFolderListOutput},
        messages::{
            get::MsgraphMessageGetOutput, list::MsgraphMessageListOutput,
            send::MsgraphMessageSendOutput,
        },
        profile::get::MsgraphProfileOutput,
    },
    raw::json::RawJsonOutput,
    schema::{BytesOrSaved, ViewOrRaw},
    utils::id::IdReceipt,
};

/// Registers the schemas of the `msgraph` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<Refusable<RawJsonOutput>>("himalaya-msgraph-request");
    registry.insert::<Refusable<MsgraphProfileOutput>>("himalaya-msgraph-profile-get");
    registry.insert::<Refusable<MsgraphMailFolderListOutput>>("himalaya-msgraph-mail-folders-list");
    registry.insert::<Refusable<MsgraphMailFolderListOutput>>(
        "himalaya-msgraph-mail-folders-child-folders",
    );
    registry.insert::<Refusable<MsgraphMailFolderGetOutput>>("himalaya-msgraph-mail-folders-get");
    registry.insert::<Refusable<MsgraphMessageListOutput>>("himalaya-msgraph-messages-list");
    registry
        .insert::<Refusable<ViewOrRaw<MsgraphMessageGetOutput>>>("himalaya-msgraph-messages-get");
    registry.insert::<Refusable<MsgraphAttachmentListOutput>>("himalaya-msgraph-attachments-list");

    for key in [
        "himalaya-msgraph-attachments-create",
        "himalaya-msgraph-attachments-delete",
        "himalaya-msgraph-mail-folders-copy",
        "himalaya-msgraph-mail-folders-create",
        "himalaya-msgraph-mail-folders-delete",
        "himalaya-msgraph-mail-folders-move",
        "himalaya-msgraph-mail-folders-rename",
        "himalaya-msgraph-messages-copy",
        "himalaya-msgraph-messages-create",
        "himalaya-msgraph-messages-delete",
        "himalaya-msgraph-messages-move",
        "himalaya-msgraph-messages-send-draft",
        "himalaya-msgraph-messages-update",
    ] {
        registry.insert::<Refusable<IdReceipt>>(key);
    }

    registry.insert::<Refusable<MsgraphMessageSendOutput>>("himalaya-msgraph-messages-send");
    registry.insert::<Refusable<BytesOrSaved>>("himalaya-msgraph-attachments-get");
}
