---
cairn: log
change: two-level-tests
landed: 2026-12-14
---

# Two-level tests, first pass

The tests move to GUIDELINES tests-002 under the family rulings of 2026-12-14 (io-free cairn/changes/family-two-level-tests), but for the rows bound to the open questions of cairn/changes/two-level-tests (Q1 to Q5, Q7 to Q9), which stay as they were; the change stays active for them.

- Production code holds no test code any more: src/http_script.rs, its src/lib.rs line, the `cfg(test)` net swap of src/app.rs, the Gmail, Graph and JMAP test constructors and the test-only `FromStr` of `SearchEmailsQuery` are gone.
- Two orchestrations whose command order matters are io-free coroutines of src/, run with `Run::run` and unit tested by hand: src/jmap/send.rs `jmap_email_send` (import, submission, destroy of the email it created on a refusal) and src/sieve/deactivate.rs `sieve_script_deactivate` (`LISTSCRIPTS` then `SETACTIVE ""`).
- The tests that drove Gmail, Graph, JMAP, ManageSieve and part of IMAP through a scripted network now test pure functions split out of the code they ran (no behaviour change); the Graph batch policy returns its wait (`batch_round`), the lost-copy policy of a send is `copy_lost_the_connection` in src/pim.rs.
- 30 D tests went, each covered elsewhere (listed under "D covers" in the change's tasks.md); the Gmail and Graph print-only tests (Q6) gave way to URL unit tests and two compiled-only live tests, tests/google.rs and tests/microsoft.rs `credentialed`.
- tests/common.rs is split into the three live suites; tests/imap_message_id.rs and tests/refusal.rs are gone, their rows moved to src/ or covered.
- Inline-qualified macro paths are imported and named bare.
- Counts, `cargo test --all-features`: lib 774 to 755 (1 ignored both), command_refusals 6 to 1, imap_send_copy 6 to 4, send_outcome 5 to 2, imap_message_id 2 and refusal 3 to none, google and microsoft 1 (+11 ignored) to 1 (+12 ignored); every other binary unchanged.

Capabilities moved: packaging (the two-level test requirement; the catalogue requirement names the app-owned coroutines; the live suites carry their own helpers and may read the protocol groups). CONTRIBUTING.md gains a Tests section.
