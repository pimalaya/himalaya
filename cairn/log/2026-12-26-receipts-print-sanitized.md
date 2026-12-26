---
cairn: log
change: receipts-print-sanitized
landed: 2026-12-26
---

# Receipts print sanitized

The audit before the merge printed every output type with hostile strings: the body of `jmap email parse` and the ids of the write receipts were the ones reaching the terminal as they came.

Capabilities touched: commands.
