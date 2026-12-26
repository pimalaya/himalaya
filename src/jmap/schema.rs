//! # JMAP JSON Schemas
//!
//! The schemas of the `jmap` commands' `--json` outputs, registered under
//! their invocation keys (see `crate::schema`), each as a
//! [`Refusable`] the server may refuse.

use pimalaya_cli::{clap::commands::json_schema::JsonSchemaRegistry, output::Bytes};

use crate::{
    error::refusal::Refusable,
    jmap::{
        email::{
            import::JmapEmailImportOutput, parse::JmapEmailParseOutput,
            query::JmapEmailQueryOutput, read::JmapEmailReadOutput,
        },
        identity::get::JmapIdentityGetOutput,
        mailbox::query::JmapMailboxQueryOutput,
        query::JmapQueryOutput,
        set::JmapSetReceipt,
        submission::query::JmapSubmissionQueryOutput,
        thread::get::JmapThreadGetOutput,
        vacation::get::JmapVacationResponseGetOutput,
    },
    raw::json::RawJsonOutput,
    utils::id::IdReceipt,
};

/// Registers the schemas of the `jmap` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<Refusable<RawJsonOutput>>("himalaya-jmap-request");
    registry.insert::<Refusable<JmapQueryOutput>>("himalaya-jmap-query");
    registry.insert::<Refusable<JmapMailboxQueryOutput>>("himalaya-jmap-mailbox-get");
    registry.insert::<Refusable<JmapMailboxQueryOutput>>("himalaya-jmap-mailbox-query");
    registry.insert::<Refusable<JmapEmailQueryOutput>>("himalaya-jmap-email-get");
    registry.insert::<Refusable<JmapEmailQueryOutput>>("himalaya-jmap-email-query");
    registry.insert::<Refusable<JmapEmailParseOutput>>("himalaya-jmap-email-parse");
    registry.insert::<Refusable<JmapThreadGetOutput>>("himalaya-jmap-thread-get");
    registry.insert::<Refusable<JmapIdentityGetOutput>>("himalaya-jmap-identity-get");

    for key in [
        "himalaya-jmap-submission-get",
        "himalaya-jmap-submission-query",
        "himalaya-jmap-submission-create",
    ] {
        registry.insert::<Refusable<JmapSubmissionQueryOutput>>(key);
    }

    registry
        .insert::<Refusable<JmapVacationResponseGetOutput>>("himalaya-jmap-vacation-response-get");

    for key in [
        "himalaya-jmap-email-copy",
        "himalaya-jmap-email-delete",
        "himalaya-jmap-email-update",
        "himalaya-jmap-identity-delete",
        "himalaya-jmap-mailbox-destroy",
        "himalaya-jmap-submission-cancel",
    ] {
        registry.insert::<Refusable<JmapSetReceipt>>(key);
    }

    registry.insert::<Refusable<Bytes>>("himalaya-jmap-email-export");
    registry.insert::<Refusable<JmapEmailImportOutput>>("himalaya-jmap-email-import");
    registry.insert::<Refusable<JmapEmailReadOutput>>("himalaya-jmap-email-read");

    for key in [
        "himalaya-jmap-identity-create",
        "himalaya-jmap-identity-update",
        "himalaya-jmap-mailbox-create",
        "himalaya-jmap-mailbox-update",
        "himalaya-jmap-vacation-response-set",
    ] {
        registry.insert::<Refusable<IdReceipt>>(key);
    }
}
