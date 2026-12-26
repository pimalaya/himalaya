//! # SMTP JSON Schemas
//!
//! The schemas of the `smtp` commands' `--json` outputs, registered under
//! their invocation keys (see `crate::schema`).

use pimalaya_cli::clap::commands::json_schema::JsonSchemaRegistry;

use crate::smtp::{raw::SmtpRawOutput, send::SmtpSendOutcome};

/// Registers the schemas of the `smtp` commands.
pub fn schemas(registry: &mut JsonSchemaRegistry) {
    registry.insert::<SmtpSendOutcome>("himalaya-smtp-send");
    registry.insert::<SmtpRawOutput>("himalaya-smtp-raw");
}
