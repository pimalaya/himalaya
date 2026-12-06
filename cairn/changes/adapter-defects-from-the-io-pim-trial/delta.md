---
cairn: delta
change: adapter-defects-from-the-io-pim-trial
---

# Delta

## ADDED Requirements

### Requirement: A JMAP removal is conditional on what it read

`message delete` on JMAP SHALL send the state its read answered with its write, so that an email filed elsewhere meanwhile is not destroyed; a state that keeps moving SHALL fail the command after a bounded number of reads.

### Requirement: An appended message is a success

`message add` on IMAP SHALL succeed once the server accepted the APPEND, the identifier left unknown when it cannot be learned afterwards.

### Requirement: A JMAP send is told by its creation

`message send` on JMAP SHALL succeed only when the server answers the submission as created.

### Requirement: An IMAP row without a UID is no message

The unified commands on IMAP SHALL leave out a FETCH row carrying no UID.

## MODIFIED Requirements

## REMOVED Requirements
