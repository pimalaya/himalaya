---
cairn: change
id: adapter-defects-from-the-io-pim-trial
status: active
created: 2026-12-01
---

# Four adapter defects found by the io-pim trial

## Why

The trial of 2026-11-30 and 2026-12-01 said the unified commands again as coroutines over a shared contract (branch `io-pim` here and in io-imap, io-maildir, io-smtp and io-jmap; the io-pim repository). It is set aside. Rewriting the adapters and having them read by independent reviewers found five defects that are in the committed code, whatever becomes of the trial. Four are here; the fifth is io-maildir's (its cairn/changes/keywords-refused-on-an-unreadable-table). Each was read in the committed sources on 2026-12-01. Live attempts the same day reproduced none of these four: the removal race was tried three times on the JMAP test account before the credential store asked for its passphrase (each time the removal came first, the copy refused); 200 listings on a local IMAP server while two sessions toggled flags showed no stray line, the window being one exchange wide; the second and third need a server that misbehaves and so a scripted one. io-maildir's fifth was reproduced.

## What

In the order of what each can cost.

1. **A JMAP removal can destroy a message refiled meanwhile.** `delete_messages` (src/jmap/backend.rs) reads which mailboxes hold each email (`emails_in`), then destroys those held by this one alone and removes the others from it (`removal`), in an `Email/set` carrying no state. An email another client files into a second mailbox between the read and the write is destroyed. Fix: send the state the `Email/get` answered as `ifInState`, and on `stateMismatch` read again, a bounded number of times, then fail saying the mailbox keeps changing. io-jmap's `JmapEmailSetArgs` has no `if_in_state` yet (its generic set has one): an addition there first.
2. **An IMAP add can be reported failed after the message was appended.** `add_message` (src/imap/backend.rs), on a server giving no `APPENDUID`, selects the mailbox and searches the `Message-ID` to learn the new UID; a failure of either is returned as the command's failure, the append done. The caller retries and the message is there twice. Fix: once the append succeeded, a failing SELECT or SEARCH is an unknown UID, logged, as the case of no match already is.
3. **A JMAP send can be read as sent when the server said nothing of it.** `send_message` treats an `EmailSubmission/set` answer holding no `notCreated` entry as a success, without looking for the submission under `created`. An answer holding neither reads as sent, the staged message left a draft without a word. Fix: require the submission under `created`; otherwise fail as a send that may not have gone out, with the warning naming the draft kept, as a failed call does.
4. **An IMAP flag update from another session shows as a message.** `envelope_from` (src/imap/backend.rs) names a FETCH row holding no UID by its sequence number. A server reports a flag changed elsewhere by such a row, whatever command runs, so a listing can show a line whose id is a sequence number, and a read of an absent UID can find one. Fix: the unified paths, which ask by UID or always ask the UID, leave out a row carrying none; `himalaya imap` keeps what it prints.

Each fix starts by a test failing on the committed code, on the scripted servers the adapters' tests already have. The branch `io-pim` of io-imap holds such tests for the fourth (tests/pim.rs, `a_flag_update_carrying_no_uid_is_no_item`) and io-jmap's for the first and third, to read for the scenarios.

## Out of scope

Anything of the trial itself, and the sentences it reworded.
