//! # JSON Schema registry
//!
//! Maps a CLI-invocation key, the command path joined with hyphens and
//! prefixed `himalaya-`, to the JSON Schema of that command's `--json`
//! payload. [`JsonSchemaCommand`] writes one file per entry.
//!
//! Each namespace registers the schemas of its own commands (its `schema`
//! module), gated behind the same cargo features as its command modules,
//! so the registry stays coherent under any feature combination.
//!
//! The unions of two outputs the namespaces print live here.
//!
//! [`JsonSchemaCommand`]: pimalaya_cli::clap::commands::json_schema::JsonSchemaCommand

#[cfg(unified)]
use pimalaya_cli::output::Bytes;
#[cfg(any(feature = "gmail", feature = "msgraph"))]
use pimalaya_cli::output::SavedOutput;
use pimalaya_cli::{clap::commands::json_schema::JsonSchemaRegistry, error::ErrorReport};
use schemars::JsonSchema;

use crate::error::code::ErrorCode;

/// Builds the command-to-schema registry consumed by `json-schema <DIR>`.
///
/// Each value describes what the command prints; `himalaya-error` is the
/// failure object, `himalaya-item-error` one item of a result's `errors`.
/// A command printing one of two types gets an enum naming both.
pub fn registry() -> JsonSchemaRegistry {
    let mut registry = JsonSchemaRegistry::new("himalaya", env!("CARGO_PKG_VERSION"));

    #[cfg(unified)]
    crate::unified::schema::schemas(&mut registry);
    crate::account::schema::schemas(&mut registry);
    #[cfg(feature = "imap")]
    crate::imap::schema::schemas(&mut registry);
    #[cfg(feature = "jmap")]
    crate::jmap::schema::schemas(&mut registry);
    #[cfg(feature = "gmail")]
    crate::gmail::schema::schemas(&mut registry);
    #[cfg(feature = "msgraph")]
    crate::msgraph::schema::schemas(&mut registry);
    #[cfg(feature = "maildir")]
    crate::maildir::schema::schemas(&mut registry);
    #[cfg(feature = "mbox")]
    crate::mbox::schema::schemas(&mut registry);
    #[cfg(feature = "pimdir")]
    crate::pimdir::schema::schemas(&mut registry);
    #[cfg(feature = "smtp")]
    crate::smtp::schema::schemas(&mut registry);
    #[cfg(feature = "sieve")]
    crate::sieve::schema::schemas(&mut registry);

    registry.insert::<ErrorReport<ErrorCode>>("himalaya-error");
    #[cfg(unified)]
    registry.insert::<crate::error::item::ItemError>("himalaya-item-error");

    registry
}

/// What a reading command prints: the item, or the message bytes.
#[cfg(unified)]
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum ViewOrRaw<V> {
    /// The item, as the command reads it.
    View(V),
    /// Under `--raw` (`--format raw` on Gmail), the RFC 5322 message.
    Raw(Bytes),
}

/// What a composer prints under `--json`: the template, or the receipt
/// of what it did with the message.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum TemplateOrRoute<T, R> {
    /// Neither saving nor sending, the template to lay the message out.
    Template(T),
    /// Saving or sending, the receipt.
    Route(R),
}

/// What a protocol attachment read prints: the bytes, or the file they
/// were saved to.
#[cfg(any(feature = "gmail", feature = "msgraph"))]
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum BytesOrSaved {
    /// Without `--output`, the bytes.
    Bytes(Bytes),
    /// Under `--output`, the file written.
    Saved(SavedOutput),
}

/// What `pimdir search` prints: the matching messages, or their threads.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum HitsOrThreads<H, T> {
    /// The matching messages.
    Hits(H),
    /// Under `--threads`, the threads holding them.
    Threads(T),
}

/// What `pimdir performer` prints: the candidates, or the choice.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum CandidatesOrChoice<C, S> {
    /// Without a source nor `--clear`, the sources able to perform the
    /// intent.
    Candidates(C),
    /// With a source or `--clear`, the choice as recorded.
    Choice(S),
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use serde_json::Value;

    use crate::{cli::Cli, schema::registry};

    /// The commands printing nothing a schema describes: REPL and MCP speak
    /// their own protocols, a bare `himalaya` shows the help.
    const SILENT: &[&str] = &["himalaya", "himalaya-repl", "himalaya-mcp"];

    #[test]
    fn every_payload_is_an_object() {
        assert_eq!(registry().non_object_roots(), Vec::<String>::new());
    }

    #[test]
    fn every_command_is_described() {
        let problems = registry().check(&Cli::command(), SILENT);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// Every description a schema carries, its `$defs` included, with the
    /// path it sits at.
    fn descriptions(path: String, value: &Value, found: &mut Vec<(String, String)>) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    match (key.as_str(), value) {
                        ("description", Value::String(text)) => {
                            found.push((path.clone(), text.clone()))
                        }
                        _ => descriptions(format!("{path}/{key}"), value, found),
                    }
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    descriptions(format!("{path}/{i}"), item, found);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn no_description_carries_a_doc_link() {
        let mut found = Vec::new();
        for (key, schema) in &registry().schemas {
            descriptions(key.clone(), schema, &mut found);
        }

        let links: Vec<String> = found
            .into_iter()
            .filter(|(_, text)| text.contains("[`") || text.contains("`]"))
            .map(|(path, text)| format!("{path}: {text}"))
            .collect();
        assert!(links.is_empty(), "{}", links.join("\n"));
    }

    #[cfg(unified)]
    #[test]
    fn a_result_carrying_errors_requires_them() {
        let registry = registry();

        for key in [
            "himalaya-envelope-list",
            "himalaya-envelope-search",
            "himalaya-mailbox-list",
            "himalaya-flag-add",
            "himalaya-flag-set",
            "himalaya-flag-remove",
            "himalaya-message-copy",
            "himalaya-message-move",
            "himalaya-message-delete",
            "himalaya-message-add",
            "himalaya-message-send",
        ] {
            let schema = &registry.schemas[key];
            let required = schema["required"].as_array().unwrap();
            assert!(required.iter().any(|k| k == "errors"), "{key}: {schema}");
        }

        let item = &registry.schemas["himalaya-item-error"];
        for key in ["id", "code", "error", "sources"] {
            let required = item["required"].as_array().unwrap();
            assert!(required.iter().any(|k| k == key), "{key}: {item}");
        }
        assert!(item.to_string().contains("message-unreadable"), "{item}");
    }
}
