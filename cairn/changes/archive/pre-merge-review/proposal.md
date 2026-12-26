---
cairn: change
id: pre-merge-review
status: landed
created: 2026-12-06
---

# Pre-merge review

## Why

The io-* family is about to be squash-merged from `coroutine-v2` into master and released. A final coherence review (seams, docs, API) found defects in Himalaya and in the libraries it uses, and the owner ruled on 2026-12-06 how the family closes them: errors give each level once, a write that may have landed is never sent again, IMAP and SMTP refuse a credential over cleartext unless opted in, request bodies are never logged. Every library is pushed with its own pre-merge pass done, so Himalaya re-locks on their heads and follows their public changes.

## What

1. Re-lock every family crate on its pushed head (pimalaya-config stays on its `coroutine-v2` pin, ruled to wait), follow the renames (`SmtpClient::message_send`, `MsgraphClient::user_get`, `MboxClientError::MboxCreate`, `GmailSendError::Api` boxed), and raise the MSRV to 1.92, which io-imap's and io-smtp's client macros need.
2. IMAP and SMTP refuse a credential-disclosing mechanism over a cleartext connection unless `imap.allow-cleartext-auth` or `smtp.allow-cleartext-auth` opts in, as `sieve.allow-cleartext-auth` does; wired in the IMAP client, `account check` and both SMTP paths (the `smtp` commands and the send through io-pim). The refusal stays uncoded, as ManageSieve's is.
3. The IMAP host refuses every command after one lost the connection (`ImapClientError::ConnectionLost`), as the SMTP and ManageSieve hosts do; a sent copy losing the storage's IMAP session marks it lost, a send on a lost session fails before sending, and the unified commands drop a client left lost though the command succeeded.
4. Graph's `$batch` and Gmail's batch send a 5xx part again only for a safe method (`GET`, `HEAD`, `OPTIONS`, `TRACE`), a throttled part whatever its method, keyed on each sub-request's method.
5. JMAP fills `downloadUrl` and `uploadUrl` through io-jmap's resolvers, and no error prints those URLs; a refused `msgraph` page token is printed through `HttpUrlLog`.
6. The mbox cache saves through a temporary file of its own (random suffix, created exclusively); the mbox rewrite's fallback to the system's temporary directory is kept, its reason written in the spec.
7. Spec sentences the reviews found false: the one-minute connect (per resolved address, the resolver unbounded), the hosts of packaging, `enqueue_with_body`.

## Withdrawn

- Point 2, the cleartext refusal (`imap.allow-cleartext-auth`, `smtp.allow-cleartext-auth`), was withdrawn by the owner the same day, 2026-12-06: a user who writes `imap://` or `smtp://` without STARTTLS chose cleartext, and Himalaya does what the configuration says, as on master. ManageSieve keeps its own refusal and `sieve.allow-cleartext-auth`. See cairn/log/2026-12-06-cleartext-refusal-withdrawn.md.
