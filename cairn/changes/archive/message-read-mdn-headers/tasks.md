---
cairn: tasks
change: message-read-mdn-headers
---

# Tasks

- [x] Add `disposition_notification_to` (`Vec<Address>`) and `return_path` (`Option<String>`) to `MessageHeaders`, and `disposition_notification_to` (`Vec<String>`) to `InvalidAddresses` in `src/unified/message/read.rs`.
- [x] Add unit and integration tests covering `Disposition-Notification-To` (single, named, encoded, multiple, grouped, malformed, empty, absent), `Return-Path` (`<addr>`, `<>`, bare, folded, empty, absent), JSON field names, and unchanged plain-text output.
- [x] Fold into `cairn/spec/commands.md`, write log entry, and update `CHANGELOG.md`.
