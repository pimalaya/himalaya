//! # Account JSON Schemas
//!
//! The schemas of the `account` commands' `--json` outputs, registered
//! under their invocation keys (see `crate::schema`).

use pimalaya_cli::{
    account::{AccountCheckEvent, AccountCheckOutput, AccountListOutput},
    capability::AccountCapabilityOutput,
    clap::commands::json_schema::JsonSchemaRegistry,
};

use crate::error::code::ErrorCode;

/// Registers the schemas of the `account` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<AccountListOutput>("himalaya-account-list");
    registry.insert::<AccountCheckOutput<ErrorCode>>("himalaya-account-check");
    registry.insert_events::<AccountCheckEvent<ErrorCode>>("himalaya-account-check");
    registry.insert::<AccountCapabilityOutput>("himalaya-account-capability");
}
