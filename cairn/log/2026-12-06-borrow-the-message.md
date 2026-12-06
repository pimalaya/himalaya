---
cairn: log
change: borrow-the-message
landed: 2026-12-06
---

# Borrow the message

A send lends its message from `apply` down to the backends. `EmailClient::send_message` and `send_and_file_over_imap` (src/unified/client.rs), `PimHost::send_message` and `PimHost::send_and_file` (src/pim.rs) take `raw: &[u8]`, and `submission` builds io-pim's params around that borrow, as io-pim's change of the same id makes them. The two clones Himalaya made are gone: `apply` lends its bytes to the send and gives them to the save after (src/unified/message/handler.rs), and the send and file reads the bytes it was lent for the UID lookup.

With io-pim and io-imap borrowing too, `message send --save` over SMTP with an IMAP store holds two copies of the message while its copy is appended, Himalaya's and the IMAP encoder's, where `coroutine-v2` held five (six while the command was being encoded). That is what master holds.

## What landed

- The Gmail and Graph adapters' `send_message` take `&[u8]`: they only read the message, to encode it in a body of their own. The Graph path moved its message in before, so a copy there would have been a regression.
- The JMAP and pimdir adapters keep `send_message(raw: Vec<u8>)`, and the shared `send_message` copies the bytes for them: one copy, as the clone in `apply` made before. JMAP needs bytes of its own, its upload being the body of an HTTP request the host is handed whole.

## Capabilities moved

- backends: "A send lends its message" added.

## Verified

Clippy with warnings denied over the fourteen feature sets of the CI, the suite with the default features and the one without SMTP, each against the lane's copies of io-pim, io-imap and io-smtp. No test was added here: every send function ends in a real backend, so nothing in this repository shows the bytes a backend is handed. io-pim pins the layer in between (tests/send.rs, `a_send_hands_each_backend_the_bytes_of_the_caller`) and io-imap the peak of the APPEND (tests/append_peak.rs).

## Left open

- The re-lock on io-pim, io-imap and io-smtp, once their changes are pushed: until then the tree builds only with path overrides to those three.
- The pimdir adapter only reads the message and could borrow it (twelve test call sites, and src/pimdir/message/send.rs cloning for it).
- No CHANGELOG entry: against the last release nothing changes for a user.
