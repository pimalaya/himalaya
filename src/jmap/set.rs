//! # JMAP set receipt
//!
//! What a `jmap` write acting on several objects prints: the objects the
//! server applied the write to, and the item error of each it refused, a
//! set applying in part (RFC 8620 §5.3). A refused object exits 3, the
//! receipt naming what was done beside what was not.

use std::fmt;

use anyhow::Result;
use pimalaya_cli::{printer::Printer, sanitize};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    error::{
        code::ErrorCode,
        item::{ItemError, partial_when, write_item_errors},
    },
    jmap::error::{JmapSetError, item_error},
};

/// The receipt of a JMAP set acting on several objects.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JmapSetReceipt {
    /// The ids of the objects the server applied the write to, in the
    /// order it answered.
    pub ids: Vec<String>,
    /// The item error of each object the server refused, `[]` when none.
    pub errors: Vec<ItemError>,
    /// What the text form says was done, as in `JMAP emails deleted`.
    #[serde(skip)]
    pub done: &'static str,
}

impl JmapSetReceipt {
    /// The receipt of `ids` done, beside the objects the server refused,
    /// a `notFound` coded `not_found`.
    pub fn new<E: JmapSetError>(
        done: &'static str,
        ids: Vec<String>,
        refused: impl IntoIterator<Item = (String, E)>,
        not_found: Option<ErrorCode>,
    ) -> Self {
        let errors = refused
            .into_iter()
            .map(|(id, err)| item_error(&id, &err, not_found))
            .collect();

        Self { ids, errors, done }
    }

    /// Prints the receipt, then ends the command with the partial-outcome
    /// status when the server refused an object.
    pub fn print(self, printer: &mut impl Printer) -> Result<()> {
        let partial = partial_when(&self.errors);
        printer.out(self)?;
        partial
    }
}

impl fmt::Display for JmapSetReceipt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.ids.is_empty() {
            let ids = self.ids.join(", ");
            writeln!(f, "{}: {}", self.done, sanitize::text(&ids))?;
        }

        write_item_errors(f, &self.errors)
    }
}

#[cfg(test)]
mod tests {
    use io_jmap::rfc8621::email::set::JmapEmailSetItemError;
    use pimalaya_cli::{error::PartialOutcome, printer::CapturePrinter};
    use serde_json::json;

    use crate::{error::code::ErrorCode, jmap::set::JmapSetReceipt};

    /// A destroy the server applies in part prints what it destroyed
    /// beside the item error of what it refused, and exits 3.
    #[test]
    fn a_destroy_applied_in_part_names_both_halves() {
        let gone: JmapEmailSetItemError =
            serde_json::from_value(json!({"type": "notFound"})).unwrap();
        let receipt = JmapSetReceipt::new(
            "JMAP emails successfully deleted",
            vec![String::from("E1"), String::from("E2")],
            [(String::from("Egone"), gone)],
            Some(ErrorCode::MessageNotFound),
        );
        let mut printer = CapturePrinter::default();

        let err = receipt.print(&mut printer).unwrap_err();
        assert!(err.downcast_ref::<PartialOutcome>().is_some(), "{err}");
        let output = printer.into_single().unwrap();
        assert_eq!(output["ids"], json!(["E1", "E2"]));
        assert_eq!(output["errors"][0]["id"], "Egone");
        assert_eq!(output["errors"][0]["code"], "message-not-found");
    }

    /// An id is the server's: it cannot drive the terminal.
    #[test]
    fn an_id_prints_defused() {
        let receipt = JmapSetReceipt {
            ids: vec!["a\u{1b}[2J".into()],
            errors: Vec::new(),
            done: "Done",
        };
        assert_eq!(receipt.to_string(), "Done: a\u{fffd}[2J\n");
    }
}
