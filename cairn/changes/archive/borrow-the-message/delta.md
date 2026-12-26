---
cairn: delta
change: borrow-the-message
---

## ADDED Requirements

### Requirement: A send lends its message
A send SHALL hold the message once on Himalaya's side: the shared `send_message`, the SMTP host (`PimHost::send_message`, `PimHost::send_and_file`) and the send and file on an IMAP session SHALL borrow its bytes (`&[u8]`), io-pim's params borrowing them in turn, and the caller SHALL give the same bytes to the save that follows, cloning none. The Gmail and Graph adapters SHALL read the message where it is, encoding it in a body of their own. The JMAP and pimdir adapters SHALL be handed a copy, JMAP's upload being the body of an HTTP request its host is handed whole.

#### Scenario: A send with its copy over SMTP and IMAP
- GIVEN an IMAP store, an `smtp` block and a message to send and save
- WHEN `message send --save` runs
- THEN the message is held twice at most: by Himalaya throughout, by io-smtp during the SMTP transaction when it carries a `Bcc` field, then by the IMAP encoder while the copy is appended

## MODIFIED Requirements

## REMOVED Requirements
