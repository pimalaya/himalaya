//! # ManageSieve JSON Schemas
//!
//! The schemas of the `sieve` commands' `--json` outputs, registered under
//! their invocation keys (see `crate::schema`), each but `sieve raw`
//! as a [`SieveOutput`].

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;

use crate::{
    sieve::{
        capability::SieveCapabilityOutput,
        check,
        deactivate::SieveDeactivateOutput,
        get,
        list::SieveListOutput,
        output::SieveOutput,
        raw::{SieveRawEvent, SieveRawOutput},
    },
    utils::id::IdReceipt,
};

/// Registers the schemas of the `sieve` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<SieveOutput<SieveCapabilityOutput>>("himalaya-sieve-capability");
    registry.insert::<SieveOutput<SieveListOutput>>("himalaya-sieve-list");
    registry.insert::<SieveOutput<get::SieveScriptOutput>>("himalaya-sieve-get");
    registry.insert::<SieveOutput<IdReceipt>>("himalaya-sieve-activate");
    registry.insert::<SieveOutput<IdReceipt>>("himalaya-sieve-delete");
    registry.insert::<SieveOutput<IdReceipt>>("himalaya-sieve-rename");
    registry.insert::<SieveOutput<SieveDeactivateOutput>>("himalaya-sieve-deactivate");
    registry.insert::<SieveOutput<check::SieveScriptOutput>>("himalaya-sieve-check");
    registry.insert::<SieveOutput<check::SieveScriptOutput>>("himalaya-sieve-put");
    registry.insert::<SieveRawOutput>("himalaya-sieve-raw");
    registry.insert_events::<SieveRawEvent>("himalaya-sieve-raw");
}
