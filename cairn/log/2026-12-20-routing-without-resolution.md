---
cairn: log
change: routing-without-resolution
landed: 2026-12-20
---

# Routing without resolution

The owner ruled on 2026-12-20 that a command v3 refused because its storage transport did not serve it may run on the next backend serving it, that the text of a `capability-missing` message may change, and that JSON keys, error codes and exit codes may not. `Resolution`, v3's routing kept beside io-pim's, is gone: every unified command is checked against io-pim's `PimBackends` routing of the account, the first backend of its ordered backends serving the capability, `--backend` filtering which blocks become backends.

- Checks: a capability no backend serves still fails before anything connects, under `capability-missing` (`search-unsupported` for a query option, `backend-not-built` as before). Each argument (a flag, a query clause or sort key, `--save`, `--send`, `--seen`, `--no-save`) is checked against the backend the routing picks for its command's capability: the flag write, `envelope.search`, `submit` for a copy filed on send, the deletion for `message.trash`. A refusal no backend answers names the storage backend and its detail, as v3 did, or no backend for a send.
- Roles: the sent copy Graph files itself, the pimdir queued receipts, `message delete`'s trash refusal, the backend of `attachment list` and `attachment download`, `vacation`, the MCP tool list and `envelope_search` description, and `account capability` read the backend the routing picks.
- Output: the storage backend comes first, so every command v3 served runs on the same backend with the same output. `account capability` names the backend serving each capability, where v3 named the storage at level `none` (on a Maildir and JMAP account, `submit` now names `jmap`, where it was `null`).
- Spec: commands.md (the resolved transport, the registry, the refusal before connecting, the verbs exchanging ids, the account feature, routing changing no served verb, `account capability`), backends.md (the ordered backends, the opt-out), mcp.md (the tool list, the search description, the `--no-save` gate).
