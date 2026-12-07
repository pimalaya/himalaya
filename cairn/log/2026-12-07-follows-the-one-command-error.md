---
cairn: log
change: follows-the-one-command-error
landed: 2026-12-07
---

# Follows the one command error

Himalaya re-locked on the three protocol libraries that replaced the error enums of their commands with no failure of their own by one type per protocol (io-managesieve d7ec47e, io-smtp 50259a5, io-imap 5ff6ae9, locked at its head b33fb14, which adds a bump of that crate's own lock only), and followed the types in the eleven files of src/ naming one that went. Cargo.lock moved by those three `source` lines, nothing else. No command prints or fails differently.

## What landed

- `sieve::outcome::refusal_of` reads the rejection of `ManagesieveClientError::Command` whatever its command, and of the `Command` of GETSCRIPT, where a table listed nine commands. The table left out LOGOUT, NOOP and UNAUTHENTICATE, which the one arm takes in. Nothing changes by it: the function is reached through `SieveCommand::execute` alone, with the result of one subcommand, and no subcommand runs one of the three, `sieve raw` failing with an error of its own. No label is matched.
- `imap::outcome::refusal_of` reads the NO or the BAD of `ImapClientError::Command` whatever its command, and of the `Command` of SORT, THREAD and FETCH, where a table listed twenty-one commands. The table left out NOOP, ENABLE, EXAMINE, CHECK and UID EXPUNGE, which the one arm takes in, and nothing changes for the same reason: none of the twenty-one subcommands printing through it runs one of the five, the keep-alive NOOP and the UID EXPUNGE being the unified backend's. The SEARCH and the FETCH step of a sort done on the client stay unread, as they were. No label is matched.
- `EmailClient::send_and_file_over_imap` finds the failed APPEND of an unfiled copy by downcasting to `ImapCommandError` and keeping the one labelled `APPEND`, so the failure of another command is never explained as a missing mailbox, which the type alone guaranteed before. io-imap documents the label as made for messages, not for matching. It is matched here as the last resort: the backend of io-imap runs the command, so no caller of Himalaya's knows which it was, and the error holds nothing else naming it.
- `PimHost::send_and_file` downcasts the same error with no label to tell a copy that lost the connection: the answer does not depend on the command, and on the session Himalaya lends, the backend runs the APPEND alone.
- `ImapClient::explain_append` takes the common error. `SmtpSendRefusalOutput::of` and `smtp::backend::recipient_refused` match `SmtpCommandFailure::Rejected` under `MailFrom` and `RcptTo`, the variants still telling the two commands apart.

Before any source moved, the tree stopped on the new heads at 42 errors in the library and 60 with its tests, each a type or a variant that went.

Verified: tests/command_refusals.rs was written first and passed on a copy of 900c7afe, then in the same text after the change. It runs the built binary against a scripted IMAP server and a scripted ManageSieve server on the loopback: 24 pairs of an `imap` command and the command of its exchange answered NO, one BAD, 11 pairs for `sieve` and one BYE, each printing the completion as the result and exiting 3, then three failures staying the failure object, exit 1 (the SEARCH of a sort done on the client answered NO, a BYE closing a SELECT, a GETSCRIPT answered OK without its script). It names no error type. tests/imap_send_copy.rs `a_copy_to_a_missing_mailbox_is_an_item_error_coded` already pinned the explained APPEND, and turns red on a label typed wrong (seen with `APPENDX`, reverted); `unified::client::tests::a_copy_losing_the_connection_leaves_the_session_lost` already pinned the lost session. Nine unit tests named a type that went: five changed their constructor only, four match `command` where they matched a per-command variant, no expected value touched. `cargo fmt --check`; `cargo test --locked --all-features` 944 passed, 25 ignored (938 before, the six pins added; the ignored ones are the live suites, not run, and the pimdir test seeding 50,000 mails); `cargo test --locked --no-default-features --features rustls-ring,maildir` 343 passed; `cargo clippy --locked --all-targets -- -D warnings` clean over the 14 sets of the CI `features` job; `bash cairn/verify.sh` conformant.

## Capabilities moved

None: no requirement of cairn/spec/ names a type that went, and no answer changed.

## Left open

- A NO to the SEARCH or the FETCH step of a sort done on the client is the failure object, exit 1, where commands.md *An IMAP command prints its completion* reads as `{status, text}` and exit 3 for any NO the server answers. It was so before this change, which pins the SEARCH case without ruling on it.
- `cargo deny --offline --locked check` fails on RUSTSEC-2026-0649 (serde_json 1.0.154), on the lock of before as on this one: the re-lock was held to the three libraries.
- No CHANGELOG entry: against 3.0.0 and against `[Unreleased]` no command prints or fails differently.
