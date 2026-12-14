---
cairn: delta
change: message-read-mdn-headers
---

# Delta

## MODIFIED Requirements

### Requirement: A read message is a designed view
`headers` SHALL also carry `dispositionNotificationTo` as a list of `{name, email}` from its first matching field (groups flattened, an entry without a valid email dropped, `name` decoded or `null`) and `returnPath` as the first `Return-Path` header's single bare email address without angle brackets (`null` when absent, the null reverse-path `<>`, display-named, grouped, malformed, or multi-valued). The text output SHALL show the minimal header block (`Date`, `From`, `To`, `Cc` and `Subject`).

### Requirement: The read view lists unreadable address entries
`headers.invalid` SHALL also carry `dispositionNotificationTo`, listing the entries of the first `Disposition-Notification-To` field that are not readable as an address, as decoded text in header order, empty when none.
