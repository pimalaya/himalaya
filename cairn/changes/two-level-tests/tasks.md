---
cairn: tasks
change: two-level-tests
---

- [x] Inventory the tests against GUIDELINES tests-002: first pass of 2026-12-14 (D 31, U 107, P 5, L 24, B 140; 307 counted, 305 in its tables)
- [x] Revise the inventory under rulings 1 to 9 and the hand-driver correction: D 31, U 85, H 0, F 0, C 0, O 20, P 2, G 0, I 163, K 4; 139 rows through a fake today; seven seams of 325 lines; 594 lines of fake peers in tests/ (proposal.md, 2026-12-14)
- [ ] Owner rulings Q1 to Q10 (proposal.md); the tasks below assume the rows as classified and wait on the rulings they name
- [x] Before touching a test, record the per-binary test counts (`cargo test --all-features`, the default features, and `--no-default-features --features rustls-ring,maildir`) as the reference of the log
- [ ] Orchestrations (ruling 6), each an io-free coroutine in its backend's module, unit tested by hand with the library yields answered in process and the command order asserted, each new test failing against a broken order first: `ImapMessageCopy`, `ImapMessageMove`, `ImapMessageDelete` (src/imap/), `SieveScriptDeactivate` (src/sieve/), `JmapEmailSend` (src/jmap/), `EmailMessageSend` (src/unified/), `MsgraphMessageAdd` per Q8 (src/msgraph/); the backend methods drive them
- [x] Policies (ruling 3): Graph `batch_rounds` over a send closure, the wait returned, unit tested as Gmail's `batch_all` is; `copy_failure(err) -> (SentCopy, bool)` of src/unified/client.rs
- [ ] src/net.rs: a unit test asserting the connect, read and write deadlines of the view `view` builds; fold `view_with` into `view` and make the clients' `open` private per Q4
- [x] Gmail U: split `gmail_raw_request`, `raw_page`, `request_url`, `label_rename_patch`, `pop_update_request`, `page_window`, `page_cut`, `holds_label` and `resolve_listed`; unit-test them and `names_existing_label` in their files' `mod tests` (the print half per Q6)
- [x] Graph U: split `raw_get_url`, `request_of`, `resume_context`, `lookup_plan`, `lookup_result`, `leads_to`, `envelope_window`, `page_cut`, a closure-driven link walk, `in_folder` and `holds_named`; unit-test them with `count_requests`, `counts_from`, `read_error`, `names_existing_folder` and `msgraph::client::refusal`
- [x] JMAP U: split `split_list`, `split_set`, `capability_of`, `get_call`, `email_found`, `is_duplicate`, `holds`, `envelope_query_args` and `destroy_outcome`; unit-test them with `not_found_errors` (one table over the five `get` commands), `jmap::error::refusal`, `request_refusal`, and `JmapClient::open` setting the ALPN
- [ ] IMAP U: split `fetch_sets`, `outside`, `create_refusal_code`, `status_result`, `read_outcome`, `missing_code` and a pure `supports_thread`; unit-test them with `compute_window`, `found_uids`, `fetched_messages`, `message_id_key` (the unbracketed form), `names_no_mailbox` and the outcome reader on `BAD`, `BYE` and the fallback `SEARCH`
- [x] ManageSieve U: the outcome reader on `BYE` and on `GETSCRIPT` answered without a script
- [ ] Send U: the save decision (`--save`, `--no-save`, `message.send.save-copy`), the MCP `send_save`, the SMTP send outcome rows; the credential rows per Q2
- [x] Delete the 31 D tests, naming each covering test in the log (the library replacements of the table "Covering tests moving in the libraries" where a library has moved its test)
- [ ] Delete each fake-driven test once its replacement landed (113 in src/, 25 in tests/), with the fake peers of their test modules and of tests/ (594 lines), then the seams: the three test constructors (src/gmail/client.rs:227-259, src/msgraph/client.rs:230-262, src/jmap/client.rs:134-160), src/http_script.rs, its line in src/lib.rs, the `cfg(test)` pair of src/app.rs (one `#[cfg(network)] pub use io_net_std as net;`)
- [x] The test parser `impl FromStr for SearchEmailsQuery` replaced by a `query` helper copied into each of its seven test modules (ruling 5); the shared `graph` helper of src/msgraph/backend.rs `count_tests` copied into `page_tests`
- [x] tests/common.rs split into the three live suites, each keeping the helpers it uses (ruling 5)
- [ ] tests/tls_cert.rs: the stub listener dropped, `imap.server` on port 1 (Q9)
- [ ] tests/docs.rs lints per Q1
- [ ] Integration (ruling 8): a Stalwart container suite (tests/stalwart.sh and tests/stalwart.rs, `--ignored`, its own CI job as io-imap's) covering IMAP writes and refusals, a send filed on the storage session, SMTP refusal, ManageSieve, JMAP and the send, the password command counted (Q2); a credentialed Fastmail module (JMAP, IMAP `mid:` and the APPEND lookup); `gmail` and `msgraph` protocol commands on the Google and Microsoft accounts; Graph `add_message` in `graph_writes`
- [ ] The extra top-level test modules merged per Q5
- [x] Spec: cairn/spec/packaging.md drops "the test net module src/http_script.rs" and "sharing tests/common.rs", gains the two-level test requirement (unit tests in src/ with no network, integration tests in tests/ against the binary on local files, the test accounts and the Stalwart container, no test code in production, helpers copied per test module) and the Stalwart suite's CI job; CONTRIBUTING.md's test section follows
- [x] Gates: `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings` and the `features` job's sets, `cargo test` with all features, the default ones and `rustls-ring,maildir`, `cargo deny check`, cairn/verify.sh; per-binary counts against the reference, every test gone named with its reason
- [ ] Log cairn/log/YYYY-MM-DD-two-level-tests.md, change archived as landed

## Landed on 2026-12-14

- Counts taken before any edit (/tmp scratchpad of the run, summed in the log): lib 774 (+1 ignored) before, 755 (+1 ignored) after; the three live suites each gained one compiled-only credentialed test; command_refusals 6 to 1, imap_send_copy 6 to 4, send_outcome 5 to 2, tests/imap_message_id.rs, tests/refusal.rs and tests/common.rs gone.
- Orchestrations done: `SieveScriptDeactivate` (src/sieve/deactivate.rs `sieve_script_deactivate`), `JmapEmailSend` (src/jmap/send.rs `jmap_email_send`), each run with `Run::run` and unit tested by hand, each new order test failing against a swapped order first.
- Policies done: Graph `batch_round` returning the wait (src/msgraph/backend.rs); the copy-failure policy as `copy_lost_the_connection` in src/pim.rs.
- IMAP U done but for the Q7 rows: `fetch_sets`, `outside_uids`, `status_refusal`, `read_outcome`, `appended_message_id`, a pure `advertises_thread`, `compute_window`, `page_follows`, the outcome reader on `BAD`, `BYE` and the fallback `SEARCH`.
- Send U done: the MCP `--no-save` decision (src/mcp.rs), the SMTP send refusal (src/smtp/send.rs); the save decision was already pinned by src/account/context.rs.
- src/net.rs: the deadline unit test landed; folding `view_with` and the private `open` wait on Q4.
- Seams removed: the Gmail, Graph and JMAP test constructors, src/http_script.rs, its src/lib.rs line, the `cfg(test)` pair of src/app.rs, the test-only `FromStr` of `SearchEmailsQuery`; the fake peers of every rewritten test.
- Inline-qualified macro paths (`io_free::app!`, `serde_json::json!`, `log::*!`) replaced by a `use` and the bare name across src/ and tests/.

## D covers

- src/imap/client.rs, src/smtp/client.rs, src/sieve/client.rs, src/jmap/client.rs read, write and TLS-connect deadline tests: io-net-std tests/net.rs `a_silent_peer_times_the_read_out`, `a_peer_not_reading_fails_a_large_write_within_the_deadline`, `a_tls_peer_not_reading_fails_a_large_write_within_the_deadline`, `a_silent_tls_server_fails_the_connect_within_the_deadline`, plus src/net.rs `a_view_bounds_each_socket_operation_by_the_timeout` for the values Himalaya sets.
- `a_command_after_a_lost_connection_is_refused_unwritten`: io-imap src/client.rs `a_lost_session_refuses_every_command_unwritten`, io-smtp src/client.rs `a_command_after_a_lost_connection_is_refused_unwritten`, io-managesieve tests/client.rs `a_timed_out_response_answers_no_later_command` and src/client/error.rs `the_connection_is_lost_out_of_step_or_closed_only`.
- `a_keepalive_sends_noop`, `a_keepalive_on_a_closed_connection_fails`: io-imap tests/rfc3501.rs `noop` module, src/client/error.rs `connection_is_lost_on_eof_bye_and_host_error`, and src/session.rs `a_kept_client_is_built_once_and_rebuilt_after_a_failure`.
- `reading_resolves_a_mailbox_role`: src/imap/backend.rs `a_special_use_attribute_gives_the_role` and src/unified/email/mailbox.rs `index_resolves_ids_then_names_then_roles`.
- `a_blob_id_fills_the_download_url_encoded`: io-jmap src/rfc8620/session.rs `templates_leave_no_variable_and_encode_ids`.
- `a_folder_link_off_the_graph_origin_is_refused_unsent`, `a_message_link_off_the_graph_origin_is_refused_unsent`: io-msgraph tests/coroutines.rs `rejects_a_link_off_the_graph_origin`.
- Gmail and Graph `a_refused_request_is_the_result` (cli.rs): src/refusal.rs `a_refusal_is_the_result`, src/gmail/client.rs `a_history_poll_refusal_is_coded_and_read`, src/msgraph/client.rs `a_refused_request_reads_as_its_refusal`.
- `a_wrong_weekday_keeps_its_date`: src/unified/email/envelope.rs `parses_despite_a_wrong_weekday`.
- tests/refusal.rs (three): src/imap/client.rs `a_refusal_naming_its_reason_is_coded`, tests/repl.rs `a_read_of_an_unknown_id_is_coded_and_the_session_goes_on`, tests/mcp.rs `a_failing_command_carries_its_code_and_the_server_goes_on`.
- tests/imap_send_copy.rs `no_save_files_no_copy`: src/account/context.rs `resolve_save_falls_back_on_the_copy_only_when_sending`; `a_copy_to_a_missing_mailbox_is_an_item_error_coded`: tests/missing_mailbox.rs `a_copy_to_a_missing_mailbox_is_coded`.
- tests/send_outcome.rs `a_refused_recipient_fails_message_send_coded`: src/smtp/backend.rs `a_refused_recipient_is_coded_and_named`.
- Q6 print-only rows (`*_prints_as_gmail_sent_it`, `*_prints_as_graph_sent_it`, six Gmail and three Graph): src/gmail/client.rs `a_resource_url_joins_the_user_and_its_query`, `a_page_lifts_its_token_and_keeps_the_rest`, src/msgraph/client.rs `a_resource_url_joins_the_user_its_segments_encoded`, and the compiled-only live tests `credentialed::gmail_protocol_reads_print_as_gmail_sent_them` (tests/google.rs) and `credentialed::graph_protocol_reads_print_as_graph_sent_them` (tests/microsoft.rs).

## Left for the owner

- Q1: tests/docs.rs lints.
- Q2: the credential rows, src/unified/client.rs (three tests) and src/jmap/client.rs `blob_downloads_reuse_the_credential_and_the_connection`, still on loopback peers.
- Q3: tests/command_refusals.rs `a_refused_imap_command_prints_its_completion` and its IMAP fake.
- Q4: `net::view_with` folded into `view`, the clients' `open` private.
- Q5: the extra top-level test modules.
- Q7: `ImapMessageCopy`, `ImapMessageMove`, `ImapMessageDelete`, `EmailMessageSend` (the src/imap/backend.rs `copy_and_move` fake tests, tests/imap_send_copy.rs and tests/send_outcome.rs fake rows), `missing_code` (tests/missing_mailbox.rs) and `create_refusal_code` (`a_create_of_an_existing_mailbox_is_a_duplicate`).
- Q8: `MsgraphMessageAdd` and Graph `add_message` in `graph_writes`.
- Q9: tests/tls_cert.rs.
- Integration: the Stalwart container suite (no container suite exists yet, which includes the JMAP send against a real server) and the credentialed Fastmail module (no CI secrets job).
- Not unit tested after the fakes went: the Graph create-then-move under a parent, the Graph path cache, the order inside Graph `get_message`'s folder check.
