//! # Gmail JSON Schemas
//!
//! The schemas of the `gmail` commands' `--json` outputs, registered under
//! their invocation keys (see `crate::schema`), each as a
//! [`Refusable`] the server may refuse.

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;

use crate::{
    error::refusal::Refusable,
    gmail::{
        drafts::{GmailDraftWriteOutput, get::GmailDraftGetOutput, list::GmailDraftListOutput},
        history::list::GmailHistoryListOutput,
        labels::{get::GmailLabelGetOutput, list::GmailLabelListOutput},
        messages::{get::GmailMessageGetOutput, list::GmailMessageListOutput},
        profile::get::GmailProfileOutput,
        settings::{
            autoforwarding::get::GmailSettingsAutoForwardingGetOutput,
            delegates::{
                get::GmailSettingsDelegateGetOutput, list::GmailSettingsDelegateListOutput,
            },
            filters::{get::GmailSettingsFilterGetOutput, list::GmailSettingsFilterListOutput},
            forwarding_addresses::{
                get::GmailSettingsForwardingAddressGetOutput,
                list::GmailSettingsForwardingAddressListOutput,
            },
            imap::get::GmailSettingsImapGetOutput,
            language::get::GmailSettingsLanguageGetOutput,
            pop::get::GmailSettingsPopGetOutput,
            sendas::{get::GmailSettingsSendAsGetOutput, list::GmailSettingsSendAsListOutput},
            vacation::get::GmailSettingsVacationGetOutput,
        },
        threads::{get::GmailThreadGetOutput, list::GmailThreadListOutput},
    },
    raw::json::RawJsonOutput,
    schema::{BytesOrSaved, ViewOrRaw},
    utils::id::{IdReceipt, IdsReceipt},
};

/// Registers the schemas of the `gmail` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<Refusable<RawJsonOutput>>("himalaya-gmail-request");
    registry.insert::<Refusable<GmailProfileOutput>>("himalaya-gmail-profile-get");
    registry.insert::<Refusable<GmailLabelListOutput>>("himalaya-gmail-labels-list");
    registry.insert::<Refusable<GmailLabelGetOutput>>("himalaya-gmail-labels-get");
    registry.insert::<Refusable<GmailMessageListOutput>>("himalaya-gmail-messages-list");
    registry.insert::<Refusable<ViewOrRaw<GmailMessageGetOutput>>>("himalaya-gmail-messages-get");
    registry.insert::<Refusable<GmailDraftListOutput>>("himalaya-gmail-drafts-list");
    registry.insert::<Refusable<ViewOrRaw<GmailDraftGetOutput>>>("himalaya-gmail-drafts-get");
    registry.insert::<Refusable<GmailDraftWriteOutput>>("himalaya-gmail-drafts-create");
    registry.insert::<Refusable<GmailDraftWriteOutput>>("himalaya-gmail-drafts-update");
    registry.insert::<Refusable<GmailThreadListOutput>>("himalaya-gmail-threads-list");
    registry.insert::<Refusable<GmailThreadGetOutput>>("himalaya-gmail-threads-get");
    registry.insert::<Refusable<GmailHistoryListOutput>>("himalaya-gmail-history-list");
    registry
        .insert::<Refusable<GmailSettingsFilterListOutput>>("himalaya-gmail-settings-filters-list");
    registry
        .insert::<Refusable<GmailSettingsFilterGetOutput>>("himalaya-gmail-settings-filters-get");
    registry.insert::<Refusable<GmailSettingsForwardingAddressListOutput>>(
        "himalaya-gmail-settings-forwarding-addresses-list",
    );
    registry.insert::<Refusable<GmailSettingsForwardingAddressGetOutput>>(
        "himalaya-gmail-settings-forwarding-addresses-get",
    );
    registry.insert::<Refusable<GmailSettingsDelegateListOutput>>(
        "himalaya-gmail-settings-delegates-list",
    );
    registry.insert::<Refusable<GmailSettingsDelegateGetOutput>>(
        "himalaya-gmail-settings-delegates-get",
    );
    registry
        .insert::<Refusable<GmailSettingsSendAsListOutput>>("himalaya-gmail-settings-send-as-list");
    registry
        .insert::<Refusable<GmailSettingsSendAsGetOutput>>("himalaya-gmail-settings-send-as-get");

    for op in ["get", "set"] {
        let key = |setting: &str| format!("himalaya-gmail-settings-{setting}-{op}");
        registry.insert::<Refusable<GmailSettingsVacationGetOutput>>(key("vacation"));
        registry.insert::<Refusable<GmailSettingsAutoForwardingGetOutput>>(key("auto-forwarding"));
        registry.insert::<Refusable<GmailSettingsPopGetOutput>>(key("pop"));
        registry.insert::<Refusable<GmailSettingsImapGetOutput>>(key("imap"));
        registry.insert::<Refusable<GmailSettingsLanguageGetOutput>>(key("language"));
    }

    for key in [
        "himalaya-gmail-drafts-delete",
        "himalaya-gmail-drafts-send",
        "himalaya-gmail-labels-create",
        "himalaya-gmail-labels-delete",
        "himalaya-gmail-labels-update",
        "himalaya-gmail-messages-delete",
        "himalaya-gmail-messages-import",
        "himalaya-gmail-messages-insert",
        "himalaya-gmail-messages-modify",
        "himalaya-gmail-messages-send",
        "himalaya-gmail-messages-trash",
        "himalaya-gmail-messages-untrash",
        "himalaya-gmail-settings-delegates-create",
        "himalaya-gmail-settings-delegates-delete",
        "himalaya-gmail-settings-filters-create",
        "himalaya-gmail-settings-filters-delete",
        "himalaya-gmail-settings-forwarding-addresses-create",
        "himalaya-gmail-settings-forwarding-addresses-delete",
        "himalaya-gmail-settings-send-as-create",
        "himalaya-gmail-settings-send-as-delete",
        "himalaya-gmail-settings-send-as-update",
        "himalaya-gmail-settings-send-as-verify",
        "himalaya-gmail-threads-delete",
        "himalaya-gmail-threads-modify",
        "himalaya-gmail-threads-trash",
        "himalaya-gmail-threads-untrash",
    ] {
        registry.insert::<Refusable<IdReceipt>>(key);
    }

    registry.insert::<Refusable<IdsReceipt>>("himalaya-gmail-messages-batch-delete");
    registry.insert::<Refusable<IdsReceipt>>("himalaya-gmail-messages-batch-modify");
    registry.insert::<Refusable<BytesOrSaved>>("himalaya-gmail-attachments-get");
}
