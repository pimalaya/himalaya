---
cairn: delta
change: two-level-tests
---

# Delta: packaging

## ADDED Requirements

### Requirement: Tests on two levels
The tests SHALL follow GUIDELINES tests-002. Unit tests SHALL live in src/, in the test modules of each file, and touch no network: they test the file's pure functions, and drive an orchestration coroutine of src/ by hand, each yield answered in process. Integration tests SHALL live in tests/ and run the built binary against real implementations: local files (Maildir, mbox, a pimdir store, a configuration, stdin), the operating system, and the test accounts of the live provider suites. Production code SHALL hold no test code: no scripted net module, no test-only constructor, no `#[cfg(test)]` item outside a test module. A helper several test modules need SHALL be copied into each of them, never shared through a test-only module. The loopback peers still serving the tests the owner questions of cairn/changes/two-level-tests hold (the IMAP move, copy, delete and send orchestrations, the IMAP refusals per command, the missing-mailbox codes, the secret-command timing) are the one exception until those are ruled.

## MODIFIED Requirements

### Requirement: The network host is built only with a network backend
The code gated on the `network` cfg no longer names the test net module src/http_script.rs, which is gone.

### Requirement: Himalaya declares one io-free catalogue
An orchestration whose command order matters (the JMAP send, `sieve deactivate`) SHALL be an io-free coroutine of src/ composing the libraries' coroutines, run with `Run::run` on the client's `App`; the production code SHALL pump no coroutine by hand.

### Requirement: Live provider suites
Each suite carries the helpers it uses, no module being shared between test binaries (tests/common.rs is gone). A `credentialed` module may also run the read commands of the provider's protocol group (`gmail`, `msgraph`), checking they print the provider's answer as sent.
