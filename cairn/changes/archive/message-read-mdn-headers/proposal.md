---
cairn: change
id: message-read-mdn-headers
status: landed
created: 2026-12-14
---

# Expose Disposition-Notification-To and Return-Path in `message read --json`

## Why

Clients handling Message Disposition Notifications (RFC 8098) and bounce / auto-reply suppression need `Disposition-Notification-To` and `Return-Path` from `message read --json` (and `message parse --json`) without fetching and re-parsing `--raw`.

## What

- `headers.dispositionNotificationTo`: list of `{name, email}` parsed from the first `Disposition-Notification-To` header using the same mailbox list parser as `from`, `to`, `cc`, `bcc`, `replyTo` and `sender` (groups flattened as a tolerant extension; empty when absent or holding no valid address).
- `headers.invalid.dispositionNotificationTo`: unreadable entries dropped from the first `Disposition-Notification-To` header, in header order.
- `headers.returnPath`: single bare email address from the first `Return-Path` header (`<addr>`, obsolete `<@route:addr>`, or bare `addr` as a tolerant extension), returning `null` when absent, empty, the null reverse-path `<>`, display-named, grouped, malformed, or multi-valued.
- Plain-text rendering of `message read` and `message parse` stays unchanged.
