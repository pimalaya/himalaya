//! # Pimdir JSON Schemas
//!
//! The schemas of the `pimdir` commands' `--json` outputs, registered
//! under their invocation keys (see `crate::schema`).

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;

use crate::{
    pimdir::{
        attachment::list::PimdirAttachmentListOutput,
        count::PimdirCountOutput,
        flag::{PimdirFlagStageOutput, list::PimdirFlagListOutput},
        mailbox::{
            create::PimdirMailboxCreateOutput, delete::PimdirMailboxDeleteOutput,
            list::PimdirMailboxListOutput, rename::PimdirMailboxRenameOutput,
        },
        message::{add::PimdirMessageAddOutput, send::PimdirMessageSendOutput},
        performer::{PimdirPerformerChosen, PimdirPerformers},
        queue::{
            cancel::PimdirQueueCancelOutput, list::PimdirQueueListOutput,
            show::PimdirQueueShowOutput,
        },
        search::{PimdirSearchOutput, PimdirSearchThreadsOutput},
        status::PimdirStatusOutput,
        tag::PimdirTagOutput,
        thread::PimdirThreadOutput,
    },
    schema::{CandidatesOrChoice, HitsOrThreads},
};

/// Registers the schemas of the `pimdir` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<PimdirQueueListOutput>("himalaya-pimdir-queue-list");
    registry.insert::<PimdirQueueCancelOutput>("himalaya-pimdir-queue-cancel");
    registry.insert::<PimdirQueueShowOutput>("himalaya-pimdir-queue-show");
    registry.insert::<PimdirMessageAddOutput>("himalaya-pimdir-message-add");
    registry.insert::<PimdirMessageSendOutput>("himalaya-pimdir-message-send");
    registry.insert::<PimdirFlagListOutput>("himalaya-pimdir-flag-list");
    registry.insert::<PimdirFlagStageOutput>("himalaya-pimdir-flag-add");
    registry.insert::<PimdirFlagStageOutput>("himalaya-pimdir-flag-set");
    registry.insert::<PimdirFlagStageOutput>("himalaya-pimdir-flag-remove");
    registry.insert::<PimdirMailboxCreateOutput>("himalaya-pimdir-mailbox-create");
    registry.insert::<PimdirMailboxRenameOutput>("himalaya-pimdir-mailbox-rename");
    registry.insert::<PimdirMailboxDeleteOutput>("himalaya-pimdir-mailbox-delete");
    registry.insert::<PimdirMailboxListOutput>("himalaya-pimdir-mailbox-list");
    registry.insert::<PimdirAttachmentListOutput>("himalaya-pimdir-attachment-list");
    registry.insert::<PimdirAttachmentListOutput>("himalaya-pimdir-attachment-search");
    registry.insert::<HitsOrThreads<PimdirSearchOutput, PimdirSearchThreadsOutput>>(
        "himalaya-pimdir-search",
    );
    registry.insert::<CandidatesOrChoice<PimdirPerformers, PimdirPerformerChosen>>(
        "himalaya-pimdir-performer",
    );
    registry.insert::<PimdirCountOutput>("himalaya-pimdir-count");
    registry.insert::<PimdirThreadOutput>("himalaya-pimdir-thread");
    registry.insert::<PimdirTagOutput>("himalaya-pimdir-tag");
    registry.insert::<PimdirStatusOutput>("himalaya-pimdir-status");
}
