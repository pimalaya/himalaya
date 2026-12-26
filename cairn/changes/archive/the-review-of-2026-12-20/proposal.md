---
cairn: change
id: the-review-of-2026-12-20
status: landed
created: 2026-12-20
---

# The owner's review of 2026-12-20

The owner read Himalaya after the move to io-pim's endpoints and found the code better but still carrying modules out of place, glue no longer needed and two outputs that say too little. Every point below was discussed and ruled on 2026-12-20; this change carries them out.

## Outputs

- `account check` prints pimalaya-cli's `AccountCheckEvent` (`backend-checked`) as soon as each backend is checked, then the result, whose text becomes a count and the failed backends (Ortie's model, now shared in pimalaya-cli). The JSON result is unchanged.
- `account capability` names `backends`, a list, in place of `backend`: `submit.copy` over SMTP names the sender then the backend filing the copy (`smtp+imap`).
- The notes of the capability tables (the `detail` column) come from each binding's `CAPABILITIES`; they are cut to 50 characters at most, naming no application and no RFC (io-pim's spec gains the rule, every binding follows).
- The MCP server's `INSTRUCTIONS` shrink to what the tools' own descriptions do not say.

## Secrets

One memo for every secret of a run: the proxy passwords, resolved today into pimalaya-config's `SecretResolver` before the App exists (src/secret.rs), go through io-pim's `pim_secret_resolve` and the session's `PimMemo` like the account secrets. `SecretResolver` and src/secret.rs leave Himalaya; the memo lives on the `Session` alone and is lent to the unified client and the raw clients alike (`session_memo()` goes).

## The session

`SessionAccount` goes: the `Session` holds the configuration paths, the account name and `--backend` itself, and loads the account once, the first time a command needs it, where every raw client and the unified client reloaded the TOML. `SessionAccount::run` and its two closures give way to a kept slot, `Kept<C>`, opened on demand and emptied when a command fails, so a raw namespace's dispatch reads open, execute, settle, with no `RefCell`.

## Layout

- src/utils/: crlf.rs, listing.rs, output.rs, id.rs (the write receipts), and url.rs (the `parse_server` of src/server.rs).
- src/raw/: command.rs (src/raw.rs) and json.rs (src/raw_json.rs).
- src/error/: the module split by role (the code enum, the report and its readers, the item errors, pim.rs, and refusal.rs from src/refusal.rs); the error codes stay as they are.
- src/account.rs takes `Account` from src/account/context.rs; src/config/account.rs takes `AccountConfig` from src/config.rs.
- src/backends.rs goes: `PimBackends<Backend>` is written where it is used.
- src/sasl.rs goes: `pim_sasl` becomes a method of `SaslConfig` in src/config/sasl.rs.
- src/base64.rs goes: `decode_strict` is base64-codec's `Base64Codec::decode_strict_vec`, the encoding its `encode_vec`.
- src/net.rs becomes src/config/net.rs, and app.rs mounts `io_net_std` directly, without the `pub use io_net_std as net` re-export.
- src/schema.rs (once src/json_schema.rs) keeps the assembly: each namespace registers the schemas of its own commands.
- The `cfg` gates use build.rs's aliases: `raw_client` for the raw clients, `bindings` for `any(backend, feature = "smtp", feature = "sieve")`, and a new `unified` alias for the 95 `any(backend, feature = "smtp")`.

## Out of scope

The error codes (kept as they are), the other applications sharing pimalaya-cli (they follow when they move to its next release).
