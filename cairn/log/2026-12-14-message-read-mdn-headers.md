---
cairn: log
change: message-read-mdn-headers
landed: 2026-12-14
---

# Expose `Disposition-Notification-To` and `Return-Path` in `message read --json`

`message read --json` and `message parse --json` now expose `dispositionNotificationTo` and `returnPath` under `headers`, and unreadable `Disposition-Notification-To` entries under `headers.invalid.dispositionNotificationTo`, allowing MDN (RFC 8098) and bounce-suppression clients to read them from the designed JSON view without falling back to `--raw`.

## What landed

- src/unified/message/read.rs: `MessageHeaders::disposition_notification_to` (`Vec<Address>`, serialized as `dispositionNotificationTo`, first-field semantics), `MessageHeaders::return_path` (`Option<String>`, serialized as `returnPath`, dedicated single-path parser `return_path()` extracting a bare valid email from the first `Return-Path` field and returning `null` for absent/`<>`/display-named/grouped/malformed/multi-valued), and `InvalidAddresses::disposition_notification_to` (`Vec<String>`, serialized as `dispositionNotificationTo`).
- Unit tests in src/unified/message/read.rs and integration tests in tests/message_parse.rs and tests/json_schema.rs covering single/named/encoded/multiple/grouped/repeated/malformed/empty/absent `Disposition-Notification-To`, `<bounce@example.com>` / bare / commented / routed / folded / duplicate / `<>` / display-named / grouped / trailing-separator / malformed / multi-valued / empty / absent `Return-Path`, JSON shape/names/schemas, and byte-identical plain-text output.
- CHANGELOG.md: added under Unreleased.

## Capabilities moved

- [commands](../spec/commands.md): *A read message is a designed view* and *The read view lists unreadable address entries* now include `dispositionNotificationTo` and `returnPath`.
