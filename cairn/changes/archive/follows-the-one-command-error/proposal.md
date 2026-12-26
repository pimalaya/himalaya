---
cairn: change
id: follows-the-one-command-error
status: landed
created: 2026-12-07
---

# Follows the one command error

## Why

The owner's ruling of 2026-12-06, one error type per protocol for the commands with no failure of their own, landed in the three protocol libraries on 2026-12-07, each pushed on its `coroutine-v2` branch:

- io-managesieve (d7ec47e): `send::ManagesieveCommandError { command, failure }` replaces eleven enums, and `ManagesieveClientError::Command` their eleven variants. `ManagesieveScriptGetError` is `Command` or `MissingScript`.
- io-smtp (50259a5): `send::SmtpCommandError` replaces six enums, and `SmtpClientError::Command` their six variants. `SmtpMessageSendError::MailFrom` and `RcptTo { error }` hold it, the forward path of `RcptTo` boxed.
- io-imap (5ff6ae9): `send::ImapCommandError` replaces twenty-three enums, and `ImapClientError::Command` their twenty-three variants. Fourteen errors hold it in a `Command` variant, and a NO or a BAD holds its status boxed.

Himalaya pins the three by git and names types that are gone in eleven files of src/: it does not build on those heads. Four of its places told commands apart by the type or the variant naming them, which the common type no longer does.

## What

1. Re-lock the three packages on their pushed heads, Cargo.lock moving by their three `source` lines.
2. Follow the types in src/, its tests included.
3. Keep every answer: the result, message, exit code and JSON of a failed command are those of before. The four places:
   - `sieve::outcome::refusal_of` listed nine commands, leaving out LOGOUT, NOOP and UNAUTHENTICATE. It reads `ManagesieveClientError::Command` whatever its command, and the `Command` of GETSCRIPT.
   - `imap::outcome::refusal_of` listed twenty-one commands, leaving out NOOP, ENABLE, EXAMINE, CHECK and UID EXPUNGE. It reads `ImapClientError::Command` whatever its command, and the `Command` of SORT, THREAD and FETCH, never the SEARCH or the FETCH step of a sort done on the client.
   - `EmailClient::send_and_file_over_imap` downcast the backend error of an unfiled copy to the error of the APPEND, to explain a missing mailbox. It keeps telling the APPEND from any other command.
   - `PimHost::send_and_file` downcast the same error to tell a copy that lost the connection of the storage's session.
4. Pin those answers first, on the code before the change.

## Out of scope

- No CHANGELOG entry: no command prints or fails differently.
- No requirement of cairn/spec/ names a type that went, so the delta is empty.
- Whether a NO to the SEARCH or the FETCH of a sort done on the client should print as a refusal. Today it is the failure object, exit 1, and it stays so.
