---
cairn: change
id: two-level-tests
status: active
created: 2026-12-14
---

# Two-level tests

## Why

GUIDELINES tests-002 (/home/soywod/code/pimalaya/.github/GUIDELINES.md, section tests) and the owner's rulings 1 to 9 of 2026-12-14 (/home/soywod/code/pimalaya/io-free/cairn/changes/family-two-level-tests/proposal.md): unit tests in src/ touch no network and drive a coroutine by hand; integration tests in tests/ run the binary against real implementations (the test accounts, a real server in a local container, the OS, the binary on local files); a hand-written peer is a fake and goes; production holds no test code; a host or session failure policy is a pure decision; an orchestration whose command order matters is an app-owned io-free coroutine unit tested by hand; in an application a helper several test modules need is copied into each.

Himalaya holds a scripted net module swapped into the `app!` catalogue under `cfg(test)` (src/http_script.rs, src/app.rs:76-82), test constructors on three clients, a test-only parser impl, 113 tests in src/ running through that module or a fake server on the loopback, 26 tests in tests/ running the binary against fake servers on the loopback, and 163 tests in tests/ running the binary on local files or against the test accounts. This change is the inventory and the plan; it changes no code. It revises the inventory taken earlier on 2026-12-14, before rulings 2, 5, 6, 8 and 9.

## How the inventory was taken

- A static count of the `#[test]` functions, every cfg included, in the working tree of 2026-12-14 (branch `coroutine-v2`, 6bdff305, Cargo.lock modified, the network host gated behind the backends by cairn/log/2026-12-14-a-local-build-opens-no-socket.md): 968, 776 in src/ and 192 in tests/, no `#[tokio::test]`. The last log ran 939 passed and 25 ignored by default and with all features; the gap is cfg-gated tests.
- Every test of src/ using src/http_script.rs, a test constructor of a client, or a `TcpListener` was read, and every test of tests/. The first inventory counted 115 such tests in src/; its table held 113 (JMAP 29, not 31), which this revision keeps.
- Each helper was read before its row was classified. src/http_script.rs is a `NetModule` enum plugged into the `app!` catalogue in place of io-net-std's host, answering each request with the next canned response: a fake. Every other helper serving a test in src/ or tests/ is a peer on a loopback socket (an IMAP, SMTP, ManageSieve or JMAP server, an SMTP sink, a stub listener): a fake. No test drives a coroutine by hand through a helper, so no row is H.
- A D line names the covering test as it stands in the local checkouts on 2026-12-14 (io-imap, io-smtp, io-managesieve, io-jmap, io-msgraph, io-net-std). Some covering tests move or change category in their library's own two-level-tests inventory; the table "Covering tests moving in the libraries" says where each goes.

## Categories

The letter says where a test goes; the Via column says how it runs today. A test whose substance is a Himalaya mapping or decision stays U (P, O) when it runs through a fake today: the fake is named in Via and goes with the rewrite. F is kept for a test whose substance is the protocol exchange itself with no pure function to carry it; Himalaya has none, its protocol behaviour being the libraries' (D).

- D duplicate: covered elsewhere, deleted.
- U unit: a Himalaya mapping, parsing, rendering or decision, rewritten as a pure unit test of that function.
- H hand-driver test in tests/: none.
- F fake-module test needing a hand-driven or integration rewrite: none.
- C coroutine by hand of a coroutine Himalaya already has: none (Himalaya writes no protocol coroutine of its own).
- O orchestration: an app-owned io-free coroutine to create, unit tested by hand (ruling 6).
- P policy: a failure policy as a pure decision (ruling 3).
- G global instrument: none (no `#[global_allocator]`, no `log::set_logger`).
- I integration: the binary on local files, or against a test account. Kept.
- K keep otherwise: the four lints of tests/docs.rs, Q1.

## Counts

| Category | src/ | tests/ | Total | Through a fake today |
| --- | --- | --- | --- | --- |
| D, duplicate | 24 | 7 | 31 | 31 |
| U, unit | 73 | 12 | 85 | 85 |
| H, hand driver | 0 | 0 | 0 | 0 |
| F, fake rewrite | 0 | 0 | 0 | 0 |
| C, coroutine by hand | 0 | 0 | 0 | 0 |
| O, orchestration | 14 | 6 | 20 | 20 |
| P, policy | 2 | 0 | 2 | 2 |
| G, global instrument | 0 | 0 | 0 | 0 |
| I, integration | 0 | 163 | 163 | 1 |
| K, keep otherwise | 0 | 4 | 4 | 0 |
| Classified | 113 | 192 | 305 | 139 |

The other 663 tests of src/ touch no network and no fake and need no line: they are unit tests under tests-002. Among them the 79 tests of src/pimdir/backend.rs over an io-pimdir store in a `tempfile` directory, and the Maildir, mbox, `account check` and attachment download tests on temporary directories: no network is the line (ruling 1).

Of the 163 I rows, 138 run the binary on local files (Maildir, mbox, a pimdir store, a configuration, stdin, the README header commands, the three live suites' offline account loads; the deliberately unreachable port 1 refused by the OS), 24 run the binary against the test accounts (`--ignored`, the CI live jobs), and tests/tls_cert.rs runs through a stub listener it does not need (Q9).

### Per area, src/

| Area | Tests | D | U | O | P |
| --- | --- | --- | --- | --- | --- |
| Gmail (scripted) | 21 | 2 | 19 | 0 | 0 |
| Microsoft Graph (scripted) | 22 | 2 | 19 | 0 | 1 |
| JMAP (scripted and loopback) | 29 | 5 | 21 | 3 | 0 |
| IMAP (loopback) | 28 | 7 | 11 | 10 | 0 |
| SMTP (loopback) | 4 | 4 | 0 | 0 | 0 |
| ManageSieve (loopback) | 5 | 4 | 0 | 1 | 0 |
| Unified client (loopback) | 4 | 0 | 3 | 0 | 1 |

### The orchestrations (ruling 6)

Each is an io-free coroutine Himalaya owns, composing the library coroutines it drives today from the backend method named, unit tested by hand in its file (the library's yields answered with canned replies, the command order asserted). Its decisions (`copied`, `found_uids`, `active_script`) stay pure functions inside it.

| Coroutine | Replaces the sequence in | Steps | Rows |
| --- | --- | --- | --- |
| `ImapMessageCopy` | src/imap/backend.rs `copy_messages`, `copied_uids` | UID COPY; then UID SEARCH UID of the set when no readable COPYUID names the copies | 1 |
| `ImapMessageMove` | src/imap/backend.rs `move_messages` | UID MOVE under MOVE; else `ImapMessageCopy`, UID STORE +FLAGS (\Deleted) on the copied UIDs, UID EXPUNGE under UIDPLUS (none without); onto its own mailbox a UID SEARCH alone | 7 |
| `ImapMessageDelete` | src/imap/backend.rs `delete_messages` | UID SEARCH UID of the set; UID STORE +FLAGS (\Deleted); UID EXPUNGE of the UIDs found under UIDPLUS | 2 |
| `JmapEmailSend` | src/jmap/backend.rs `send_message` | Email/import unless the email exists; EmailSubmission/set; on a refused submission Email/set destroy of the email it imported, the refusal kept when the destroy fails | 3 |
| `SieveScriptDeactivate` | src/sieve/deactivate.rs `execute` | LISTSCRIPTS; SETACTIVE ""; the script active before is the result | 1 |
| `EmailMessageSend` | src/unified/client.rs `send_message` | SMTP send; then on the storage's IMAP session APPEND (\Seen) to the Sent mailbox; the UID from APPENDUID or UID SEARCH HEADER Message-ID; a reply then UID STORE +FLAGS (\Answered) on its source; the receipt built from the outcome | 6 |
| `MsgraphMessageAdd` | src/msgraph/backend.rs `add_message` (POST messages, then POST move, around line 557) | POST messages in the drafts; POST `{id}/move` to the mailbox; the flags | 0 today, new scenarios (Q8) |

### Covering tests moving in the libraries

| Himalaya D row covered by | In its library's inventory | Cover after the libraries' revision |
| --- | --- | --- |
| io-net-std tests/net.rs `a_silent_tls_server_fails_the_connect_within_the_deadline`, `a_silent_peer_times_the_read_out`, `a_peer_not_reading_fails_a_large_write_within_the_deadline`, `implicit_tls_negotiates_the_asked_alpn` | I, kept (real rustls server, the kernel's buffers) | Unchanged |
| io-jmap tests/client.rs `requests_share_one_connection_per_origin` | D, through the fake `NetServer` | io-http tests/layer.rs `send_keeps_one_connection_per_origin_and_profile`, `send_reuses_the_connection_of_its_origin` |
| io-msgraph tests/coroutines.rs `rejects_a_link_off_the_graph_origin` | U | src/v1/page.rs `link_url` |
| io-imap tests/client.rs `a_lost_session_refuses_every_command_unwritten` | P | `ImapSession::run` unit test |
| io-imap tests/client.rs `connection_is_lost_on_eof_bye_and_host_error` | U | `ImapClientError::is_connection_lost` unit test |
| io-imap tests/rfc3501.rs `noop_ok` | D | tests/rfc3501.rs `noop::success_returns_ok` |
| io-smtp tests/client.rs `a_command_after_a_lost_connection_is_refused_unwritten`, `the_connection_is_lost_mid_reply_only` | P | `SmtpSession::run`, `SmtpClientError::is_connection_lost` unit tests |
| io-managesieve tests/client.rs `a_timed_out_response_answers_no_later_command`, `the_connection_is_lost_out_of_step_or_closed_only` | P, U | the session guard, `ManagesieveClientError::is_connection_lost` unit tests |
| io-jmap tests/rfc8620.rs `templates_leave_no_variable_and_encode_ids` | U | src/rfc8620/session.rs `resolve_download_url` unit test |

## Test code in production files

| Seam | Lines | Count | Removal needs |
| --- | --- | --- | --- |
| src/http_script.rs, the scripted net module (`NetModule`, `Script`, `ok`, `refused`) | 1-197 | 197 | Its 49 users rewritten or deleted (Gmail 21, Graph 22, JMAP raw 6) |
| src/lib.rs, `#[cfg(all(network, test))] pub mod http_script;` | 120-121 | 2 | The module gone |
| src/app.rs, the net module swapped by `cfg(test)` | 76-82 | 7 | One `#[cfg(network)] pub use io_net_std as net;`; the production call to `NetModule::profile_add` then reaches `NetHostStd::profile_add` directly; cairn/spec/packaging.md drops "the test net module src/http_script.rs" |
| src/gmail/client.rs, `#[cfg(test)] impl GmailClient { over, scripted }` | 227-259 | 33 | Its 21 users gone |
| src/msgraph/client.rs, `#[cfg(test)] impl MsgraphClient { over, scripted }` | 230-262 | 33 | Its 22 users gone |
| src/jmap/client.rs, `#[cfg(test)] impl JmapClient { scripted }` | 134-160 | 27 | Its 6 users (src/jmap/raw.rs) gone |
| src/unified/email/search/query.rs, `#[cfg(test)] impl FromStr for SearchEmailsQuery` | 362-387 | 26 | Ruling 5: a `fn query(text: &str) -> SearchEmailsQuery` helper copied into each of its seven test modules (src/gmail/search.rs, src/msgraph/search.rs, src/msgraph/backend.rs, src/imap/backend.rs, src/jmap/backend.rs, src/mbox/backend.rs, src/pimdir/backend.rs) |
| Total | | 325 | |

Test-shaped production API, no line removed but visibility owed to the tests (Q4):

| Item | Lines | Why it is test-shaped | Removal needs |
| --- | --- | --- | --- |
| src/net.rs, `pub fn view_with(backends, secrets, timeout)` | 56-85 | Production calls it from `view` with `NET_TIMEOUT` only; the deadline tests pass 200 ms | The deadline tests gone (D); fold it into `view`, a unit test asserting the view's three deadlines |
| `pub fn open` of `ImapClient` (src/imap/client.rs:85), `SmtpClient` (src/smtp/client.rs:71), `SieveClient` (src/sieve/client.rs:67), `JmapClient` (src/jmap/client.rs:82) | 4 functions | Called outside `new` by the tests alone | The deadline tests gone; `open` private, or kept public for the JMAP ALPN unit test |

## Fakes in test code

In tests/, peers on a loopback socket, each used by its own file only:

| File | Lines | Count | What | Users |
| --- | --- | --- | --- | --- |
| tests/command_refusals.rs | 25-145 | 121 | IMAP and ManageSieve servers answering one word with one completion (`serve_imap`, `imap_session`, `serve_sieve`, `sieve_session`) | 6 |
| tests/imap_message_id.rs | 37-127 | 91 | IMAP server recording the SEARCH keys (`serve_imap`, `imap_session`) | 2 |
| tests/imap_send_copy.rs | 36-173 | 138 | SMTP sink and IMAP server with or without UIDPLUS | 6 |
| tests/missing_mailbox.rs | 30-172 | 143 | IMAP server refusing unlisted mailboxes and SMTP sink | 3 |
| tests/refusal.rs | 25-68 | 44 | IMAP server refusing with NOPERM and OVERQUOTA | 3 |
| tests/send_outcome.rs | 27-77 | 51 | SMTP server refusing a recipient | 5 |
| tests/tls_cert.rs | 21-26 | 6 | A stub listener accepting two connections and dropping them, never reached | 1 |
| Total | | 594 | | 26 |

In the test modules of src/, peers on a loopback socket (test code, but fakes, going with their users):

| File | Lines | What | Users |
| --- | --- | --- | --- |
| src/imap/backend.rs | 2311-2395 (`serve`), 2397-2440 (`client`, `run`, `run_outcome`, `has`), inline listeners at 1910 and 2508 | IMAP server scripted per test | 23 |
| src/imap/envelope/thread.rs | inline listener at 478 | IMAP server recording FETCH sets | 1 |
| src/imap/client.rs | inline listeners at 346, 372, 398, 444 | silent, non-reading and closing peers | 4 |
| src/smtp/client.rs | 239-253 (`serve`) and inline listeners | silent, non-reading and closing peers | 4 |
| src/sieve/client.rs | inline listeners at 206, 235, 286, 339 | silent, non-reading and closing peers | 4 |
| src/sieve/deactivate.rs | 79-117 (`deactivate`) | ManageSieve server | 1 |
| src/jmap/client.rs | 281-341 (`answer`), 482 (`client_hello`) and inline listeners | HTTP peer, silent peers, a ClientHello reader | 5 |
| src/jmap/backend.rs | 1854-1933 (`serve`), 2049-2064 (`client_at`) | JMAP server answering canned method responses | 18 |
| src/unified/client.rs | 1106-1135 (`serve_imap`), 1240-1277 (`serve_smtp`), inline listeners at 1143, 1175, 1201, 1283 | IMAP and SMTP servers, closed ports | 4 |

tests/common.rs (295 lines) is no fake: the helpers of the three live suites (configuration writer, binary runner, output readers, throwaway tags, `Cleanup`). Ruling 5 asks a helper several test modules need to be copied into each; tests/google.rs, tests/microsoft.rs and tests/fastmail.rs each take the helpers they use, and cairn/spec/packaging.md (Live provider suites, "sharing tests/common.rs") is amended.

### Test modules outside the layout

tests-002 places the unit tests in the `mod tests` closing a file or its sibling tests.rs. These files carry other top-level test modules (no production code, a layout finding, Q5):

| File | Modules |
| --- | --- |
| src/gmail/backend.rs | `tests` (1006), `script_tests` (1303) |
| src/msgraph/backend.rs | `tests` (1140), `count_tests` (1326, its `pub(super) fn graph` shared with `page_tests`), `page_tests` (1539), `read_tests` (1623) |
| src/unified/client.rs | `logins_tests` (1058), `tests` (1088) |
| src/unified/capability.rs | `tests` (1291), `resolution_tests` (1349) |
| src/unified/email/envelope.rs | `subject_tests` (290), none other |
| src/unified/message/part.rs | `tests` (578), `attachment_rows` (795) |
| src/imap/utils.rs | `tests` (104), `parser_tests` (117) |
| src/account/check.rs | `tests` (387), `mbox_tests` (511) |

The `pub(super) fn graph` of src/msgraph/backend.rs `count_tests` shared with `page_tests` is a helper shared between test modules: ruling 5 copies it into each.

## The src/ tests using a scripted network or a fake server

| File | Test | Via | Cat. | Reason | Target |
| --- | --- | --- | --- | --- | --- |
| src/gmail/drafts/get.rs | `a_draft_prints_as_gmail_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | Checks the request line `raw_get_with` builds and that the raw JSON prints with a key io-gmail does not model. | A pure `gmail_raw_request(user, path, pairs) -> HttpRequest` split out of `GmailClient::raw_get_with`, fed the `format` pair |
| src/gmail/labels/get.rs | `a_label_prints_as_gmail_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | Same request line and raw print. | `gmail_raw_request` |
| src/gmail/labels/list.rs | `the_labels_print_as_gmail_sent_them` | fake: src/http_script.rs `NetModule::Script` | U | Checks the page split of `raw_list_at`, the items under their key and the rest kept. | A pure `raw_page(map, collection) -> GmailRawPage` split out of `GmailClient::raw_list_at` |
| src/gmail/labels/update.rs | `a_rename_patches_the_name_alone` | fake: src/http_script.rs `NetModule::Script` | U | Checks a rename's PATCH body holds the id and name alone. | The patch the command builds, split as `label_rename_patch(id, name) -> GmailLabel` |
| src/gmail/profile/get.rs | `the_profile_prints_as_gmail_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | Request line and raw print. | `gmail_raw_request` |
| src/gmail/request.rs | `a_request_prints_the_raw_response` | fake: src/http_script.rs `NetModule::Script` | U | Checks the `gmail/v1/` path join and the `{response}` wrapping. | A pure `request_url(path) -> Url` of `GmailRequestCommand` |
| src/gmail/cli.rs | `a_refused_request_is_the_result` | fake: src/http_script.rs `NetModule::Script` | D | Refusal printing and the Gmail refusal reader are unit-tested. | src/refusal.rs `a_refusal_is_the_result`, src/gmail/client.rs `a_history_poll_refusal_is_coded_and_read` |
| src/gmail/messages/get.rs | `a_message_prints_as_gmail_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | Request line with `metadataHeaders`, raw print. | `gmail_raw_request` fed the command's pairs (a pure `message_get_pairs(format, headers)`) |
| src/gmail/messages/list.rs | `a_page_prints_as_gmail_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | `nextPageToken` lifted into `nextPage`, a missing `messages` read as `[]`. | `raw_page` |
| src/gmail/settings/filters/list.rs | `the_settings_lists_print_as_gmail_sent_them` | fake: src/http_script.rs `NetModule::Script` | U | Each settings listing's path and key, `[]` when Gmail leaves the key out. | `raw_page` and the path and key each command passes |
| src/gmail/settings/pop/get.rs | `the_settings_print_as_gmail_sent_them` | fake: src/http_script.rs `NetModule::Script` | U | Request line and raw print. | `gmail_raw_request` |
| src/gmail/settings/pop/get.rs | `a_set_prints_what_gmail_answered` | fake: src/http_script.rs `NetModule::Script` | U | Checks a set is a `PUT` on `settings/pop` printing the answer raw. | The request `GmailSettingsPopSetCommand` builds, split as a pure `pop_update_request(..)` |
| src/gmail/settings/sendas/get.rs | `an_alias_prints_as_gmail_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | Request line with the address as a segment, raw print. | `gmail_raw_request` |
| src/gmail/threads/get.rs | `a_thread_prints_as_gmail_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | Request line with `format`, raw print. | `gmail_raw_request` |
| src/gmail/client.rs | `a_missing_label_is_coded` | fake: src/http_script.rs `NetModule::Script` | U | No request is sent: it tests the label index's resolution, the scripted client a holder only. | `MailboxIndex::resolve` (src/unified/email/mailbox.rs) and the not-found check, split as `resolve_listed(index, mailbox) -> Result<String>` shared with JMAP |
| src/gmail/backend.rs | `an_exactly_full_last_page_has_no_next` | fake: src/http_script.rs `NetModule::Script` | U | The listing asks one id past the page and derives `more` from it. | A pure `page_window(page, page_size) -> (usize, usize)` and `page_cut(ids, start, end) -> (Vec<String>, bool)` split out of `page_ids`; `list_ids` is pure today |
| src/gmail/backend.rs | `a_later_page_is_read_in_one_call` | fake: src/http_script.rs `NetModule::Script` | U | A later page read in one call through the pages before it. | `page_window`, `page_cut` |
| src/gmail/backend.rs | `a_listing_without_page_size_reads_every_page` | fake: src/http_script.rs `NetModule::Script` | U | Without a page size every token is followed at the largest page. | `page_window(None)` and `list_ids` |
| src/gmail/backend.rs | `a_wrong_weekday_keeps_its_date` | fake: src/http_script.rs `NetModule::Script` | D | `envelope_from` reads `Date:` through `parse_rfc2822_date`, whose wrong-weekday case is tested. | src/unified/email/envelope.rs `parses_despite_a_wrong_weekday` |
| src/gmail/backend.rs | `a_read_of_a_message_another_label_holds_is_not_found` | fake: src/http_script.rs `NetModule::Script` | U | The label check of `get_message` and its error naming the mailbox. | A pure `holds_label(label_ids, mailbox, resolved) -> bool` with `message_not_found` |
| src/gmail/backend.rs | `a_create_of_an_existing_label_is_a_duplicate` | fake: src/http_script.rs `NetModule::Script` | U | A 409 is `mailbox-duplicate`, Gmail's words kept; a 403 keeps its code. | `names_existing_label` and `existing_mailbox`, pure today; the 403 half is src/gmail/client.rs `a_whole_refusal_is_coded` |
| src/msgraph/mail_folders/get.rs | `a_folder_prints_as_graph_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | Request line and raw print. | A pure `raw_get_url(user, segments) -> Url` split out of `MsgraphClient::raw_get` |
| src/msgraph/request.rs | `a_request_prints_the_raw_response` | fake: src/http_script.rs `NetModule::Script` | U | The `v1.0/` path join, the body sent as given, the `{response}` wrapping. | The request `MsgraphRequestCommand` builds, split as `request_of(method, path, body) -> MsgraphRequest` |
| src/msgraph/messages/get.rs | `a_message_prints_as_graph_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | OData annotations and unmodelled keys kept, request line. | `raw_get_url` |
| src/msgraph/profile/get.rs | `the_user_prints_as_graph_sent_it` | fake: src/http_script.rs `NetModule::Script` | U | Request line and raw print. | `raw_get_url` |
| src/msgraph/cli.rs | `a_refused_request_is_the_result` | fake: src/http_script.rs `NetModule::Script` | U | Graph's refusal reader has no unit test; the printing path has one. | `msgraph::client::refusal` fed a `MsgraphSendError::Api`; printing is src/refusal.rs `a_refusal_is_the_result` |
| src/msgraph/messages/list.rs | `a_listing_resumes_from_the_next_link_it_printed` | fake: src/http_script.rs `NetModule::Script` | U | `nextPage` lifted out of the page and the token sent back as is; the foreign link is refused by io-msgraph. | The output built from `next_page` (pure today) and the page; the origin half is io-msgraph tests/coroutines.rs `rejects_a_link_off_the_graph_origin` |
| src/msgraph/messages/list.rs | `a_refused_page_token_is_shown_redacted` | fake: src/http_script.rs `NetModule::Script` | U | The context `resume` adds shows the link with its query redacted. | A pure `resume_context(link) -> String` split out of `resume` |
| src/msgraph/client.rs | `a_missing_folder_is_coded` | fake: src/http_script.rs `NetModule::Script` | U | The resolver's order (id shape, path, well-known name) and its not-found code. | The decisions of `lookup_mailbox_id` split as `lookup_plan(mailbox) -> Vec<Lookup>` and `lookup_result(named, unknown) -> Result<String>` |
| src/msgraph/client.rs | `a_path_walks_only_the_folders_leading_to_it` | fake: src/http_script.rs `NetModule::Script` | U | Only the folders on the path are listed, a resolved path is cached. | A pure `leads_to(path, folder_path) -> bool` used by `list_folders_under`; the cache is a map insert |
| src/msgraph/client.rs | `a_path_two_folders_carry_is_refused` | fake: src/http_script.rs `NetModule::Script` | U | Two folders named by one path are refused naming both. | `lookup_result` |
| src/msgraph/client.rs | `a_role_is_asked_of_its_well_known_folder` | fake: src/http_script.rs `NetModule::Script` | U | A role falls back to its well-known name, a role the mailbox lacks gives none. | `well_known_name` (pure today) and `lookup_plan` |
| src/msgraph/backend.rs | `a_folder_counts_its_messages_not_its_items` | fake: src/http_script.rs `NetModule::Script` | U | The total comes from `$count`, the unread from the folder. | `count_requests` and `counts_from`, pure today |
| src/msgraph/backend.rs | `a_refused_count_leaves_the_folder_uncounted` | fake: src/http_script.rs `NetModule::Script` | U | A refused count part leaves the folder uncounted beside a `mailbox-unreadable` item error. | `counts_from` |
| src/msgraph/backend.rs | `an_uncounted_listing_asks_no_count` | fake: src/http_script.rs `NetModule::Script` | U | Without `--counts` no count is built. | `count_requests` under `with_counts`, `mailbox_from(.., false)` |
| src/msgraph/backend.rs | `a_folder_link_off_the_graph_origin_is_refused_unsent` | fake: src/http_script.rs `NetModule::Script` | D | `list_folders_under` pages through `msgraph_page_get`, which refuses the link unsent. | io-msgraph tests/coroutines.rs `rejects_a_link_off_the_graph_origin` |
| src/msgraph/backend.rs | `a_batch_resends_a_5xx_only_to_a_safe_method` | fake: src/http_script.rs `NetModule::Script` | P | The retry policy of `$batch` parts, run through the client. | `fn batch_rounds(requests, send: impl FnMut(&[MsgraphBatchRequest]) -> Result<Vec<MsgraphBatchResponse>>) -> Result<Vec<MsgraphBatchResponse>>` as Gmail's `batch_all`, with `is_retryable` (pure today) and the wait returned rather than slept |
| src/msgraph/backend.rs | `an_exactly_full_last_page_has_no_next` | fake: src/http_script.rs `NetModule::Script` | U | `$top` one past the page, `more` from the extra message. | A pure `envelope_window(page, page_size) -> (u32, Option<u32>)` and `page_cut` split out of `list_envelopes` |
| src/msgraph/backend.rs | `a_search_page_reads_one_message_past_it` | fake: src/http_script.rs `NetModule::Script` | U | A search follows the links to one message past its page. | `page_cut` and a link walk over a closure, as Gmail's `list_ids`, split out of `search_envelopes` |
| src/msgraph/backend.rs | `a_message_link_off_the_graph_origin_is_refused_unsent` | fake: src/http_script.rs `NetModule::Script` | D | `messages_next_page` goes through `msgraph_page_get`. | io-msgraph tests/coroutines.rs `rejects_a_link_off_the_graph_origin` |
| src/msgraph/backend.rs | `a_read_of_a_message_another_folder_holds_is_not_found` | fake: src/http_script.rs `NetModule::Script` | U | The folder check before `$value`, the bytes not fetched. | A pure `in_folder(parent_folder_id, mailbox, resolved) -> bool`, the `$select` a constant |
| src/msgraph/backend.rs | `a_read_of_an_unknown_id_is_not_found` | fake: src/http_script.rs `NetModule::Script` | U | A 404 on the lookup is `message-not-found`. | `read_error` (pure today) fed a 404 |
| src/msgraph/backend.rs | `a_create_of_an_existing_folder_is_a_duplicate` | fake: src/http_script.rs `NetModule::Script` | U | A 409 at the top and a namesake under the parent are duplicates, a top namesake under a parent is not. | `names_existing_folder` (pure today), a pure `holds_named(folders, name)` split out of `holds_child`, `existing_mailbox` |
| src/jmap/raw.rs | `a_query_keeps_what_the_server_sent` | fake: src/http_script.rs `NetModule::Script` | U | The query and get answers split into `list`, `notFound` and the rest. | A pure `split_list(responses) -> RawList` split out of `raw::query` |
| src/jmap/raw.rs | `a_vacation_response_get_names_its_capability` | fake: src/http_script.rs `NetModule::Script` | U | The capability a type is asked under. | A pure `capability_of(type_name) -> &str` |
| src/jmap/raw.rs | `a_get_with_body_values_keeps_the_emails_as_sent` | fake: src/http_script.rs `NetModule::Script` | U | Further arguments beside the ids, the emails kept as sent. | A pure `get_call(type_name, ids, args) -> Value` and `split_list` |
| src/jmap/raw.rs | `a_method_error_fails_the_listing` | fake: src/http_script.rs `NetModule::Script` | U | An `error` response is the method error. | `split_list` |
| src/jmap/raw.rs | `a_get_without_ids_asks_for_every_object` | fake: src/http_script.rs `NetModule::Script` | U | `ids` null, an identity under the submission capability. | `get_call`, `capability_of` |
| src/jmap/raw.rs | `a_create_keeps_what_the_server_set` | fake: src/http_script.rs `NetModule::Script` | U | `created` or `notCreated`, the states kept. | A pure `split_set(response, key) -> RawSet` split out of `raw::create` |
| src/jmap/client.rs | `blob_downloads_reuse_the_credential_and_the_connection` | fake: loopback peer in the test module | D | One connection per origin is io-jmap's and io-http's; the credential resolved once is `JmapClient::new`'s. | io-jmap tests/client.rs `requests_share_one_connection_per_origin`; the credential half, Q2 |
| src/jmap/client.rs | `a_silent_tls_peer_fails_the_connect_at_the_deadline` | fake: loopback peer in the test module | D | The host's connect deadline. | io-net-std tests/net.rs `a_silent_tls_server_fails_the_connect_within_the_deadline`; the view's deadlines, a new unit test of src/net.rs |
| src/jmap/client.rs | `a_silent_peer_fails_the_read_at_the_deadline` | fake: loopback peer in the test module | D | The host's read deadline. | io-net-std tests/net.rs `a_silent_peer_times_the_read_out` |
| src/jmap/client.rs | `a_peer_not_reading_fails_a_write_at_the_deadline` | fake: loopback peer in the test module | D | The host's write deadline. | io-net-std tests/net.rs `a_peer_not_reading_fails_a_large_write_within_the_deadline` |
| src/jmap/client.rs | `the_client_offers_the_configured_alpn_protocols_alone` | fake: loopback peer in the test module | U | The block's `alpn` reaches the HTTP state alone; the ClientHello is io-net-std's. | `JmapClient::open` setting `state.http.alpn`, asserted with no handshake; io-net-std tests/net.rs `implicit_tls_negotiates_the_asked_alpn` |
| src/jmap/backend.rs | `a_refused_submission_destroys_the_email_it_created` | fake: loopback JMAP server (`serve`) | O | The cleanup of a send whose submission is refused. | `JmapEmailSend` (Email/import unless the email exists, EmailSubmission/set, then Email/set destroy of the email it imported when the submission is refused), scenario: submission refused, the imported email destroyed |
| src/jmap/backend.rs | `a_refused_submission_keeps_an_existing_email` | fake: loopback JMAP server (`serve`) | O | Same policy, an existing email kept. | `JmapEmailSend`, scenario: submission of an existing email refused, no destroy |
| src/jmap/backend.rs | `a_read_of_an_unknown_id_is_not_found` | fake: loopback JMAP server (`serve`) | U | `notFound` of `Email/get` read as `message-not-found`. | The answer mapping of `get_message`, split as `email_found(list, not_found, id) -> Result<..>` |
| src/jmap/backend.rs | `a_create_of_an_existing_mailbox_is_a_duplicate` | fake: loopback JMAP server (`serve`) | U | `invalidProperties` on `name` is a duplicate only when a sibling holds the name. | A pure `is_duplicate(err, mailboxes, parent, name) -> bool` split out of `create_mailbox` |
| src/jmap/backend.rs | `a_read_of_an_email_another_mailbox_holds_is_not_found` | fake: loopback JMAP server (`serve`) | U | The `mailboxIds` check and the properties asked. | A pure `holds(mailbox_ids, mailbox, resolved) -> bool`, the property list a constant |
| src/jmap/backend.rs | `a_blob_id_fills_the_download_url_encoded` | fake: loopback JMAP server (`serve`) | D | The template is filled by io-jmap's `resolve_download_url`. | io-jmap tests/rfc8620.rs `templates_leave_no_variable_and_encode_ids` |
| src/jmap/backend.rs | `a_listing_asks_for_the_newest_first` | fake: loopback JMAP server (`serve`) | U | The `Email/query` sort argument. | The query arguments of `list_envelopes`, split as `envelope_query_args(..) -> JmapEmailQueryArgs` |
| src/jmap/backend.rs | `an_email_get_reports_each_id_not_found` | fake: loopback JMAP server (`serve`) | U | `notFound` becomes item errors with the noun's code. | `not_found_errors` (pure today) with each command's code, one table test for the five `get` commands |
| src/jmap/backend.rs | `a_mailbox_get_reports_each_id_not_found` | fake: loopback JMAP server (`serve`) | U | Same, `mailbox-not-found`. | `not_found_errors` |
| src/jmap/backend.rs | `a_thread_get_reports_each_id_not_found` | fake: loopback JMAP server (`serve`) | U | Same, `thread-not-found`. | `not_found_errors` |
| src/jmap/backend.rs | `an_identity_get_reports_each_id_not_found` | fake: loopback JMAP server (`serve`) | U | Same, `identity-not-found`. | `not_found_errors` |
| src/jmap/backend.rs | `a_submission_get_reports_each_id_not_found` | fake: loopback JMAP server (`serve`) | U | Same, `submission-not-found`. | `not_found_errors` |
| src/jmap/backend.rs | `a_failed_destroy_keeps_the_refusal` | fake: loopback JMAP server (`serve`) | O | The refusal outlives a cleanup that fails. | `JmapEmailSend`, scenario: submission refused then destroy failing, the submission refusal is the result |
| src/jmap/backend.rs | `a_destroy_applied_in_part_names_both_halves` | fake: loopback JMAP server (`serve`) | U | Destroyed ids beside the item errors of the rest. | The `Email/set` mapping of `JmapEmailDestroyCommand`, split as `destroy_outcome(set) -> Outcome<Vec<String>>`, `item_error` pure today |
| src/jmap/backend.rs | `a_method_error_is_the_result` | fake: loopback JMAP server (`serve`) | U | The refusal shape of a method error; error.rs tests codes only. | `jmap::error::refusal` fed a `JmapMethodError` |
| src/jmap/backend.rs | `a_refused_create_is_the_result` | fake: loopback JMAP server (`serve`) | U | A set error read as a refusal with its code. | `jmap::error::refusal` fed a set error |
| src/jmap/backend.rs | `a_request_refused_whole_is_the_result` | fake: loopback JMAP server (`serve`) | U | An RFC 8620 section 3.6.1 problem read as a refusal. | `request_refusal` (pure today) fed a `JmapRequestError` |
| src/jmap/backend.rs | `a_missing_mailbox_is_coded` | fake: loopback JMAP server (`serve`) | U | A value no mailbox carries is `mailbox-not-found`. | `resolve_listed(index, mailbox)` split out of `JmapClient::resolve_mailbox_id` |
| src/imap/client.rs | `a_silent_tls_peer_fails_the_connect_at_the_read_deadline` | fake: loopback IMAP server | D | The host's connect deadline. | io-net-std tests/net.rs `a_silent_tls_server_fails_the_connect_within_the_deadline` |
| src/imap/client.rs | `a_silent_peer_fails_the_read_at_the_read_deadline` | fake: loopback IMAP server | D | The host's read deadline on the greeting. | io-net-std tests/net.rs `a_silent_peer_times_the_read_out` |
| src/imap/client.rs | `a_peer_not_reading_fails_a_write_at_the_read_deadline` | fake: loopback IMAP server | D | The host's write deadline on an `APPEND`. | io-net-std tests/net.rs `a_peer_not_reading_fails_a_large_write_within_the_deadline` |
| src/imap/client.rs | `a_command_after_a_lost_connection_is_refused_unwritten` | fake: loopback IMAP server | D | io-imap's session refuses a command after a lost connection. | io-imap tests/client.rs `a_lost_session_refuses_every_command_unwritten`, `connection_is_lost_mid_response` |
| src/imap/envelope/thread.rs | `a_long_thread_listing_fetches_in_chunks` | fake: loopback IMAP server | U | The UID sets of the `FETCH` commands. | A pure `fetch_sets(ids) -> Vec<SequenceSet>` split out of `fetch_envelopes` |
| src/imap/backend.rs | `an_instant_keeps_the_messages_on_its_side` | fake: loopback IMAP server | U | The fetched dates rechecked against the instant. | The filter of `outside_instants`, split as `outside(envelopes, instants) -> Vec<u32>` |
| src/imap/backend.rs | `a_listing_counts_the_mailbox_from_its_select` | fake: loopback IMAP server | U | The total is the `EXISTS` of the `SELECT`. | `compute_window` (pure today) and the pairing of `list_envelopes_counted` |
| src/imap/backend.rs | `a_create_of_an_existing_mailbox_is_a_duplicate` | fake: loopback IMAP server | U | `ALREADYEXISTS`, or an uncoded `NO` on a listed mailbox, is a duplicate. | A pure `create_refusal_code(code, listed) -> Option<ErrorCode>` split out of `create_refusal` |
| src/imap/backend.rs | `a_page_reaching_the_last_message_has_no_next` | fake: loopback IMAP server | U | `more` from `EXISTS` and the window. | `compute_window` |
| src/imap/backend.rs | `a_keepalive_sends_noop` | fake: loopback IMAP server | D | `keep_alive` is one `NOOP`. | io-imap tests/rfc3501.rs `noop_ok` |
| src/imap/backend.rs | `a_keepalive_on_a_closed_connection_fails` | fake: loopback IMAP server | D | A closed connection fails the `NOOP`; the session's rebuild is tested. | io-imap tests/client.rs `connection_is_lost_on_eof_bye_and_host_error`, src/session.rs `a_kept_client_is_built_once_and_rebuilt_after_a_failure` |
| src/imap/backend.rs | `a_valid_copyuid_answers_the_copy_fallback_move` | fake: loopback IMAP server | O | `COPYUID` names the copied UIDs: no `SEARCH`, `STORE` and `EXPUNGE` on them. | `ImapMessageMove` (UID MOVE under MOVE; else `ImapMessageCopy`, UID STORE +FLAGS (\Deleted), UID EXPUNGE under UIDPLUS; onto its own mailbox a UID SEARCH alone), scenario: no MOVE, a valid COPYUID, no SEARCH, STORE and UID EXPUNGE on the copied UIDs |
| src/imap/backend.rs | `a_uidvalidity_zero_copyuid_answers_the_copy_fallback_move` | fake: loopback IMAP server | O | A `COPYUID` with UIDVALIDITY 0 counts as valid; its parse is io-imap's. | `ImapMessageMove`, scenario: COPYUID with UIDVALIDITY 0 taken as valid; its parse is io-imap src/rfc3501/copy.rs `lenient_copyuid_takes_only_uidvalidity_zero` |
| src/imap/backend.rs | `an_unreadable_copyuid_still_completes_the_move` | fake: loopback IMAP server | O | An unreadable `COPYUID` falls back to a `SEARCH`. | `ImapMessageMove`, scenario: unreadable COPYUID, UID SEARCH then STORE and UID EXPUNGE |
| src/imap/backend.rs | `no_copyuid_from_a_uidplus_server_is_a_message_not_found` | fake: loopback IMAP server | O | A UIDPLUS server answering no `COPYUID` copied nothing. | `ImapMessageMove`, scenario: UIDPLUS answering no COPYUID, nothing stored, the ids not found |
| src/imap/backend.rs | `without_uidplus_the_source_tells_what_was_copied` | fake: loopback IMAP server | O | Without UIDPLUS the source's UIDs tell what was copied. | `ImapMessageMove`, scenario: no UIDPLUS, UID SEARCH of the source, STORE, no UID EXPUNGE |
| src/imap/backend.rs | `a_move_without_copyuid_counts_the_messages_present` | fake: loopback IMAP server | O | A `MOVE` counts the UIDs present. | `ImapMessageMove`, scenario: UID MOVE answered without COPYUID, the count from the UIDs present |
| src/imap/backend.rs | `a_move_onto_its_own_mailbox_changes_nothing` | fake: loopback IMAP server | O | A move onto its own mailbox only looks the UIDs up. | `ImapMessageMove`, scenario: same mailbox, UID SEARCH alone |
| src/imap/backend.rs | `a_copy_counts_what_was_copied` | fake: loopback IMAP server | O | A copy's count from `COPYUID` or the source. | `ImapMessageCopy` (UID COPY, then UID SEARCH UID of the set when no readable COPYUID names the copies), scenarios: COPYUID valid (no SEARCH), COPYUID missing (UID SEARCH) |
| src/imap/backend.rs | `a_trash_delete_counts_the_messages_present` | fake: loopback IMAP server | O | A delete searches, then expunges the UIDs found. | `ImapMessageDelete` (UID SEARCH UID of the set, UID STORE +FLAGS (\Deleted), UID EXPUNGE of the UIDs found under UIDPLUS, EXPUNGE otherwise), scenario: the UIDs found expunged, the rest not found |
| src/imap/backend.rs | `a_trash_delete_finding_nothing_still_says_how_it_deletes` | fake: loopback IMAP server | O | A UIDPLUS delete finding nothing still says it removes (#814). | `ImapMessageDelete`, scenario: nothing found, no STORE nor EXPUNGE, the receipt still saying it removes (#814) |
| src/imap/backend.rs | `a_flag_on_an_unknown_uid_is_an_item_error` | fake: loopback IMAP server | U | A UID neither echoed nor found is an item error. | `found_uids` over the echoed and searched UIDs, split out of `stored_uids` |
| src/imap/backend.rs | `a_refused_status_is_an_unreadable_mailbox` | fake: loopback IMAP server | U | A refused `STATUS` lists the mailbox uncounted beside its error. | `unreadable_mailbox` (pure today) and the status step of `list_mailboxes`, split as `status_result(mailbox, result) -> Option<ItemError>` |
| src/imap/backend.rs | `a_line_decoded_in_part_lists_its_message_beside_its_error` | fake: loopback IMAP server | U | Per-line decode failures become item errors. | `fetched_messages` (pure today) fed io-imap's `FetchData` |
| src/imap/backend.rs | `reading_an_undecodable_answer_is_unreadable` | fake: loopback IMAP server | U | A read whose answer holds no message but an undecodable line is unreadable. | `fetched_messages` and the read's mapping, split as `read_outcome(fetched, uid, mailbox)` |
| src/imap/backend.rs | `reading_an_unknown_id_names_it_and_the_mailbox` | fake: loopback IMAP server | U | A read finding nothing names the id and the mailbox. | `read_outcome` |
| src/imap/backend.rs | `reading_resolves_a_mailbox_role` | fake: loopback IMAP server | D | A role resolves to the mailbox its special-use attribute marks. | src/imap/backend.rs `a_special_use_attribute_gives_the_role`, src/unified/email/mailbox.rs `index_resolves_ids_then_names_then_roles` |
| src/imap/backend.rs | `thread_support_follows_the_advertised_algorithms` | fake: loopback IMAP server | U | `THREAD=` capabilities decide the algorithms. | `supports_thread` as a pure function of the capability list |
| src/smtp/client.rs | `a_silent_tls_peer_fails_the_connect_at_the_read_deadline` | fake: loopback SMTP peer | D | The host's connect deadline. | io-net-std tests/net.rs `a_silent_tls_server_fails_the_connect_within_the_deadline` |
| src/smtp/client.rs | `a_silent_peer_fails_the_read_at_the_read_deadline` | fake: loopback SMTP peer | D | The host's read deadline on the greeting. | io-net-std tests/net.rs `a_silent_peer_times_the_read_out` |
| src/smtp/client.rs | `a_peer_not_reading_fails_a_write_at_the_read_deadline` | fake: loopback SMTP peer | D | The write deadline on `DATA`, the connection then lost. | io-net-std tests/net.rs `a_peer_not_reading_fails_a_large_write_within_the_deadline`, io-smtp tests/client.rs `the_connection_is_lost_mid_reply_only` |
| src/smtp/client.rs | `a_command_after_a_lost_connection_is_refused_unwritten` | fake: loopback SMTP peer | D | io-smtp's session refuses a command after a lost connection. | io-smtp tests/client.rs `a_command_after_a_lost_connection_is_refused_unwritten` |
| src/sieve/client.rs | `a_silent_tls_peer_fails_the_connect_at_the_read_deadline` | fake: loopback ManageSieve peer | D | The host's connect deadline. | io-net-std tests/net.rs `a_silent_tls_server_fails_the_connect_within_the_deadline` |
| src/sieve/client.rs | `a_silent_peer_fails_the_read_at_the_read_deadline` | fake: loopback ManageSieve peer | D | A read past the deadline, then the next command refused. | io-net-std tests/net.rs `a_silent_peer_times_the_read_out`, io-managesieve tests/client.rs `a_timed_out_response_answers_no_later_command` |
| src/sieve/client.rs | `a_peer_not_reading_fails_a_write_at_the_read_deadline` | fake: loopback ManageSieve peer | D | The write deadline on `PUTSCRIPT`, the connection then lost. | io-net-std tests/net.rs `a_peer_not_reading_fails_a_large_write_within_the_deadline`, io-managesieve tests/client.rs `the_connection_is_lost_out_of_step_or_closed_only` |
| src/sieve/client.rs | `a_command_after_a_lost_connection_is_refused_unwritten` | fake: loopback ManageSieve peer | D | io-managesieve's session refuses a command after a lost connection. | io-managesieve tests/client.rs `the_connection_is_lost_out_of_step_or_closed_only` |
| src/sieve/deactivate.rs | `the_script_active_before_is_printed` | fake: loopback ManageSieve peer | O | The active script is read before the deactivation and printed. | `SieveScriptDeactivate` (LISTSCRIPTS, then SETACTIVE ""), scenario: the script listed active before SETACTIVE is the result; `active_script(scripts)` pure inside |
| src/unified/client.rs | `a_send_reuses_the_credential_the_storage_resolved` | fake: loopback IMAP and SMTP servers | U | The SMTP credential comes from the resolver the IMAP block filled, its command run once. | The credential step of `EmailClient::new` split from the session opening, Q2 |
| src/unified/client.rs | `the_smtp_proxy_password_command_runs_at_the_send` | fake: loopback IMAP and SMTP servers | U | The SMTP proxy's secret is resolved at the send, never when the storage opens. | The SMTP profile built at the send (`profile_add`), split as `smtp_profile(config, secrets)`, Q2 |
| src/unified/client.rs | `a_send_whose_credential_command_fails_says_so_as_the_resolver_does` | fake: loopback IMAP and SMTP servers | U | A failing secret command at the send reads as the resolver says, the output kept out. | The send's credential step and pimalaya-config's resolver error, Q2 |
| src/unified/client.rs | `a_copy_losing_the_connection_leaves_the_session_lost` | fake: loopback IMAP and SMTP servers | P | A copy losing the IMAP connection marks the session lost so it is rebuilt. | `fn copy_failure(err: &ImapClientError) -> (SentCopy, bool)`, the lost flag from `is_connection_lost`; the rebuild is src/session.rs `a_kept_client_is_built_once_and_rebuilt_after_a_failure` |

## The tests/ tests

| File | Test | Via | Cat. | Reason | Target |
| --- | --- | --- | --- | --- | --- |
| tests/google.rs | `the_accounts_load` | binary on local files | I | Loads the suite's accounts offline, required by cairn/spec/packaging.md (Live provider suites). | Keep, required by cairn/spec/packaging.md (Live provider suites) |
| tests/google.rs | `gmail_account_check_refused` | account: Google (pimalaya.org) | I | The Gmail API on a made-up token. | Keep, CI live job |
| tests/google.rs | `gmail_envelope_list_refused` | account: Google (pimalaya.org) | I | Same, `envelope list`. | Keep, CI live job |
| tests/google.rs | `imap_account_check_refused` | account: Google (pimalaya.org) | I | Gmail IMAP on a made-up token. | Keep, CI live job |
| tests/google.rs | `imap_envelope_list_refused` | account: Google (pimalaya.org) | I | Same, `envelope list`. | Keep, CI live job |
| tests/google.rs | `gmail_account_check` | account: Google (pimalaya.org) | I | The test Workspace through the Gmail API. | Keep, CI live job |
| tests/google.rs | `gmail_mailbox_list` | account: Google (pimalaya.org) | I | Same, `mailbox list`. | Keep, CI live job |
| tests/google.rs | `gmail_envelope_list` | account: Google (pimalaya.org) | I | Same, `envelope list`. | Keep, CI live job |
| tests/google.rs | `gmail_writes` | account: Google (pimalaya.org) | I | Throwaway labels and message, flagged, moved, trashed, deleted. | Keep, CI live job |
| tests/google.rs | `imap_account_check` | account: Google (pimalaya.org) | I | The test Workspace over IMAP. | Keep, CI live job |
| tests/google.rs | `imap_mailbox_list` | account: Google (pimalaya.org) | I | Same, `mailbox list`. | Keep, CI live job |
| tests/google.rs | `imap_envelope_list` | account: Google (pimalaya.org) | I | Same, `envelope list`. | Keep, CI live job |
| tests/microsoft.rs | `the_accounts_load` | binary on local files | I | Loads the suite's accounts offline, required by the spec. | Keep, required by cairn/spec/packaging.md (Live provider suites) |
| tests/microsoft.rs | `graph_account_check_refused` | account: Microsoft | I | Graph on a made-up token. | Keep, CI live job |
| tests/microsoft.rs | `graph_envelope_list_refused` | account: Microsoft | I | Same, `envelope list`. | Keep, CI live job |
| tests/microsoft.rs | `imap_smtp_account_check_refused` | account: Microsoft | I | Outlook IMAP and SMTP on a made-up token. | Keep, CI live job |
| tests/microsoft.rs | `imap_envelope_list_refused` | account: Microsoft | I | Same, `envelope list`. | Keep, CI live job |
| tests/microsoft.rs | `graph_account_check` | account: Microsoft | I | The test tenant through Graph. | Keep, CI live job |
| tests/microsoft.rs | `graph_mailbox_list` | account: Microsoft | I | Same, `mailbox list`. | Keep, CI live job |
| tests/microsoft.rs | `graph_envelope_list` | account: Microsoft | I | Same, `envelope list`. | Keep, CI live job |
| tests/microsoft.rs | `graph_writes` | account: Microsoft | I | Throwaway folders and message through Graph. | Keep, CI live job |
| tests/microsoft.rs | `imap_account_check` | account: Microsoft | I | The test tenant over IMAP. | Keep, CI live job |
| tests/microsoft.rs | `imap_mailbox_list` | account: Microsoft | I | Same, `mailbox list`. | Keep, CI live job |
| tests/microsoft.rs | `imap_envelope_list` | account: Microsoft | I | Same, `envelope list`. | Keep, CI live job |
| tests/fastmail.rs | `the_account_loads` | binary on local files | I | Loads the suite's account offline, required by the spec. | Keep, required by cairn/spec/packaging.md (Live provider suites) |
| tests/fastmail.rs | `jmap_account_check_refused` | account: Fastmail (made-up token) | I | Fastmail JMAP on a made-up token. | Keep, CI live job |
| tests/fastmail.rs | `jmap_envelope_list_refused` | account: Fastmail (made-up token) | I | Same, `envelope list`. | Keep, CI live job |
| tests/command_refusals.rs | `a_refused_imap_command_prints_its_completion` | fake: loopback IMAP and ManageSieve servers | D | Each `imap` command's `NO` read as its completion; the reader is unit-tested. | src/imap/outcome.rs `a_tagged_no_reads_as_a_refusal`, `a_refused_lsub_reads_as_a_refusal`; the per-command wiring, Q3 |
| tests/command_refusals.rs | `an_imap_command_answered_bad_prints_its_completion` | fake: loopback IMAP and ManageSieve servers | U | A `BAD` read as a refusal under its status. | The reader of src/imap/outcome.rs fed `StatusKind::Bad` |
| tests/command_refusals.rs | `an_imap_failure_that_is_no_refusal_stays_the_failure` | fake: loopback IMAP and ManageSieve servers | U | A `BYE`, and the `SEARCH` a client-side sort runs, stay failures. | The reader of src/imap/outcome.rs fed those errors |
| tests/command_refusals.rs | `a_refused_sieve_command_prints_its_completion` | fake: loopback IMAP and ManageSieve servers | D | Each `sieve` command's `NO`; one dispatch point (src/sieve/cli.rs:71) and a tested reader. | src/sieve/outcome.rs `a_refused_command_prints_its_completion` |
| tests/command_refusals.rs | `a_sieve_command_answered_bye_prints_its_completion` | fake: loopback IMAP and ManageSieve servers | U | A `BYE` read as a refusal. | The reader of src/sieve/outcome.rs fed a `BYE` |
| tests/command_refusals.rs | `a_sieve_failure_that_is_no_refusal_stays_the_failure` | fake: loopback IMAP and ManageSieve servers | U | A `GETSCRIPT` answered `OK` without a script stays the failure. | The reader of src/sieve/outcome.rs fed that error |
| tests/imap_message_id.rs | `a_message_id_search_sends_the_bracketed_id` | fake: loopback IMAP server | U | `mid:` sends the bracketed id, bracketed or not in the query. | `message_id_key` (pure today); src/imap/backend.rs `a_message_id_is_a_header_key_rechecked_on_the_root_chain` covers the bracketed form only |
| tests/imap_message_id.rs | `an_appended_uid_is_found_by_the_bracketed_id` | fake: loopback IMAP server | U | An `APPEND` without `APPENDUID` searches the bracketed id. | The search key of `appended_uid`, `message_id_key` |
| tests/imap_send_copy.rs | `a_sent_copy_is_filed_on_the_storage_session` | fake: loopback IMAP server and SMTP sink | O | The copy appended `\Seen`, its UID from `APPENDUID`, on the storage's session. | `EmailMessageSend` (SMTP send; then on the storage session APPEND (\Seen) to the Sent mailbox, the UID from APPENDUID or UID SEARCH HEADER Message-ID; a reply then UID STORE +FLAGS (\Answered) on its source), scenario: APPENDUID answered, one IMAP session, the copy \Seen |
| tests/imap_send_copy.rs | `a_copy_without_appenduid_is_found_by_its_message_id` | fake: loopback IMAP server and SMTP sink | O | Without `APPENDUID` the UID is searched by `Message-ID`. | `EmailMessageSend`, scenario: no APPENDUID, UID SEARCH HEADER Message-ID |
| tests/imap_send_copy.rs | `a_filed_copy_whose_uid_lookup_fails_is_saved_without_an_id` | fake: loopback IMAP server and SMTP sink | O | A filed copy whose lookup fails is saved under no id. | `EmailMessageSend`, scenario: the lookup failing, the copy saved under no id |
| tests/imap_send_copy.rs | `a_copy_to_a_missing_mailbox_is_an_item_error_coded` | fake: loopback IMAP server and SMTP sink | D | The same receipt as missing_mailbox's. | tests/missing_mailbox.rs `a_copy_to_a_missing_mailbox_is_coded` (itself U below) |
| tests/imap_send_copy.rs | `a_refused_send_files_no_copy` | fake: loopback IMAP server and SMTP sink | O | A refused send files nothing. | `EmailMessageSend`, scenario: SMTP refusing, no APPEND |
| tests/imap_send_copy.rs | `no_save_files_no_copy` | fake: loopback IMAP server and SMTP sink | U | `--no-save` files nothing. | The save decision of the send (`--save`, `--no-save`, `message.send.save-copy`) |
| tests/missing_mailbox.rs | `a_missing_mailbox_is_coded` | fake: loopback IMAP server and SMTP sink | U | `NONEXISTENT`, `TRYCREATE` or a plain `NO` on an unlisted mailbox is `mailbox-not-found`. | `names_no_mailbox` and `missing_mailbox` (pure today) and the `LIST` after a plain `NO`, split as `missing_code(code, listed) -> Option<ErrorCode>` |
| tests/missing_mailbox.rs | `a_copy_to_a_missing_mailbox_is_coded` | fake: loopback IMAP server and SMTP sink | U | A send's copy to a missing mailbox is an item error of the receipt. | `missing_code` and the receipt builder |
| tests/missing_mailbox.rs | `a_listed_mailbox_keeps_the_refusal` | fake: loopback IMAP server and SMTP sink | U | A plain `NO` on a listed mailbox stays uncoded; a success lists nothing. | `missing_code` |
| tests/refusal.rs | `a_one_shot_refusal_is_coded` | fake: loopback IMAP server | D | `NOPERM` and `OVERQUOTA` coded through the context. | src/imap/client.rs `a_refusal_naming_its_reason_is_coded` |
| tests/refusal.rs | `a_refused_repl_line_is_coded` | fake: loopback IMAP server | D | A REPL line carries its code. | src/imap/client.rs `a_refusal_naming_its_reason_is_coded`, tests/repl.rs `a_read_of_an_unknown_id_is_coded_and_the_session_goes_on` |
| tests/refusal.rs | `a_refused_mcp_call_is_coded` | fake: loopback IMAP server | D | An MCP call carries its code. | src/imap/client.rs `a_refusal_naming_its_reason_is_coded`, tests/mcp.rs `a_failing_command_carries_its_code_and_the_server_goes_on` |
| tests/send_outcome.rs | `a_copy_refused_after_the_send_is_an_item_error` | fake: loopback SMTP server | O | A copy refused after the send is an item error of the receipt, exit 3. | `EmailMessageSend`, scenario: APPEND refused after the send, an item error of the receipt; the receipt builder pure beside it |
| tests/send_outcome.rs | `a_reply_whose_source_is_not_flagged_prints_one_receipt` | fake: loopback SMTP server | O | A failed `\Answered` on the source is one item error of the receipt. | `EmailMessageSend`, scenario: a reply whose \Answered STORE fails, one receipt with one item error |
| tests/send_outcome.rs | `a_refused_smtp_send_is_the_result` | fake: loopback SMTP server | U | A refused `RCPT TO` is the result of `smtp send`, its reply kept. | The outcome rows of src/smtp/send.rs fed io-smtp's refusal |
| tests/send_outcome.rs | `an_mcp_send_files_no_copy_unless_writes_are_allowed` | fake: loopback SMTP server | U | An MCP send keeps a copy only under `--allow-write`. | The MCP server's save decision in src/mcp.rs, split as `send_save(allow_write, configured) -> Option<..>` |
| tests/send_outcome.rs | `a_refused_recipient_fails_message_send_coded` | fake: loopback SMTP server | D | A refused recipient is `recipient-refused`. | src/smtp/backend.rs `a_refused_recipient_is_coded_and_named` |
| tests/tls_cert.rs | `a_missing_certificate_is_named` | fake: loopback stub listener | I | An unreadable certificate is refused naming its path before any socket. | Keep; drop the stub listener (tests/tls_cert.rs:21-26) and point `imap.server` at port 1, the refusal coming before any socket |
| tests/account.rs | `an_unknown_account_name_is_coded_account_missing` | binary on local files | I | The binary on a configuration alone: account resolution code. | Keep |
| tests/account.rs | `the_name_default_is_a_name_like_any_other` | binary on local files | I | Same. | Keep |
| tests/account.rs | `no_account_marked_default_is_coded_account_default_missing` | binary on local files | I | Same. | Keep |
| tests/account.rs | `several_accounts_marked_default_are_coded_account_default_several` | binary on local files | I | Same. | Keep |
| tests/account.rs | `a_unified_command_over_a_backend_left_out_is_backend_not_built` | binary on local files | I | A reduced build refusing a backend it left out. | Keep |
| tests/account.rs | `a_backend_flag_naming_a_backend_left_out_is_backend_not_built` | binary on local files | I | Same, under `--backend`. | Keep |
| tests/account.rs | `account_list_splits_the_declared_backends_by_build` | binary on local files | I | `account list` splits the backends by build. | Keep |
| tests/account.rs | `an_account_check_names_the_trust_of_each_transport` | binary on local files, OS refusing port 1 | I | The TLS rows of `account check`; the connects to port 1 fail and are not the point. | Keep: the binary on a configuration, the connects refused by the OS on port 1; `tls_check` unit tests beside it optional |
| tests/account.rs | `an_account_check_names_no_tls_over_a_cleartext_connection` | binary on local files, OS refusing port 1 | I | Same, a cleartext connection naming no TLS. | Keep, same |
| tests/account_capability.rs | `each_capability_names_the_backend_serving_it` | binary on local files | I | `account capability` on a Maildir and a JMAP block never reached. | Keep |
| tests/account_capability.rs | `a_backend_filter_shows_the_account_under_it` | binary on local files | I | Same, under a backend filter. | Keep, required by cairn/spec/packaging.md (Live provider suites) |
| tests/account_capability.rs | `a_maildir_keeps_keywords_only_with_dovecot_keywords_on` | binary on local files | I | Same, the keyword capability. | Keep |
| tests/capability.rs | `gmail_refuses_answered_rather_than_report_it_done` | binary on local files | I | A unified verb refused before connecting (failing token command). | Keep |
| tests/capability.rs | `graph_refuses_adding_a_message` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `gmail_refuses_adding_a_message_with_a_flag_it_cannot_keep` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `graph_lets_a_send_keep_its_own_copy` | binary on local files | I | Same, the send going on to fail on the token. | Keep |
| tests/capability.rs | `graph_refuses_a_send_keeping_no_copy` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `a_send_only_account_refuses_the_storage_verbs` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `imap_refuses_an_attachment_clause_before_connecting` | binary on local files | I | Same, a search clause. | Keep |
| tests/capability.rs | `jmap_refuses_a_message_id_clause_before_connecting` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `graph_refuses_an_instant_before_connecting` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `a_backend_filter_narrows_the_resolution` | binary on local files | I | Same, under a backend filter. | Keep |
| tests/capability.rs | `a_backend_filter_naming_an_absent_block_is_a_missing_capability` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `graph_refuses_a_junk_mark_it_does_not_have` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `imap_refuses_the_auto_reply_and_names_sieve` | binary on local files | I | Same. | Keep |
| tests/capability.rs | `a_send_only_account_refuses_a_mailbox_creation` | binary on local files | I | Same. | Keep |
| tests/docs.rs | `a_module_header_paragraph_holds_four_lines_at_most` | source files, no binary | K | A lint of the `//!` paragraphs of src/, no binary. | A lint of src/ or the README, no production code run: Q1 |
| tests/docs.rs | `an_item_doc_holds_a_summary_and_three_lines_at_most` | source files, no binary | K | A lint of the `///` blocks of src/. | A lint of src/ or the README, no production code run: Q1 |
| tests/docs.rs | `the_readme_features_are_eight_short_bullets_at_most` | source files, no binary | K | A lint of the README. | A lint of src/ or the README, no production code run: Q1 |
| tests/docs.rs | `the_readme_sections_follow_the_cli_order` | source files, no binary | K | A lint of the README against the CLI. | A lint of src/ or the README, no production code run: Q1 |
| tests/docs.rs | `the_readme_header_block_prints_what_it_shows` | binary on local files | I | Runs the README's header commands. | Keep |
| tests/early_refusal.rs | `a_value_the_command_refuses_is_refused_before_the_session` | binary on local files | I | A value refused before the secret command and the session. | Keep |
| tests/early_refusal.rs | `a_request_off_its_api_is_refused_before_the_session` | binary on local files | I | A request URL off its API refused before the session. | Keep |
| tests/envelope_search.rs | `new_clauses_select_their_messages` | binary on local files | I | `envelope search` on a Maildir. | Keep |
| tests/envelope_search.rs | `a_malformed_query_is_refused_with_its_code` | binary on local files | I | Same, a malformed query. | Keep |
| tests/envelope_search.rs | `a_reserved_form_is_refused_with_its_code` | binary on local files | I | Same, a reserved form. | Keep |
| tests/exit.rs | `a_refused_command_line_under_json_prints_the_usage_failure_object` | binary on local files | I | The exit contract on a refused command line. | Keep |
| tests/exit.rs | `a_refused_command_line_without_json_is_clap_rendering_on_stderr` | binary on local files | I | Same, without `--json`. | Keep |
| tests/exit.rs | `a_json_word_after_the_separator_leaves_the_refusal_on_stderr` | binary on local files | I | Same, `--json` after `--`. | Keep |
| tests/exit.rs | `a_failed_account_check_prints_its_report_and_exits_3` | binary on local files | I | Exit 3 of a failed `account check` on local backends. | Keep |
| tests/exit.rs | `a_write_with_an_unknown_id_prints_its_errors_and_exits_3` | binary on local files | I | Exit 3 of a write naming an unknown id on a Maildir. | Keep |
| tests/first_run.rs | `a_bare_invocation_prints_the_help_when_a_configuration_exists` | binary on local files | I | A bare run with a configuration. | Keep |
| tests/first_run.rs | `a_bare_invocation_prints_the_help_over_a_broken_configuration` | binary on local files | I | Same, a broken one. | Keep |
| tests/first_run.rs | `a_bare_invocation_without_configuration_names_the_missing_path` | binary on local files | I | Same, none. | Keep |
| tests/first_run.rs | `a_bare_invocation_under_json_is_refused_as_usage_invalid` | binary on local files | I | Same, under `--json`. | Keep |
| tests/first_run.rs | `a_json_caller_gets_the_missing_configuration_as_the_failure_object` | binary on local files | I | A JSON caller without configuration. | Keep |
| tests/first_run.rs | `an_mcp_server_missing_its_configuration_leaves_stdout_empty` | binary on local files | I | An MCP server without configuration. | Keep |
| tests/json_schema.rs | `every_schema_id_names_the_v3_contract` | binary on local files | I | The schemas the binary writes. | Keep |
| tests/json_schema.rs | `jmap_email_read_prints_raw_emails_and_errors` | binary on local files | I | One schema's shape. | Keep |
| tests/json_schema.rs | `pimdir_tag_flags_are_nullable` | binary on local files | I | Same. | Keep |
| tests/json_schema.rs | `sieve_deactivate_prints_the_script_active_before` | binary on local files | I | Same. | Keep |
| tests/json_schema.rs | `pimdir_thread_prints_errors` | binary on local files | I | Same. | Keep |
| tests/json_schema.rs | `imap_thread_flags_are_wire_strings` | binary on local files | I | Same. | Keep |
| tests/local_stores.rs | `a_maildir_role_alias_spelled_with_a_slash_marks_the_role` | binary on local files | I | Maildir commands on a throwaway store. | Keep |
| tests/local_stores.rs | `a_raw_maildir_create_refuses_a_blank_or_control_name` | binary on local files | I | Same. | Keep |
| tests/local_stores.rs | `a_maildirpp_rename_and_raw_delete_take_the_children_along` | binary on local files | I | Same. | Keep |
| tests/local_stores.rs | `a_raw_maildir_move_within_one_folder_changes_nothing` | binary on local files | I | Same. | Keep |
| tests/local_stores.rs | `an_unsearchable_maildir_names_the_permission_error` | binary on local files | I | Same. | Keep |
| tests/local_stores.rs | `a_directory_spool_is_left_out_of_the_listing` | binary on local files | I | mbox commands on a throwaway store. | Keep |
| tests/local_stores.rs | `a_file_that_is_no_mbox_is_refused_and_a_missing_one_coded` | binary on local files | I | Same. | Keep |
| tests/local_stores.rs | `raw_mbox_writes_refuse_a_set_holding_an_unknown_id` | binary on local files | I | Same. | Keep |
| tests/local_stores.rs | `a_flag_set_keeps_the_thunderbird_keys_in_step` | binary on local files | I | Same. | Keep |
| tests/local_stores.rs | `a_page_reaching_the_last_message_names_no_next_page` | binary on local files | I | Maildir and mbox paging. | Keep |
| tests/local_stores.rs | `a_bad_page_token_is_coded_and_conflicts_with_a_page_number` | binary on local files | I | Same, a bad token. | Keep |
| tests/local_stores.rs | `a_message_holding_no_header_field_is_an_item_error` | binary on local files | I | Maildir and mbox listings. | Keep |
| tests/local_stores.rs | `a_read_carries_its_id_and_an_unknown_one_is_not_found` | binary on local files | I | Maildir and mbox reads. | Keep |
| tests/local_stores.rs | `an_mbox_move_onto_its_own_file_changes_nothing` | binary on local files | I | mbox move. | Keep |
| tests/local_stores.rs | `an_mbox_inbox_without_a_spool_is_not_found` | binary on local files | I | mbox inbox. | Keep |
| tests/local_stores.rs | `an_mbox_flag_set_without_a_flag_is_refused` | binary on local files | I | mbox flag set. | Keep |
| tests/local_stores.rs | `a_mailbox_created_twice_is_a_duplicate` | binary on local files | I | Maildir and mbox create. | Keep |
| tests/local_stores.rs | `an_attachment_download_checks_its_ids_first_and_cuts_long_names` | binary on local files | I | Attachment download on a Maildir. | Keep |
| tests/mailbox.rs | `a_mailbox_is_created_renamed_under_its_parent_and_deleted` | binary on local files | I | Unified mailbox writes on a Maildir. | Keep |
| tests/mcp.rs | `reading_tools_only_without_flags` | binary on local files | I | The MCP server on a Maildir over stdin. | Keep |
| tests/mcp.rs | `account_capability_says_what_the_account_serves` | binary on local files | I | Same. | Keep, required by cairn/spec/packaging.md (Live provider suites) |
| tests/mcp.rs | `initialize_tells_the_agent_how_to_use_the_tools` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_message_that_is_no_request_is_refused_and_the_server_goes_on` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `write_and_send_tools_under_their_flags` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_call_answers_the_payload_and_refuses_what_it_does_not_take` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_failing_command_carries_its_code_and_the_server_goes_on` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_message_is_named_message_id` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_refused_argument_is_a_usage_failure` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_path_given_as_a_message_is_not_read_from_disk` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_tool_the_account_cannot_serve_is_not_listed` | binary on local files | I | Same, an SMTP block on port 1 never reached. | Keep, required by cairn/spec/packaging.md (Live provider suites) |
| tests/mcp.rs | `an_argument_the_account_cannot_serve_is_left_out` | binary on local files | I | Same. | Keep, required by cairn/spec/packaging.md (Live provider suites) |
| tests/mcp.rs | `the_download_tool_is_listed_read_only_without_its_disk_arguments` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `an_attachment_is_read_as_an_embedded_resource_and_nothing_is_written` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `the_part_uri_names_the_mailbox_as_the_call_does` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `the_download_tool_takes_exactly_one_part_id` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_part_over_the_server_cap_is_refused` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `the_search_tool_says_what_the_backend_answers` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `attach_data_is_a_typed_property_of_the_composers_only` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `attach_data_is_no_cli_argument` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `inline_attachments_are_stored_with_their_bytes_names_and_types` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_reply_and_a_forward_carry_inline_attachments` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `a_malformed_attachment_is_refused_and_nothing_is_stored` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `an_oversized_attachment_is_refused_before_it_is_decoded` | binary on local files | I | Same. | Keep |
| tests/mcp.rs | `an_mbox_outside_the_root_is_refused_by_the_server` | binary on local files | I | Same, an mbox account. | Keep |
| tests/message_forward.rs | `forward_carries_the_attachment_of_the_source` | binary on local files | I | `message forward` on a Maildir. | Keep |
| tests/message_forward.rs | `forward_keeps_the_quoted_body_alone_without_attachments` | binary on local files | I | Same. | Keep |
| tests/message_forward.rs | `forward_of_a_source_without_attachment_keeps_the_text_form` | binary on local files | I | Same. | Keep |
| tests/message_forward.rs | `forward_carries_an_attachment_without_a_file_name` | binary on local files | I | Same. | Keep |
| tests/message_forward.rs | `forward_names_an_attached_message_from_its_subject` | binary on local files | I | Same. | Keep |
| tests/message_forward.rs | `forward_skips_a_multipart_container_named_like_an_attachment` | binary on local files | I | Same. | Keep |
| tests/message_parse.rs | `runs_with_no_configuration_from_a_path_and_from_stdin` | binary on local files | I | `message parse` with no configuration. | Keep |
| tests/message_parse.rs | `a_part_comes_out_as_its_decoded_bytes` | binary on local files | I | Same. | Keep |
| tests/message_parse.rs | `an_unknown_or_container_part_is_refused` | binary on local files | I | Same. | Keep |
| tests/message_parse.rs | `a_blank_source_is_refused_naming_it` | binary on local files | I | Same. | Keep |
| tests/message_parse.rs | `a_part_is_named_by_its_imap_section_too` | binary on local files | I | Same. | Keep |
| tests/message_parse.rs | `a_message_too_complex_is_refused_with_its_code` | binary on local files | I | Same. | Keep |
| tests/message_parse.rs | `the_view_and_parts_are_those_of_message_read` | binary on local files | I | Same, against `message read` on a Maildir. | Keep |
| tests/message_reply.rs | `reply_all_copies_the_other_recipients` | binary on local files | I | `message reply --all` on a Maildir. | Keep |
| tests/message_reply.rs | `explicit_to_and_cc_win_over_the_derived_lists` | binary on local files | I | Same. | Keep |
| tests/pimdir_attachments.rs | `every_file_lists_newest_message_first_with_its_message` | binary on local files | I | `pimdir attachment` on a store io-pimdir filled. | Keep |
| tests/pimdir_attachments.rs | `a_file_s_message_is_the_one_envelope_list_shows` | binary on local files | I | Same. | Keep |
| tests/pimdir_attachments.rs | `a_file_s_bytes_are_its_message_s_section` | binary on local files | I | Same. | Keep |
| tests/pimdir_attachments.rs | `a_file_s_part_is_the_one_attachment_download_takes` | binary on local files | I | Same. | Keep |
| tests/pimdir_attachments.rs | `a_file_whose_body_is_gone_lists_no_part` | binary on local files | I | Same. | Keep |
| tests/pimdir_attachments.rs | `pages_follow_one_another_by_their_token` | binary on local files | I | Same. | Keep |
| tests/pimdir_attachments.rs | `a_search_finds_files_by_name_and_by_sender` | binary on local files | I | Same. | Keep |
| tests/pimdir_attachments.rs | `an_account_holding_no_attachments_lists_none` | binary on local files | I | Same. | Keep |
| tests/pimdir_queue.rs | `every_pending_row_lists_and_shows_as_it_lists` | binary on local files | I | pimdir writes and the queue on a store. | Keep |
| tests/pimdir_queue.rs | `a_copy_into_a_mailbox_holding_the_message_lists_one_envelope` | binary on local files | I | Same. | Keep |
| tests/pimdir_refusals.rs | `a_root_holding_no_store_is_uncreated` | binary on local files | I | pimdir refusals on a store. | Keep |
| tests/pimdir_refusals.rs | `the_refusals_of_a_store_carry_their_codes` | binary on local files | I | Same. | Keep |
| tests/pimdir_refusals.rs | `the_account_is_the_one_holding_mail_or_refused` | binary on local files | I | Same. | Keep, required by cairn/spec/packaging.md (Live provider suites) |
| tests/pimdir_refusals.rs | `a_configured_account_is_read_on_an_empty_store` | binary on local files | I | Same. | Keep |
| tests/pimdir_search.rs | `a_search_pages_by_next_page_and_page_token` | binary on local files | I | `pimdir search` on an indexed store. | Keep |
| tests/pimdir_search.rs | `a_message_the_store_cannot_read_is_an_item_error` | binary on local files | I | Same. | Keep |
| tests/pimdir_search.rs | `an_option_after_the_query_is_the_option` | binary on local files | I | Same. | Keep |
| tests/pimdir_search.rs | `a_token_of_another_query_is_refused` | binary on local files | I | Same. | Keep |
| tests/repl.rs | `a_session_answers_each_line_and_survives_its_failures` | binary on local files | I | `repl` on a Maildir over a piped session. | Keep |
| tests/repl.rs | `a_session_refuses_a_session_inside_it` | binary on local files | I | Same. | Keep |
| tests/repl.rs | `a_version_line_prints_the_version` | binary on local files | I | Same. | Keep |
| tests/repl.rs | `a_read_of_an_unknown_id_is_coded_and_the_session_goes_on` | binary on local files | I | Same. | Keep |
| tests/repl.rs | `a_session_refuses_input_from_stdin` | binary on local files | I | Same. | Keep |
| tests/repl.rs | `a_line_json_flag_switches_that_line_alone` | binary on local files | I | Same. | Keep |
| tests/repl.rs | `a_session_flag_is_refused_by_name` | binary on local files | I | Same. | Keep |
| tests/repl.rs | `a_comment_line_is_skipped` | binary on local files | I | Same. | Keep |
| tests/repl.rs | `help_goes_to_stderr_in_a_json_session` | binary on local files | I | Same. | Keep |

## Integration gaps (ruling 8)

Behaviour no test runs against a real implementation once the fakes go, with what would cover it. Himalaya has no container suite yet; io-imap's tests/stalwart.sh and its `stalwart-tests` CI job are the model.

| Gap | Covered today by | Real thing | Notes |
| --- | --- | --- | --- |
| IMAP writes on a real server: copy, move, delete counts, flags, mailbox create, rename, delete | Fake IMAP servers in src/imap/backend.rs | container: Stalwart (IMAP) | Stalwart advertises MOVE and UIDPLUS: the MOVE path and the UIDPLUS expunge run for real; the COPY fallback stays unit-only (`ImapMessageMove`) |
| IMAP refusals per command, their codes (`mailbox-not-found` on SELECT, APPEND, UID MOVE, UID COPY of an unlisted mailbox; `mailbox-duplicate`) and the wiring of each `imap` command to its outcome reader | tests/command_refusals.rs, tests/missing_mailbox.rs, fakes | container: Stalwart (IMAP) | Answers part of Q3 |
| A send filed on the storage's one IMAP session, APPENDUID read, the copy `\Seen`, a reply flagging its source `\Answered` | tests/imap_send_copy.rs, tests/send_outcome.rs, fakes | container: Stalwart (SMTP and IMAP) | The UID lookup without APPENDUID needs a server matching HEADER Message-ID: Stalwart does not (cairn/spec/provider-quirks.md), Fastmail does |
| `mid:` searches and the APPEND UID lookup by bracketed Message-ID | tests/imap_message_id.rs, fake | account: Fastmail IMAP (credentialed), or Google IMAP | Read only for `mid:`; the APPEND lookup writes a throwaway message |
| SMTP send: a refused recipient coded `recipient-refused`, `smtp send` printing its outcome | tests/send_outcome.rs, fake | container: Stalwart (SMTP), refusing an unknown local recipient | No live account send today |
| ManageSieve: list, put, activate, `sieve deactivate` printing the script active before, refusals on NO and BYE | src/sieve/*, tests/command_refusals.rs, fakes | container: Stalwart (ManageSieve) | No live ManageSieve account today |
| JMAP reads and writes, the send (import, submission, destroy of a refused submission's email), `jmap` raw commands | src/jmap/*, fakes | container: Stalwart (JMAP); account: Fastmail (credentialed module, none today) | A refused submission is easier on Stalwart (an unknown recipient) than on Fastmail |
| `gmail` protocol commands (raw get, list, settings, label update) printing Gmail's answers as sent | src/gmail/*, fake | account: Google (pimalaya.org) | Read only, plus a throwaway label for the rename |
| `msgraph` protocol commands (raw get, list, request, a resumed listing) | src/msgraph/*, fake | account: Microsoft | Read only |
| The secret command run once and at the send (SMTP credential from the storage's resolver, the proxy password command at the send) | src/unified/client.rs, fakes | container: Stalwart, the account's password command appending to a file the test counts | Answers Q2 without the credential split |
| The connect, read and write deadlines of each client | src/*/client.rs, silent fake peers | none: a real server does not stall on demand; io-net-std's I tests over a real rustls server cover the host | Not filled; a unit test of `net::view`'s deadlines (Q4) |
| Graph create then move (`add_message`) | none | account: Microsoft (`graph_writes` extended) | Beside the `MsgraphMessageAdd` coroutine, Q8 |

## Answered by the rulings

The first inventory's questions the rulings answer (its numbering):

- Q1, the 140 B tests: ruling 2, the binary on local files is integration; they stay as I, the three offline account loads with them (its Q12 falls).
- Q2, the order of the commands of each orchestration: ruling 6, the 20 O rows and seven coroutines above.
- Q3, the Graph `$batch` retry and the JMAP send cleanup: ruling 3 for the retry (P); the cleanup is part of `JmapEmailSend` (ruling 6).
- Q4, the temporary-directory tests of src/: ruling 1, no network is the line; they stay unit tests.
- Q7, the test parser of `SearchEmailsQuery`: ruling 5, a helper copied into each of its seven test modules.
- Q8, the live gaps: ruling 8, the gaps table above.

## Questions for the owner

- Q1. The four lint tests of tests/docs.rs (`//!` and `///` budgets over src/, the README's feature count and section order) run no production code: K. A CI step instead of tests, or keep them in tests/ as they are? Their fifth test runs the README header commands with the binary and stays I.
- Q2. The secret-command tests of src/unified/client.rs and the credential half of `blob_downloads_reuse_the_credential_and_the_connection` (src/jmap/client.rs) check that a command runs once and at the right time. Split credential resolution out of `EmailClient::new` and `JmapClient::new` for pure unit tests (U as filed), or cover it by a Stalwart integration test counting the runs of a password command (gaps) and delete the four?
- Q3. Each `imap` command routes its result through `imap::outcome::print` in its own file (28 call sites); once tests/command_refusals.rs goes, a command forgetting it goes unnoticed. Route every `imap` command through one dispatch point as src/sieve/cli.rs:71 does, cover the refusal classes on Stalwart (gaps), or accept?
- Q4. Fold `net::view_with` into `net::view` and make the clients' `open` private once the deadline tests go?
- Q5. Merge the extra top-level test modules (table above) into each file's closing `mod tests`?
- Q6. The Gmail and Graph "prints as sent" tests reduce, once their request builders are unit tested, to the output being the server's `Map`, a type fact. Rewrite only the request half and leave the print half to the account gaps?
- Q7. The orchestrations' cut: `ImapMessageCopy` apart and reused by `ImapMessageMove`, `ImapMessageDelete` an orchestration (search, store, expunge), the reply's `\Answered` inside `EmailMessageSend`, while the LIST a plain NO triggers (tests/missing_mailbox.rs) and the IMAP create refusal stay pure decisions (`missing_code`, `create_refusal_code`). Right cut?
- Q8. `MsgraphMessageAdd` (create in the drafts, then move) is an orchestration no test covers today. Create it with new hand-driven scenarios under ruling 6, as tasks.md plans, or leave Graph's add uncovered until the account gap is filled?
- Q9. tests/tls_cert.rs and the two `account check` TLS rows of tests/account.rs are filed I (the binary on a configuration, port 1 refused by the OS), the stub listener of tests/tls_cert.rs dropped, rather than the U unit tests of `net::view` and `tls_check` the first inventory proposed. Keep them as integration, or move them down?
- Q10. Rows running through a fake whose substance is a Himalaya mapping are filed U, P or O (the destination), not F; F is empty here. Same reading as the libraries?

Behaviours no test would cover after the change, unless a ruling or a gap adds one: the connect, read and write deadlines of each client end to end (io-net-std covers the host), the COPY fallback of a move against a real server without MOVE, the `imap` outcome wiring per command (Q3), and every protocol surface whose gap above is not filled.
