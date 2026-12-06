---
cairn: change
id: follows-the-audit-fixes
status: landed
created: 2026-12-06
---

# Follows the audit fixes

## Why

The `coroutine-v2` audit of 2026-12-06 was fixed in six libraries, each pushed on its `coroutine-v2` branch: io-free (d7b276a), pimalaya-stream (aeb0910), io-mbox (5aa1cca), io-oauth (8c407f4), io-jmap (50b2005) and io-imap (927947e). Himalaya pins them by git, implements their client traits on hosts of its own, and still carries what three of the fixes replace: a JMAP context owning its session where io-jmap now shares it, hand-written lists of io-mbox's nested errors where io-mbox now answers the question, and one-byte read buffers given to pumps that never read.

pimalaya-stream's fix is the one a user sees. Its `NetHost` failed a socket operation a signal interrupted, and took a socket answering not ready before its deadline for a timeout, where the `Stream` of the released Himalaya ran both again. The specification wrote that failure down as a rule (*Network deadlines*, "the transport SHALL retry no call the system interrupts"), which is no longer what the transport does.

## What

1. Re-lock those six packages on their pushed heads, nothing else in Cargo.lock moving.
2. Follow io-jmap (the build breaks without it): `JmapContext::session` holds an `Arc<JmapSession>`, `session()` returns `Option<&Arc<JmapSession>>` and `set_session` takes the `Arc`. The session is never copied.
3. Follow io-mbox: `mbox_error` asks `MboxClientError::mbox_replaced()` and `mbox_changing()`, and the two hand-written lists of nested error paths go, each nesting they named checked against the new methods first. The `store-busy` answers do not change.
4. Follow io-free: the pump of the HTTP host (over io-http's `Http`) and of the Maildir host (over io-free's `Fs`) run over `ReadBufferNone`, neither vocabulary holding a read request.
5. Specify what the transport now does with an interrupted call and a socket not ready before its deadline.

Nothing to follow for io-imap, io-oauth and pimalaya-stream beyond the re-lock: no API of theirs that Himalaya uses changed.

## Out of scope

- The pump of the mbox host (src/mbox/host.rs) runs over a 16-byte `ReadBuffer` its vocabulary never reads either. It is not one of the two sites the audit named, so it stays.
- No CHANGELOG entry: the released Himalaya (3.0.0, on pimalaya-stream 0.4.1's `Stream`) already ran an interrupted or early not-ready socket operation again, so against the last release nothing changes for a user. The failure only ever lived on `coroutine-v2`.
