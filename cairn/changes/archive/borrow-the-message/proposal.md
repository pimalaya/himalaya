---
cairn: change
id: borrow-the-message
status: landed
created: 2026-12-06
---

# Borrow the message

## Why

`message send --save` over SMTP with an IMAP store held about five copies of the message on `coroutine-v2` (a 25 MB mail held about 125 MB), against two on master. Counted by reading the path: the bytes `apply` is given (src/unified/message/handler.rs), a clone for `send_message` since the save may need them after, a clone in `send_and_file_over_imap` since the UID lookup reads them after (src/unified/client.rs), a clone in io-pim's `pim_mail_send`, a clone in io-imap's backend, and the copy the IMAP encoder makes, the last clone freed once the command is encoded.

The cause is one habit stacked four times: a function taking `raw: Vec<u8>` although it only reads it, so its caller clones to keep its own. Nothing on the path changes the message but SMTP removing the `Bcc` field from what it transmits, which io-smtp does on a copy made on need.

## Owner ruling, 2026-12-06

Accepted on a prototype over the four repositories (io-pim, io-imap, io-smtp, Himalaya), every local suite green: borrow, since nothing on the path mutates or owns the bytes.

## What

1. `EmailClient::send_message`, `EmailClient::send_and_file_over_imap`, `PimHost::send_message` and `PimHost::send_and_file` take `raw: &[u8]`; `submission` builds io-pim's params around that borrow (`PimMailSendParams<'_>`, io-pim's change of the same id).
2. `apply` lends its bytes to the send and gives them to the save after, cloning nothing.
3. The Gmail and Graph adapters' `send_message` take `&[u8]`: they only read the message, to encode it in a body of their own. Without it the Graph path, which moved its message in, would have gained a copy.
4. JMAP and pimdir keep `send_message(raw: Vec<u8>)`, the shared `send_message` copying the bytes for them, one copy as before. JMAP needs it: its upload is the body of an HTTP request the host is handed whole.

## Left out

- The pimdir adapter only reads the message and could borrow too: its `send_message` has twelve test call sites and one more caller (src/pimdir/message/send.rs, which clones). Not in the prototype the owner accepted.
- `add_message` keeps `raw: Vec<u8>` on every backend: its callers give the bytes away.
- No CHANGELOG entry: against the last release nothing changes for a user, master holding two copies as this change does.
- No test: every send function ends in a real backend, so no seam shows the bytes a backend is handed. io-pim pins the layer between them (tests/send.rs, `a_send_hands_each_backend_the_bytes_of_the_caller`) and io-imap the peak of the APPEND (tests/append_peak.rs).
