//! # IMAP JSON Schemas
//!
//! The schemas of the `imap` commands' `--json` outputs, registered under
//! their invocation keys (see `crate::schema`), each but `imap raw`
//! as an [`ImapOutput`].

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;

use crate::imap::{
    envelope::{search::ImapSearchOutput, sort::ImapSortOutput, thread::ImapThreadOutput},
    fetch::ImapFetchOutput,
    flag::list::ImapFlagListOutput,
    id::ImapIdOutput,
    mailbox::{
        expunge::ImapMailboxExpungeOutput, list::ImapMailboxListOutput,
        select::ImapMailboxSelectOutput, status::ImapMailboxStatusOutput,
    },
    message::{copy::ImapMessageCopyOutput, save::ImapMessageAppendOutput},
    output::{ImapDoneOutput, ImapMailboxOutput, ImapOutput},
    raw::{ImapRawEvent, ImapRawOutput},
};

/// Registers the schemas of the `imap` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<ImapOutput<ImapIdOutput>>("himalaya-imap-id");
    registry.insert::<ImapOutput<ImapMailboxStatusOutput>>("himalaya-imap-status");
    registry.insert::<ImapOutput<ImapMailboxListOutput>>("himalaya-imap-list");
    registry.insert::<ImapOutput<ImapSearchOutput>>("himalaya-imap-search");
    registry.insert::<ImapOutput<ImapSortOutput>>("himalaya-imap-sort");
    registry.insert::<ImapOutput<ImapThreadOutput>>("himalaya-imap-thread");
    registry.insert::<ImapOutput<ImapFlagListOutput<'static>>>("himalaya-imap-flag");
    registry.insert::<ImapOutput<ImapFetchOutput>>("himalaya-imap-fetch");
    registry.insert::<ImapOutput<ImapMailboxSelectOutput>>("himalaya-imap-select");

    for key in [
        "himalaya-imap-create",
        "himalaya-imap-delete",
        "himalaya-imap-rename",
        "himalaya-imap-subscribe",
        "himalaya-imap-unsubscribe",
    ] {
        registry.insert::<ImapOutput<ImapMailboxOutput>>(key);
    }

    registry.insert::<ImapOutput<ImapDoneOutput>>("himalaya-imap-close");
    registry.insert::<ImapOutput<ImapDoneOutput>>("himalaya-imap-unselect");
    registry.insert::<ImapOutput<ImapMailboxExpungeOutput>>("himalaya-imap-expunge");
    registry.insert::<ImapOutput<ImapFetchOutput>>("himalaya-imap-store");
    registry.insert::<ImapOutput<ImapMessageAppendOutput>>("himalaya-imap-append");
    registry.insert::<ImapOutput<ImapMessageCopyOutput>>("himalaya-imap-copy");
    registry.insert::<ImapOutput<ImapMessageCopyOutput>>("himalaya-imap-move");
    registry.insert::<ImapRawOutput>("himalaya-imap-raw");
    registry.insert_events::<ImapRawEvent>("himalaya-imap-raw");
}
