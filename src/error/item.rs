//! # Item errors
//!
//! The failure of one item a command listing or acting on several could
//! not serve, typed by the same codes and printed in its `errors`.

use crate::error::code::ErrorCode;

/// The error of one item a command could not list or act on.
pub type ItemError = pimalaya_cli::error::ItemError<ErrorCode>;

/// The item error of the message `id` the mailbox does not hold.
#[cfg(any(feature = "mbox", feature = "pimdir"))]
pub fn missing_message(id: &str) -> ItemError {
    ItemError {
        id: Some(id.to_owned()),
        code: Some(ErrorCode::MessageNotFound),
        error: String::from("Message not found in the mailbox"),
        sources: Vec::new(),
    }
}

/// Ends a command that printed its result: exit 3 when an item failed.
pub fn partial_when(errors: &[ItemError]) -> anyhow::Result<()> {
    match errors.is_empty() {
        true => Ok(()),
        false => Err(pimalaya_cli::error::PartialOutcome::default().into()),
    }
}

/// Writes the item errors after a command's output, one blank line and one
/// aligned `Error:` line each, nothing when there are none.
pub fn write_item_errors(
    f: &mut std::fmt::Formatter<'_>,
    errors: &[ItemError],
) -> std::fmt::Result {
    let mut lines = pimalaya_cli::error::ItemErrors::default();

    for error in errors {
        lines.push(error);
    }

    lines.write_after(f)
}
