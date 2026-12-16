"""Compares Himalaya v3 and the io-pim binary on the local Stalwart.

Each case runs each binary with the config of its protocol (config-imap.toml
for IMAP and SMTP, config-jmap.toml for JMAP), HOME and the XDG directories
inside a fresh run directory, and compares stdout, stderr, the exit status,
the run directory afterwards (downloads) and the server state afterwards.

The server state is read three ways: raw IMAP (every mailbox's LIST line
and STATUS, every message's UID, FLAGS, INTERNALDATE, size and bytes), raw
JMAP (mailboxes, emails with their keywords and mailboxes, submissions,
identities, the vacation response) and the v3 binary (mailbox list with
counts, envelope list of the role mailboxes).

A write case (`w`) runs each binary on a container reset and seeded afresh
(stop.sh, start.sh, seed.sh). A read case runs on the seeded container as
it is, which is reset first when the previous run changed it. A send case
(`send`) waits for the server state to settle (the delivery of the SMTP
message, the JMAP submission) before reading it.

Normalized, because v3 draws them anew on each run too:
- the Date and Message-ID headers of a composed message, the time of day
  of a message the run stored (INTERNALDATE, receivedAt, sendAt), the
  time and signature of the DKIM headers Stalwart adds to a delivered
  message (its keys are drawn per container), the blob ids of content
  holding those and of an upload (Stalwart encodes its time in them), the
  UIDVALIDITY Stalwart draws per mailbox;
- over JMAP, the order of mailbox listings in write cases and in the
  readback: Stalwart answers Mailbox/get in an order drawn at each process
  start, which v3 prints as is (v3-bugs.md), so listings after a reset are
  compared with their rows sorted;
- over IMAP, the UIDs a COPY or MOVE of several messages assigns (cases
  marked `unordered`): Stalwart assigns them in an order that changes from
  run to run of v3 itself, so the new messages of a mailbox are compared
  sorted, their UIDs masked (`unorder`);
- the order of the server's parameters `imap id --json` prints, drawn from
  a hash map on each run (`sort_server_id`);
- the time of the `FUTURERELEASE` capability Stalwart's EHLO announces,
  seven days ahead of the reply.

Beside the unified commands, the cases cover every raw `imap` subcommand
(RAW, its REPL session REPL_RAW) and `account check` (CHECK) over the IMAP
accounts, the session variants among them (SASL mechanisms, secret commands,
TLS, STARTTLS, scheme and proxy errors) in config-imap.toml; every raw
`smtp` subcommand (SRAW, REPL_SMTP) and `account check` over the SMTP
variants (SCHECK) in config-imap.toml; every raw `jmap` subcommand (JRAW,
REPL_JMAP, which mixes in `vacation`) and `account check` (JCHECK) over the
JMAP accounts and their variants in config-jmap.toml.

Usage, from this directory:
  nix-shell -p python3 --run "python3 -I parity-stalwart.py [imap|jmap] [FILTER...]"
A FILTER keeps the cases whose label holds it. Outputs go to OUT. The
container is left running and seeded.
"""

import base64
import difflib
import hashlib
import imaplib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
S = "/tmp/claude-1000/s/000664943403/scratchpad"
W = S + "/stalwart"
P = S + "/stalwart-parity"
RUN = P + "/run"
OUT = P + "/out"
V3 = os.environ.get("PARITY_V3", S + "/parity/v3/himalaya")
NEW = os.environ.get("PARITY_NEW", S + "/parity/new/himalaya")
BINS = [("v3", V3), ("new", NEW)]

USER = "test@pimalaya.org"
PASS = "P!malaya-test-2026"
IMAP = ("127.0.0.1", 21143)
JMAP_API = "http://localhost:28080/jmap/"
JMAP_ACCOUNT = "b"

TZ = "Asia/Kolkata"
os.environ["TZ"] = TZ
time.tzset()

IDS = {
    "imap": {
        "CFG": HERE + "/config-imap.toml", "MSGS": HERE + "/msgs",
        "A": "st-imap", "COPY": "st-copy", "BAD": "st-bad",
        "DOWN": "st-down", "ALIAS": "st-alias",
        "M1": "1", "M2": "2", "M3": "3", "M4": "4", "M5": "5", "M6": "6",
        "M7": "7", "M8": "8", "M9": "9", "M10": "10", "M11": "11",
        "M12": "12", "S1": "1", "S2": "2", "D1": "1", "T1": "1",
        "AR1": "1", "AR2": "2", "N1": "1", "NOID": "999", "BADID": "nope",
        "SENT": "Sent Items", "DRAFTS": "Drafts", "TRASH": "Deleted Items",
        "ARCH": "Archive", "NESTED": "Archive/2024",
        "NESTED2": "Archive/2023", "JUNK": "Junk Mail",
        "SUBNAME": "Archive/Sub",
    },
    "jmap": {
        "CFG": HERE + "/config-jmap.toml", "MSGS": HERE + "/msgs-jmap",
        "A": "st-jmap", "COPY": "st-copy", "BAD": "st-bad",
        "DOWN": "down", "ALIAS": "st-alias",
        "M1": "eaaaaab", "M2": "iaaaaac", "M3": "iaaaaad", "M4": "qaaaaae",
        "M5": "uaaaaaf", "M6": "yaaaaag", "M7": "2aaaaah", "M8": "baaaaaai",
        "M9": "beaaaaaj", "M10": "biaaaaak", "M11": "bmaaaaal",
        "M12": "bqaaaaam", "S1": "iaaaaan", "S2": "byaaaaao",
        "D1": "b2aaaaap", "T1": "caaaaaaq", "AR1": "ceaaaaar",
        "AR2": "ciaaaaas", "N1": "cmaaaaat", "NOID": "zzzzzzzz",
        "BADID": "nope",
        "SENT": "Sent Items", "DRAFTS": "Drafts", "TRASH": "Deleted Items",
        "ARCH": "Archive", "NESTED": "2024", "NESTED2": "2023",
        "JUNK": "Junk Mail", "SUBNAME": "Sub",
    },
}

MSG = (
    "From: Test User <test@pimalaya.org>\n"
    "To: Bob <bob@example.org>\n"
    "Subject: Added\n"
    "Date: Thu, 19 Nov 2026 10:00:00 +0000\n"
    "Message-ID: <added@example.org>\n"
    "\n"
    "added body\n"
)

SEND = (
    "From: Test User <test@pimalaya.org>\n"
    "To: test@pimalaya.org\n"
    "Subject: Parity stdin send\n"
    "Date: Wed, 16 Dec 2026 10:00:00 +0100\n"
    "Message-ID: <parity-stdin@pimalaya.org>\n"
    "\n"
    "Sent from stdin.\n"
)

REPL = (
    "mailbox list --counts\n"
    "mailbox create New\n"
    "mailbox create New\n"
    "flag add {M1} -f flagged\n"
    "envelope list -s 3\n"
    "message move {M1} -t {ARCH}\n"
    "envelope list -m {ARCH}\n"
    "envelope search from:carol\n"
    "message read {M3} --seen\n"
    "message read {NOID}\n"
    "mailbox rename {NESTED} {NESTED2}\n"
    "mailbox delete New\n"
    "mailbox list --counts\n"
    "attachment list {M4}\n"
    "message write -t test@pimalaya.org -s Repl --body Hi --send\n"
    "vacation get\n"
)


def mcp_call(n, name, arguments):
    return ('{"jsonrpc":"2.0","id":%d,"method":"tools/call","params":'
            '{"name":"%s","arguments":%s}}\n' % (n, name, arguments))


MCP = (
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":'
    '"2025-06-18","capabilities":{},"clientInfo":{"name":"parity","version":"0"}}}\n'
    + mcp_call(2, "mailbox_list", '{"counts":true}')
    + mcp_call(3, "envelope_list", '{"page-size":3}')
    + mcp_call(4, "flag_add", '{"message-ids":["{M1}"],"flag":["flagged"]}')
    + mcp_call(5, "message_read", '{"message-id":"{M3}","seen":true}')
    + mcp_call(6, "message_move", '{"message-ids":["{M1}"],"to":"{ARCH}"}')
    + mcp_call(7, "envelope_search", '{"mailbox":"{ARCH}","query":["from:alice"]}')
    + mcp_call(8, "mailbox_create", '{"name":"New"}')
    + mcp_call(9, "message_read", '{"message-id":"{NOID}"}')
    + mcp_call(10, "attachment_list", '{"message-id":"{M4}"}')
    + mcp_call(11, "attachment_download", '{"message-id":"{M4}","attachment-id":"3"}')
    + mcp_call(12, "mailbox_list", '{}')
)

MCP_SEND = (
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":'
    '"2025-06-18","capabilities":{},"clientInfo":{"name":"parity","version":"0"}}}\n'
    + mcp_call(2, "message_compose", '{"to":["test@pimalaya.org"],"subject":"Mcp","body":"Hi","send":true}')
    + mcp_call(3, "message_reply", '{"message-id":"{M2}","body":"Thanks","save":"{DRAFTS}"}')
    + mcp_call(4, "vacation_get", '{}')
    + mcp_call(5, "vacation_set", '{"enable":true,"subject":"Away"}')
    + mcp_call(6, "vacation_get", '{}')
    + mcp_call(7, "message_send", '{"message":"From: test@pimalaya.org\\r\\nTo: test@pimalaya.org\\r\\nSubject: Mcp send\\r\\nDate: Wed, 16 Dec 2026 10:00:00 +0100\\r\\nMessage-ID: <mcp-send@pimalaya.org>\\r\\n\\r\\nbody\\r\\n"}')
)

ATT = RUN + "/att.txt"
PRE_ATT = "printf 'attached\\n' >att.txt"

# (label, arguments, options): `w` resets the container before each
# binary, `send` waits for the state to settle, `stdin` feeds the binary,
# `pre` is a shell line run in the run directory before the binary ({BIN}
# is the binary under test with its config), `only` keeps one protocol.
CASES = [
    # mailbox list
    ("mailbox list", "mailbox list", {}),
    ("mailbox list json", "mailbox list --json", {}),
    ("mailbox list counts", "mailbox list --counts", {}),
    ("mailbox list counts json", "mailbox list --counts --json", {}),
    ("mailbox list alias", "-a {ALIAS} mailbox list --counts", {}),
    # mailbox create
    ("mailbox create", "mailbox create New", {"w": 1}),
    ("mailbox create json", "mailbox create New --json", {"w": 1}),
    ("mailbox create duplicate", "mailbox create {ARCH}", {}),
    ("mailbox create duplicate json", "mailbox create {ARCH} --json", {}),
    ("mailbox create duplicate nested", "mailbox create 2024 --parent {ARCH}", {}),
    ("mailbox create parent", "mailbox create Sub --parent {ARCH}", {"w": 1}),
    ("mailbox create parent json", "mailbox create Sub --parent {ARCH} --json", {"w": 1}),
    ("mailbox create parent role", "mailbox create Sub --parent archive", {"w": 1}),
    ("mailbox create parent missing", "mailbox create Sub --parent Nope", {"w": 1}),
    ("mailbox create slash", "mailbox create a/b", {"w": 1}),
    ("mailbox create inbox", "mailbox create INBOX", {"w": 1}),
    ("mailbox create inbox lower", "mailbox create inbox", {"w": 1}),
    ("mailbox create empty", "mailbox create ''", {"w": 1}),
    ("mailbox create space", "mailbox create 'My Box'", {"w": 1}),
    ("mailbox create utf8", "mailbox create 'Café ☕'", {"w": 1}),
    # mailbox rename
    ("mailbox rename", "mailbox rename {ARCH} Job", {"w": 1}),
    ("mailbox rename json", "mailbox rename {ARCH} Job --json", {"w": 1}),
    ("mailbox rename nested", "mailbox rename {NESTED} {NESTED2}", {"w": 1}),
    ("mailbox rename nested leaf", "mailbox rename {NESTED} 2023 --json", {"w": 1}),
    ("mailbox rename role", "mailbox rename junk Spam", {"w": 1}),
    ("mailbox rename missing", "mailbox rename Nope Job", {}),
    ("mailbox rename missing json", "mailbox rename Nope Job --json", {}),
    ("mailbox rename onto existing", "mailbox rename {ARCH} '{SENT}'", {"w": 1}),
    ("mailbox rename inbox", "mailbox rename INBOX Job", {"w": 1}),
    ("mailbox rename alias", "-a {ALIAS} mailbox rename boss Job", {"w": 1}),
    # mailbox delete
    ("mailbox delete empty", "mailbox delete '{JUNK}'", {"w": 1}),
    ("mailbox delete empty json", "mailbox delete '{JUNK}' --json", {"w": 1}),
    ("mailbox delete full", "mailbox delete {NESTED}", {"w": 1}),
    ("mailbox delete parent", "mailbox delete {ARCH}", {"w": 1}),
    ("mailbox delete missing", "mailbox delete Nope", {}),
    ("mailbox delete missing json", "mailbox delete Nope --json", {}),
    ("mailbox delete inbox", "mailbox delete INBOX", {"w": 1}),
    ("mailbox delete role", "mailbox delete trash", {"w": 1}),
    # envelope list
    ("envelope list", "envelope list", {}),
    ("envelope list json", "envelope list --json", {}),
    ("envelope list recipient", "envelope list -r", {}),
    ("envelope list attachment", "envelope list --has-attachment", {}),
    ("envelope list attachment json", "envelope list --has-attachment --json", {}),
    ("envelope list page", "envelope list -s 5 -p 2", {}),
    ("envelope list page json", "envelope list -s 5 -p 2 --json", {}),
    ("envelope list last page", "envelope list -s 5 -p 3", {}),
    ("envelope list past page", "envelope list -s 5 -p 4", {}),
    ("envelope list past page json", "envelope list -s 5 -p 4 --json", {}),
    ("envelope list page zero", "envelope list -s 5 -p 0", {}),
    ("envelope list all", "envelope list -s 0", {}),
    ("envelope list token", "envelope list -s 5 --page-token 2", {}),
    ("envelope list token json", "envelope list -s 5 --page-token 3 --json", {}),
    ("envelope list bad token", "envelope list --page-token x", {}),
    ("envelope list bad token json", "envelope list --page-token 0 --json", {}),
    ("envelope list sent", "envelope list -m '{SENT}'", {}),
    ("envelope list sent role", "envelope list -m sent -r --json", {}),
    ("envelope list drafts", "envelope list -m drafts", {}),
    ("envelope list trash", "envelope list -m trash --json", {}),
    ("envelope list archive", "envelope list -m {ARCH}", {}),
    ("envelope list nested", "envelope list -m {NESTED}", {}),
    ("envelope list nested json", "envelope list -m {NESTED} --json", {}),
    ("envelope list empty", "envelope list -m '{JUNK}'", {}),
    ("envelope list empty json", "envelope list -m junk --json", {}),
    ("envelope list inbox upper", "envelope list -m INBOX -s 2", {}),
    ("envelope list inbox name", "envelope list -m Inbox -s 2", {}),
    ("envelope list case", "envelope list -m 'sent items'", {}),
    ("envelope list missing", "envelope list -m Nope", {}),
    ("envelope list missing json", "envelope list -m Nope --json", {}),
    ("envelope list alias", "-a {ALIAS} envelope list -m boss", {}),
    ("envelope list alias page size", "-a {ALIAS} envelope list", {}),
    ("envelope list alias page 2 json", "-a {ALIAS} envelope list -p 2 --json", {}),
    ("envelope list alias sent", "-a {ALIAS} envelope list -m sent", {}),
    # envelope search
    ("search none", "envelope search", {}),
    ("search word", "envelope search kickoff", {}),
    ("search subject", "envelope search subject:invoice", {}),
    ("search from", "envelope search from:alice", {}),
    ("search from domain", "envelope search from:@example.net --sort sender", {}),
    ("search to", "envelope search to:carol", {}),
    ("search cc", "envelope search cc:alice", {}),
    ("search with", "envelope search with:carol --json", {}),
    ("search unread", "envelope search is:unread", {}),
    ("search read", "envelope search is:read --sort oldest-first", {}),
    ("search flagged", "envelope search is:flagged", {}),
    ("search answered", "envelope search is:answered", {}),
    ("search draft", "envelope search -m drafts is:draft", {}),
    ("search tag", "envelope search tag:important", {}),
    ("search tag dollar", "envelope search 'tag:$Important'", {}),
    ("search attachment", "envelope search has:attachment", {}),
    ("search attachment json", "envelope search has:attachment --has-attachment --json", {}),
    ("search date day", "envelope search date:2025-06-30", {}),
    ("search date range", "envelope search date:2025-03-01..2025-09-01", {}),
    ("search date open", "envelope search date:2025-10-01..", {}),
    ("search date before", "envelope search date:..2025-03-01", {}),
    ("search date instant", "envelope search date:2025-10-18T22:30Z", {}),
    ("search mid", "envelope search mid:thread-root@seed.pimalaya.test", {}),
    ("search body", "envelope search body:sushi", {}),
    ("search phrase", "envelope search '\"shared folder\"'", {}),
    ("search prefix", "envelope search 'kick*'", {}),
    ("search or", "envelope search from:alice or from:carol", {}),
    ("search not", "envelope search not is:read", {}),
    ("search minus", "envelope search -- -is:read", {}),
    ("search group", "envelope search '(' from:alice or from:bob ')' is:read", {}),
    ("search and", "envelope search from:carol is:unread", {}),
    ("search encoded", "envelope search subject:café", {}),
    ("search encoded from", "envelope search from:zoé", {}),
    ("search sort title", "envelope search --sort title", {}),
    ("search sort sender json", "envelope search --sort sender --json", {}),
    ("search sort newest", "envelope search --sort newest-first -s 4", {}),
    ("search sort oldest page", "envelope search --sort oldest-first -s 4 -p 2", {}),
    ("search sort relevance", "envelope search kickoff --sort relevance", {}),
    ("search sort two", "envelope search --sort sender --sort title", {}),
    ("search page", "envelope search is:read -s 2 -p 2", {}),
    ("search page json", "envelope search is:read -s 2 -p 2 --json", {}),
    ("search past page", "envelope search is:read -s 2 -p 9", {}),
    ("search token", "envelope search is:read -s 2 --page-token 3", {}),
    ("search bad token", "envelope search is:read --page-token y", {}),
    ("search mailbox", "envelope search -m sent bob", {}),
    ("search mailbox nested", "envelope search -m {NESTED} from:carol", {}),
    ("search mailbox missing", "envelope search -m Nope bob", {}),
    ("search invalid", "envelope search 'from:'", {}),
    ("search invalid json", "envelope search '(' --json", {}),
    ("search reserved", "envelope search '~x'", {}),
    ("search unknown field", "envelope search foo:bar", {}),
    ("search recipient", "envelope search -r is:read", {}),
    ("search none found", "envelope search from:nobody", {}),
    ("search none found json", "envelope search from:nobody --json", {}),
    # flag
    ("flag add", "flag add {M1} -f flagged", {"w": 1}),
    ("flag add json", "flag add {M1} {M5} -f flagged -f seen --json", {"w": 1}),
    ("flag add answered", "flag add {M3} -f answered", {"w": 1}),
    ("flag add draft", "flag add {M1} -f draft", {"w": 1}),
    ("flag add deleted", "flag add {M1} -f deleted", {"w": 1}),
    ("flag add mailbox", "flag add -m sent {S1} -f flagged", {"w": 1}),
    ("flag add missing id", "flag add {NOID} -f seen", {}),
    ("flag add bad id", "flag add {BADID} -f seen", {}),
    ("flag add missing id json", "flag add {NOID} {M1} -f seen --json", {"w": 1}),
    ("flag add missing mailbox", "flag add -m Nope {M1} -f seen", {}),
    ("flag add junk", "flag add {M1} -f junk", {"w": 1}),
    ("flag add keyword", "flag add {M1} -f work", {"w": 1}),
    ("flag add important", "flag add {M1} -f important", {"w": 1}),
    ("flag add already", "flag add {M4} -f flagged", {"w": 1}),
    ("flag remove", "flag remove {M2} -f answered", {"w": 1}),
    ("flag remove json", "flag remove {M2} {M4} -f seen --json", {"w": 1}),
    ("flag remove absent", "flag remove {M5} -f seen", {"w": 1}),
    ("flag remove keyword", "flag remove {M7} -f important", {"w": 1}),
    ("flag set", "flag set {M4} -f seen -f draft", {"w": 1}),
    ("flag set json", "flag set {M4} {M1} -f answered --json", {"w": 1}),
    ("flag set keyword", "flag set {M7} -f seen", {"w": 1}),
    ("flag set missing id", "flag set {NOID} -f seen", {}),
    ("flag set none", "flag set {M1}", {"w": 1}),
    # message add
    ("message add", "message add -m {ARCH}", {"w": 1, "stdin": MSG}),
    ("message add json", "message add -m {ARCH} --json", {"w": 1, "stdin": MSG}),
    ("message add flags", "message add -m {ARCH} -f seen -f flagged", {"w": 1, "stdin": MSG}),
    ("message add keyword", "message add -m {ARCH} -f important -f junk", {"w": 1, "stdin": MSG}),
    ("message add arg", "message add -m INBOX 'Subject: arg\n\nbody'", {"w": 1}),
    ("message add role", "message add -m sent", {"w": 1, "stdin": MSG}),
    ("message add nested", "message add -m {NESTED}", {"w": 1, "stdin": MSG}),
    ("message add missing mailbox", "message add -m Nope", {"stdin": MSG}),
    ("message add missing mailbox json", "message add -m Nope --json", {"stdin": MSG}),
    ("message add empty", "message add -m {ARCH} ''", {"w": 1}),
    ("message add file", "message add -m {ARCH} /nonexistent.eml", {}),
    ("message add send", "message add -m {ARCH} --send", {"w": 1, "send": 1, "stdin": SEND}),
    # message copy
    ("message copy", "message copy {M1} -t {ARCH}", {"w": 1}),
    ("message copy json", "message copy {M1} {M4} -t {ARCH} --json", {"w": 1, "unordered": 1}),
    ("message copy from", "message copy -f sent {S1} -t {ARCH}", {"w": 1}),
    ("message copy nested", "message copy {M1} -t {NESTED}", {"w": 1}),
    ("message copy missing id", "message copy {NOID} -t {ARCH}", {"w": 1}),
    ("message copy missing id json", "message copy {NOID} {M1} -t {ARCH} --json", {"w": 1}),
    ("message copy missing target", "message copy {M1} -t Nope", {}),
    ("message copy missing source", "message copy -f Nope {M1} -t {ARCH}", {}),
    ("message copy same", "message copy {M1} -t INBOX", {"w": 1}),
    # message move
    ("message move", "message move {M1} -t {ARCH}", {"w": 1}),
    ("message move json", "message move {M1} {M4} -t {ARCH} --json", {"w": 1, "unordered": 1}),
    ("message move from", "message move -f sent {S1} -t {ARCH}", {"w": 1}),
    ("message move missing id", "message move {NOID} -t {ARCH}", {"w": 1}),
    ("message move missing id json", "message move {NOID} {M1} -t {ARCH} --json", {"w": 1}),
    ("message move missing target", "message move {M1} -t Nope", {}),
    ("message move same", "message move {M1} -t INBOX", {"w": 1}),
    ("message move alias", "-a {ALIAS} message move {M1} -t boss", {"w": 1}),
    # message delete
    ("message delete", "message delete {M1}", {"w": 1}),
    ("message delete json", "message delete {M1} {M3} --json", {"w": 1, "unordered": 1}),
    ("message delete trash", "message delete -m trash {T1}", {"w": 1}),
    ("message delete trash json", "message delete -m '{TRASH}' {T1} --json", {"w": 1}),
    ("message delete missing id", "message delete {NOID}", {"w": 1}),
    ("message delete missing id json", "message delete {NOID} {M1} --json", {"w": 1}),
    ("message delete missing mailbox", "message delete -m Nope {M1}", {}),
    ("message delete alias", "-a {ALIAS} message delete {M1}", {"w": 1}),
    # message read
    ("message read", "message read {M1}", {}),
    ("message read json", "message read {M1} --json", {}),
    ("message read unseen", "message read {M5}", {}),
    ("message read seen", "message read {M5} --seen", {"w": 1}),
    ("message read seen json", "message read {M8} --seen --json", {"w": 1}),
    ("message read seen already", "message read {M1} --seen", {"w": 1}),
    ("message read raw", "message read {M5} --raw", {}),
    ("message read raw json", "message read {M4} --raw --json", {}),
    ("message read raw seen", "message read {M12} --raw --seen", {"w": 1}),
    ("message read multipart", "message read {M4}", {}),
    ("message read multipart json", "message read {M4} --json", {}),
    ("message read html", "message read {M6}", {}),
    ("message read html json", "message read {M6} --json", {}),
    ("message read cc", "message read {M2} --json", {}),
    ("message read reply", "message read {M3} --json", {}),
    ("message read encoded", "message read {M5} --json", {}),
    ("message read mailbox", "message read -m sent {S1}", {}),
    ("message read nested", "message read -m {NESTED} {N1}", {}),
    ("message read draft", "message read -m drafts {D1} --json", {}),
    ("message read missing id", "message read {NOID}", {}),
    ("message read bad id", "message read {BADID}", {}),
    ("message read missing id json", "message read {NOID} --json", {}),
    ("message read missing mailbox", "message read -m Nope {M1}", {}),
    # message write
    ("write print", "message write -t bob@example.org -s Hello --body Hi", {}),
    ("write print json", "message write -t bob@example.org -s Hello --body Hi --json", {}),
    ("write stdin", "message write -t bob@example.org -s Hello", {"stdin": "from stdin\n"}),
    ("write attach", "message write -t bob@example.org -s Att --body Hi --attach " + ATT, {"pre": PRE_ATT}),
    ("write save", "message write -t bob@example.org -s Saved --body Hi --save {DRAFTS}", {"w": 1}),
    ("write save json", "message write -t bob@example.org -s Saved --body Hi --save {DRAFTS} --json", {"w": 1}),
    ("write save role", "message write -t bob@example.org -s Saved --body Hi --save drafts", {"w": 1}),
    ("write save attach", "message write -t bob@example.org -s Att --body Hi --attach " + ATT + " --save drafts", {"w": 1, "pre": PRE_ATT}),
    ("write save missing", "message write -t bob@example.org -s Saved --body Hi --save Nope", {"w": 1}),
    ("write send", "message write -t test@pimalaya.org -s Sent --body Hi --send", {"w": 1, "send": 1}),
    ("write send json", "message write -t test@pimalaya.org -s Sent --body Hi --send --json", {"w": 1, "send": 1}),
    ("write send no save", "message write -t test@pimalaya.org -s Sent --body Hi --send --no-save", {"w": 1, "send": 1}),
    ("write send save", "message write -t test@pimalaya.org -s Sent --body Hi --send --save {ARCH}", {"w": 1, "send": 1}),
    ("write send copy", "-a {COPY} message write -t test@pimalaya.org -s Sent --body Hi --send", {"w": 1, "send": 1}),
    ("write send cc bcc", "message write -t test@pimalaya.org --cc test@pimalaya.org --bcc test@pimalaya.org -s Cc --body Hi --send", {"w": 1, "send": 1}),
    ("write send refused", "message write -t nobody@pimalaya.org -s Sent --body Hi --send", {"w": 1, "send": 1}),
    ("write send from", "message write --from 'Other <test@pimalaya.org>' -t test@pimalaya.org -s From --body Hi --send", {"w": 1, "send": 1}),
    ("write signature", "message write -t bob@example.org -s Sig --body Hi --signature Bye --save {DRAFTS}", {"w": 1}),
    ("write utf8", "message write -t 'Zoé <zoe@example.fr>' -s 'Café ☕' --body 'Déjà vu' --save drafts", {"w": 1}),
    # message reply
    ("reply print", "message reply {M2} --body Thanks", {}),
    ("reply print json", "message reply {M2} --body Thanks --json", {}),
    ("reply all", "message reply {M2} -A --body Thanks", {}),
    ("reply all json", "message reply {M7} -A --body Thanks --json", {}),
    ("reply reply-to", "message reply {M6} --body Thanks", {}),
    ("reply encoded", "message reply {M5} --body Merci", {}),
    ("reply style bottom", "message reply {M1} -P bottom --body Thanks", {}),
    ("reply style none", "message reply {M2} -P none --body Thanks --json", {}),
    ("reply headline", "message reply {M1} -Q 'On {{date}}, {{sender}} wrote:' --body Thanks", {}),
    ("reply save", "message reply {M1} --body Thanks --save {DRAFTS}", {"w": 1}),
    ("reply save json", "message reply {M3} --body Thanks --save drafts --json", {"w": 1}),
    ("reply send", "message reply {M1} --to test@pimalaya.org --body Thanks --send", {"w": 1, "send": 1}),
    ("reply send json", "message reply {M8} --to test@pimalaya.org --body Thanks --send --json", {"w": 1, "send": 1}),
    ("reply send copy", "-a {COPY} message reply {M1} --to test@pimalaya.org --body Thanks --send", {"w": 1, "send": 1}),
    ("reply missing id", "message reply {NOID} --body Thanks", {}),
    ("reply mailbox", "message reply -m sent {S1} --body Again", {}),
    # message forward
    ("forward print", "message forward {M4} -t bob@example.org --body FYI", {}),
    ("forward print json", "message forward {M4} -t bob@example.org --body FYI --json", {}),
    ("forward no attachments", "message forward {M4} -t bob@example.org --no-attachments --body FYI", {}),
    ("forward html", "message forward {M6} -t bob@example.org --body FYI", {}),
    ("forward plain", "message forward {M1} -t bob@example.org", {}),
    ("forward save", "message forward {M4} -t bob@example.org --save {DRAFTS}", {"w": 1}),
    ("forward save json", "message forward {M4} -t bob@example.org --save drafts --json", {"w": 1}),
    ("forward attach", "message forward {M1} -t b@example.org --attach " + ATT + " --save {DRAFTS}", {"w": 1, "pre": PRE_ATT}),
    ("forward send", "message forward {M4} -t test@pimalaya.org --send", {"w": 1, "send": 1}),
    ("forward send json", "message forward {M1} -t test@pimalaya.org --send --json", {"w": 1, "send": 1}),
    ("forward missing id", "message forward {NOID} -t bob@example.org", {}),
    # message send
    ("send local", "message send {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send json", "message send --json {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send stdin", "message send", {"w": 1, "send": 1, "stdin": SEND}),
    ("send copy", "-a {COPY} message send {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send copy json", "-a {COPY} message send --json {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send save", "message send --save {ARCH} {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send save role", "message send --save sent {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send no save", "-a {COPY} message send --no-save {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send save missing", "message send --save Nope {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send save missing json", "message send --save Nope --json {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("send refused", "message send {MSGS}/refused.eml", {"w": 1, "send": 1}),
    ("send refused json", "message send --json {MSGS}/refused.eml", {"w": 1, "send": 1}),
    ("send half", "-a {COPY} message send {MSGS}/half.eml", {"w": 1, "send": 1}),
    ("send bad", "-a {BAD} message send {MSGS}/local.eml", {}),
    ("send down", "-a {DOWN} message send {MSGS}/local.eml", {}),
    ("send empty", "message send ''", {}),
    ("send missing file", "message send /nonexistent.eml", {}),
    # attachment
    ("attachment list", "attachment list {M4}", {}),
    ("attachment list json", "attachment list {M4} --json", {}),
    ("attachment list html", "attachment list {M6}", {}),
    ("attachment list inline", "attachment list {M6} --inline --json", {}),
    ("attachment list none", "attachment list {M1}", {}),
    ("attachment list none json", "attachment list {M1} --json", {}),
    ("attachment list missing id", "attachment list {NOID}", {}),
    ("attachment list missing mailbox", "attachment list -m Nope {M4}", {}),
    ("attachment download", "attachment download {M4}", {}),
    ("attachment download json", "attachment download {M4} --json", {}),
    ("attachment download dir", "attachment download {M4} -d " + RUN + "/dl2", {}),
    ("attachment download one", "attachment download {M4} 3", {}),
    ("attachment download stdout", "attachment download {M4} 3 --stdout", {}),
    ("attachment download stdout json", "attachment download {M4} 3 --stdout --json", {}),
    ("attachment download text part", "attachment download {M4} 2", {}),
    ("attachment download inline", "attachment download {M6} --inline", {}),
    ("attachment download bad id", "attachment download {M4} 9", {}),
    ("attachment download none", "attachment download {M1}", {}),
    ("attachment download missing id", "attachment download {NOID}", {}),
    ("attachment download twice", "attachment download {M4}", {"pre": "mkdir -p dl && printf old >dl/invoice-2025-031.pdf"}),
    ("attachment download dir is file", "attachment download {M4} -d " + RUN + "/afile", {"pre": "touch afile"}),
    # vacation
    ("vacation get", "vacation get", {}),
    ("vacation get json", "vacation get --json", {}),
    ("vacation set enable", "vacation set --enable --subject Away --text 'Back soon'", {"w": 1}),
    ("vacation set enable json", "vacation set --enable --subject Away --json", {"w": 1}),
    ("vacation set dates", "vacation set --enable --from 2026-12-20 --to 2027-01-05", {"w": 1}),
    ("vacation set datetimes", "vacation set --from 2026-12-20T08:00:00Z --to 2027-01-05T18:00:00+01:00", {"w": 1}),
    ("vacation set html", "vacation set --enable --html '<p>Away</p>'", {"w": 1}),
    ("vacation set disable", "vacation set --disable", {"w": 1}),
    ("vacation set nothing", "vacation set", {"w": 1}),
    ("vacation set bad date", "vacation set --from someday", {"w": 1}),
    ("vacation set clears", "vacation set --no-subject --no-text --no-from", {"w": 1, "pre": "{BIN} vacation set --enable --subject S --text T --from 2026-12-20"}),
    ("vacation get after set", "vacation get --json", {"w": 1, "pre": "{BIN} vacation set --enable --subject S --text T --from 2026-12-20 --to 2027-01-01T10:00:00Z"}),
    # sequences: a write by the binary under test, then a read
    ("seq flag then list", "envelope list -s 4", {"w": 1, "pre": "{BIN} flag add {M12} {M11} -f flagged"}),
    ("seq add then list", "envelope list -m {ARCH} --json", {"w": 1, "pre": "{BIN} message add -m {ARCH} -f seen 'Subject: seq\n\nx'"}),
    ("seq move then list", "envelope list -m {ARCH}", {"w": 1, "unordered": 1, "pre": "{BIN} message move {M1} {M2} -t {ARCH}"}),
    ("seq copy then search", "envelope search -m {ARCH} from:alice", {"w": 1, "pre": "{BIN} message copy {M1} -t {ARCH}"}),
    ("seq delete then list trash", "envelope list -m trash", {"w": 1, "pre": "{BIN} message delete {M1}"}),
    ("seq rename then list", "mailbox list --counts", {"w": 1, "pre": "{BIN} mailbox rename {ARCH} Job"}),
    ("seq seen then search", "envelope search is:unread", {"w": 1, "pre": "{BIN} message read {M5} --seen"}),
    ("seq set then read", "message read {M4} --json", {"w": 1, "pre": "{BIN} flag set {M4} -f answered"}),
    ("seq create then add", "message add -m New", {"w": 1, "stdin": MSG, "pre": "{BIN} mailbox create New"}),
    ("seq save then list drafts", "envelope list -m drafts --json", {"w": 1, "pre": "{BIN} message write -t b@example.org -s Draft2 --body x --save drafts"}),
    # message parse, and the command aliases
    ("message parse", "message parse", {"stdin": MSG}),
    ("message parse json", "message parse --json", {"stdin": MSG}),
    ("alias mailbox ls", "mailbox ls --counts", {}),
    ("alias envelope ls", "envelope ls -s 2", {}),
    ("alias envelope sr", "envelope sr from:alice --json", {}),
    ("alias msg read", "msg read {M1}", {}),
    ("alias message compose", "message compose -t bob@example.org -s Hi --body Hi", {}),
    ("alias message fwd", "message fwd {M1} -t bob@example.org", {}),
    ("alias attachment ls", "attachment ls {M4}", {}),
    ("alias attachment dl", "attachment dl {M4} 3 --stdout", {}),
    ("alias mailbox new", "mailbox new New", {"w": 1}),
    ("alias mailbox mv", "mailbox mv {ARCH} Job", {"w": 1}),
    ("alias mailbox rm", "mailbox rm {NESTED}", {"w": 1}),
    ("alias flag rm", "flag rm {M2} -f answered", {"w": 1}),
    ("alias message save", "message save -m {ARCH}", {"w": 1, "stdin": MSG}),
    ("alias message cp", "message cp {M1} -t {ARCH}", {"w": 1}),
    ("alias message mv", "message mv {M1} -t {ARCH}", {"w": 1}),
    ("alias message rm", "message rm {M1}", {"w": 1}),
    # sessions
    ("repl session", "repl", {"w": 1, "send": 1, "stdin": REPL}),
    ("repl session json", "--json repl", {"w": 1, "send": 1, "stdin": REPL}),
    ("mcp session", "mcp --allow-write", {"w": 1, "stdin": MCP}),
    ("mcp session read only", "mcp", {"stdin": MCP}),
    ("mcp session send", "mcp --allow-write --allow-send", {"w": 1, "send": 1, "stdin": MCP_SEND}),
    ("mcp session send only", "mcp --allow-send", {"w": 1, "send": 1, "stdin": MCP_SEND}),
    # the backend flag
    ("backend flag own imap", "-b imap envelope list -s 2", {"only": "imap"}),
    ("backend flag own jmap", "-b jmap envelope list -s 2", {"only": "jmap"}),
    ("backend flag other", "-b maildir envelope list", {}),
    ("backend flag other json", "-b jmap mailbox list --json", {"only": "imap"}),
    ("backend flag smtp send", "-b smtp message send {MSGS}/local.eml", {"w": 1, "send": 1}),
    # errors: wrong password, unreachable port, unknown account
    ("bad mailbox list", "-a {BAD} mailbox list", {}),
    ("bad mailbox list json", "-a {BAD} mailbox list --json", {}),
    ("bad envelope list", "-a {BAD} envelope list", {}),
    ("bad envelope list json", "-a {BAD} envelope list --json", {}),
    ("bad search", "-a {BAD} envelope search from:alice", {}),
    ("bad flag add", "-a {BAD} flag add {M1} -f seen", {}),
    ("bad message read", "-a {BAD} message read {M1}", {}),
    ("bad mailbox create", "-a {BAD} mailbox create New", {}),
    ("bad write save", "-a {BAD} message write -t b@example.org --body x --save drafts", {}),
    ("bad vacation", "-a {BAD} vacation get", {}),
    ("down mailbox list", "-a {DOWN} mailbox list", {}),
    ("down envelope list json", "-a {DOWN} envelope list --json", {}),
    ("down message read", "-a {DOWN} message read {M1}", {}),
    ("down flag add json", "-a {DOWN} flag add {M1} -f seen --json", {}),
    ("down write send", "-a {DOWN} message write -t b@example.org --body x --send", {}),
    ("unknown account", "-a nope mailbox list", {}),
    ("unknown account json", "-a nope envelope list --json", {}),
]

EXTRA = {
    "imap": [
        ("smtp down send", "-a st-smtp-down message send {MSGS}/local.eml", {"w": 1}),
        ("smtp down send json", "-a st-smtp-down message send --json {MSGS}/local.eml", {"w": 1}),
        ("smtp down write send", "-a st-smtp-down message write -t test@pimalaya.org --body x --send", {"w": 1}),
        ("smtp bad send", "-a st-smtp-bad message send {MSGS}/local.eml", {"w": 1}),
        ("smtp bad send json", "-a st-smtp-bad message send --json {MSGS}/local.eml", {"w": 1}),
        ("no smtp send", "-a st-nosmtp message send {MSGS}/local.eml", {}),
        ("no smtp send json", "-a st-nosmtp message send --json {MSGS}/local.eml", {}),
        ("no smtp write send", "-a st-nosmtp message write -t test@pimalaya.org --body x --send", {}),
        ("no smtp reply send", "-a st-nosmtp message reply 1 --body x --send", {}),
        ("no smtp write save", "-a st-nosmtp message write -t b@example.org --body x --save drafts", {"w": 1}),
        ("smtp backend send", "-b smtp message send --json {MSGS}/local.eml", {"w": 1, "send": 1}),
        ("imap backend send", "-b imap message send {MSGS}/local.eml", {"w": 1}),
        ("search header mid", "envelope search 'mid:<thread-root@seed.pimalaya.test>'", {}),
        ("raw read mailbox name", "message read -m 'Deleted Items' 1 --raw", {}),
        ("uid out of range", "envelope list -m INBOX --page-token 99", {}),
        ("flag add uid zero", "flag add 0 -f seen", {}),
    ],
    "jmap": [
        ("jmap cmd mailbox list", "-a st-cmd envelope list -s 2", {}),
        ("jmap header envelope list", "-a st-header envelope list -s 2 --json", {}),
        ("jmap bearer mailbox list", "-a st-bearer mailbox list --json", {}),
        ("jmap scheme mailbox list", "-a scheme mailbox list", {}),
        ("jmap scheme send", "-a scheme message send --json {MSGS}/local.eml", {}),
        ("jmap failing mailbox list", "-a failing mailbox list", {}),
        ("jmap failing send", "-a failing message send {MSGS}/local.eml", {}),
        ("jmap smtp send", "-a st-smtp message send {MSGS}/local.eml", {"w": 1, "send": 1}),
        ("jmap smtp write send", "-a st-smtp message write -t test@pimalaya.org --body x --send", {"w": 1, "send": 1}),
        ("jmap norcpt send", "message send {MSGS}/norcpt.eml", {"w": 1, "send": 1}),
        ("jmap invalid send", "message send --json {MSGS}/invalid.eml", {"w": 1, "send": 1}),
        ("jmap foreign send", "message send {MSGS}/foreign.eml", {"w": 1, "send": 1}),
        ("jmap mailbox by id", "envelope list -m a -s 2", {}),
        ("jmap mailbox by id nested", "envelope list -m i", {}),
        ("jmap mailbox path", "envelope list -m Archive/2024", {}),
        ("jmap create parent id", "mailbox create Sub --parent h", {"w": 1}),
        ("jmap rename by id", "mailbox rename i Old", {"w": 1}),
        ("jmap delete by id", "mailbox delete c", {"w": 1}),
        ("jmap read mailbox id", "message read -m e {S1}", {}),
        ("jmap vacation set then get", "vacation get", {"w": 1, "pre": "{BIN} vacation set --enable --html '<b>x</b>' --text t"}),
    ],
}

# The raw `imap` commands keep their own session in a REPL: the mailbox
# they select survives the unified commands run between them, and a failed
# one drops it.
REPL_RAW = (
    "imap select Archive\n"
    "imap search --no-select\n"
    "envelope list -s 2\n"
    "imap search --no-select\n"
    "imap status INBOX\n"
    "imap fetch 1 --no-select --envelope --flags\n"
    "imap store 1 --no-select -f \\Flagged\n"
    "imap close\n"
    "imap search --no-select\n"
    "imap select Nope\n"
    "imap search --no-select\n"
    "imap create New\n"
    "mailbox list\n"
    "imap rename New Newer\n"
    "imap list -A\n"
    "imap delete Newer\n"
    "imap raw -- 'A1 NOOP'\n"
    "imap id\n"
    "mailbox list --counts\n"
)

# Every raw `imap` subcommand, each flag changing its output, JSON, and the
# errors: a missing mailbox, a bad or absent UID, the session refused
# (password, port, TLS, secret, configuration), an unknown account.
RAW = [
    # id
    ("raw id", "imap id", {}),
    ("raw id json", "imap id --json", {}),
    ("raw id param", "imap id -p x-parity:yes", {}),
    ("raw id param nil", "imap id -p x-parity: --json", {}),
    ("raw id param bad", "imap id -p nocolon", {}),
    ("raw id auto", "-a st-id imap id", {}),
    # select
    ("raw select", "imap select INBOX", {}),
    ("raw select json", "imap select INBOX --json", {}),
    ("raw select nested", "imap select Archive/2024", {}),
    ("raw select space", "imap select 'Sent Items' --json", {}),
    ("raw select missing", "imap select Nope", {}),
    ("raw select missing json", "imap select Nope --json", {}),
    # create, delete, rename
    ("raw create", "imap create New", {"w": 1}),
    ("raw create json", "imap create New --json", {"w": 1}),
    ("raw create nested", "imap create Archive/Sub", {"w": 1}),
    ("raw create utf8", "imap create 'Café ☕'", {"w": 1}),
    ("raw create existing", "imap create Archive", {}),
    ("raw create existing json", "imap create Archive --json", {}),
    ("raw delete", "imap delete 'Junk Mail'", {"w": 1}),
    ("raw delete json", "imap delete 'Junk Mail' --json", {"w": 1}),
    ("raw delete parent", "imap delete Archive", {"w": 1}),
    ("raw delete inbox", "imap delete INBOX", {"w": 1}),
    ("raw delete missing", "imap delete Nope", {}),
    ("raw delete missing json", "imap delete Nope --json", {}),
    ("raw rename", "imap rename Archive Job", {"w": 1}),
    ("raw rename json", "imap rename Archive Job --json", {"w": 1}),
    ("raw rename onto existing", "imap rename Archive 'Sent Items'", {"w": 1}),
    ("raw rename missing", "imap rename Nope Job", {}),
    ("raw rename missing json", "imap rename Nope Job --json", {}),
    # subscribe, unsubscribe, list
    ("raw subscribe", "imap subscribe Archive", {"w": 1}),
    ("raw subscribe json", "imap subscribe Archive --json", {"w": 1}),
    ("raw subscribe missing", "imap subscribe Nope", {"w": 1}),
    ("raw unsubscribe", "imap unsubscribe Archive", {"w": 1}),
    ("raw unsubscribe missing json", "imap unsubscribe Nope --json", {"w": 1}),
    ("raw subscribe then list", "imap list", {"w": 1, "pre": "{BIN} imap subscribe Archive/2024"}),
    ("raw list", "imap list", {}),
    ("raw list json", "imap list --json", {}),
    ("raw list all", "imap list -A", {}),
    ("raw list all json", "imap list -A --json", {}),
    ("raw list top", "imap list -A -p '%'", {}),
    ("raw list pattern", "imap list -A -p 'Arch*' --json", {}),
    ("raw list reference", "imap list -A -r Archive/ -p '%'", {}),
    ("raw list none", "imap list -A -p 'Nope*'", {}),
    # status, close, unselect, expunge
    ("raw status", "imap status INBOX", {}),
    ("raw status json", "imap status INBOX --json", {}),
    ("raw status nested", "imap status Archive/2024", {}),
    ("raw status missing", "imap status Nope", {}),
    ("raw status missing json", "imap status Nope --json", {}),
    ("raw close", "imap close", {}),
    ("raw close json", "imap close --json", {}),
    ("raw unselect", "imap unselect", {}),
    ("raw unselect json", "imap unselect --json", {}),
    ("raw expunge", "imap expunge 'Deleted Items'", {"w": 1}),
    ("raw expunge json", "imap expunge 'Deleted Items' --json", {"w": 1}),
    ("raw expunge empty", "imap expunge INBOX", {}),
    ("raw expunge no select", "imap expunge INBOX --no-select", {}),
    ("raw expunge missing", "imap expunge Nope --json", {}),
    # search
    ("raw search", "imap search", {}),
    ("raw search json", "imap search --json", {}),
    ("raw search from", "imap search --from alice", {}),
    ("raw search to cc", "imap search --to bob --cc carol --json", {}),
    ("raw search subject", "imap search --subject Invoice", {}),
    ("raw search header", "imap search --header List-Id dev --json", {}),
    ("raw search body text", "imap search --body lunch --text lunch", {}),
    ("raw search flags", "imap search --seen --flagged", {}),
    ("raw search unflags", "imap search --unseen --unanswered --unflagged --json", {}),
    ("raw search dates", "imap search --since 2025-03-01 --before 2025-09-01", {}),
    ("raw search on", "imap search --on 2025-01-06 --json", {}),
    ("raw search sizes", "imap search --larger 1000 --smaller 100000", {}),
    ("raw search bad date", "imap search --before 2025-13-45", {}),
    ("raw search mailbox", "imap search -m Archive", {}),
    ("raw search mailbox missing", "imap search -m Nope", {}),
    ("raw search mailbox missing json", "imap search -m Nope --json", {}),
    ("raw search no select", "imap search --no-select", {}),
    # sort
    ("raw sort", "imap sort", {}),
    ("raw sort json", "imap sort --json", {}),
    ("raw sort subject", "imap sort -S subject", {}),
    ("raw sort from reverse", "imap sort -S from -r --json", {}),
    ("raw sort arrival", "imap sort -S arrival", {}),
    ("raw sort to", "imap sort -S to", {}),
    ("raw sort cc", "imap sort -S cc", {}),
    ("raw sort size", "imap sort -S size --json", {}),
    ("raw sort seq", "imap sort --seq -S subject", {}),
    ("raw sort filter", "imap sort --seen -r", {}),
    ("raw sort missing", "imap sort -m Nope", {}),
    ("raw sort no select", "imap sort --no-select --json", {}),
    ("raw sort fallback", "-a st-sortfb imap sort -S subject", {}),
    ("raw sort fallback reverse", "-a st-sortfb imap sort -S date -r --json", {}),
    ("raw sort fallback size", "-a st-sortfb imap sort -S size --from alice", {}),
    # thread
    ("raw thread", "imap thread", {}),
    ("raw thread json", "imap thread --json", {}),
    ("raw thread subject", "imap thread -A orderedsubject", {}),
    ("raw thread seq", "imap thread --seq --json", {}),
    ("raw thread filter", "imap thread --from alice", {}),
    ("raw thread missing", "imap thread -m Nope", {}),
    ("raw thread no select", "imap thread --no-select", {}),
    # store, flag
    ("raw store", "imap store 1 -f '\\Flagged'", {"w": 1}),
    ("raw store json", "imap store 1 -f '\\Flagged' --json", {"w": 1}),
    ("raw store remove", "imap store 1:3 --action remove -f '\\Seen'", {"w": 1}),
    ("raw store set", "imap store 2 --action set -f '\\Answered' -f '$Important' --json", {"w": 1}),
    ("raw store seq", "imap store --seq 1 -f '\\Deleted'", {"w": 1}),
    ("raw store keyword", "imap store 4 -f seen", {"w": 1}),
    ("raw store absent uid", "imap store 999 -f '\\Seen'", {}),
    ("raw store bad uid", "imap store x -f '\\Seen'", {}),
    ("raw store bad flag", "imap store 1 -f '\\Bogus'", {}),
    ("raw store missing", "imap store 1 -f '\\Seen' -m Nope --json", {}),
    ("raw store no select", "imap store 1 -f '\\Seen' --no-select", {}),
    ("raw flag", "imap flag INBOX", {}),
    ("raw flag json", "imap flag INBOX --json", {}),
    ("raw flags alias", "imap flags Archive", {}),
    ("raw flag missing", "imap flag Nope", {}),
    # fetch
    ("raw fetch", "imap fetch 1", {}),
    ("raw fetch envelope", "imap fetch 1:3 --envelope", {}),
    ("raw fetch envelope json", "imap fetch 1:3 --envelope --json", {}),
    ("raw fetch structure", "imap fetch 4 --structure", {}),
    ("raw fetch structure json", "imap fetch 4 --structure --json", {}),
    ("raw fetch flags", "imap fetch 1:* --flags", {}),
    ("raw fetch date size", "imap fetch 5 --internal-date --size --json", {}),
    ("raw fetch body", "imap fetch 2 --body", {}),
    ("raw fetch body json", "imap fetch 2 --body --json", {}),
    ("raw fetch all", "imap fetch 6 --envelope --structure --flags --internal-date --size --body", {}),
    ("raw fetch seq", "imap fetch --seq 1 --envelope", {}),
    ("raw fetch mailbox", "imap fetch -m Archive 1:* --envelope --flags --size", {}),
    ("raw fetch encoded", "imap fetch 5:7 --envelope", {}),
    ("raw fetch absent uid", "imap fetch 999 --envelope", {}),
    ("raw fetch absent uid json", "imap fetch 999 --envelope --json", {}),
    ("raw fetch bad uid", "imap fetch x --envelope", {}),
    ("raw fetch zero uid", "imap fetch 0 --envelope", {}),
    ("raw fetch missing", "imap fetch -m Nope 1 --envelope", {}),
    ("raw fetch no select", "imap fetch --no-select 1 --flags", {}),
    # append, copy, move
    ("raw append", "imap append Archive", {"w": 1, "stdin": MSG}),
    ("raw append json", "imap append Archive --json", {"w": 1, "stdin": MSG}),
    ("raw append flags", "imap append Archive -f '\\Seen' -f '$Important'", {"w": 1, "stdin": MSG}),
    ("raw append file", "imap append Archive {MSGS}/local.eml", {"w": 1}),
    ("raw append inline", "imap append 'Junk Mail' 'Subject: inline' '' 'body'", {"w": 1}),
    ("raw append missing", "imap append Nope", {"stdin": MSG}),
    ("raw append missing json", "imap append Nope --json", {"stdin": MSG}),
    ("raw copy", "imap copy 1 Archive", {"w": 1}),
    ("raw copy json", "imap copy 1 Archive --json", {"w": 1}),
    ("raw copy many", "imap copy 1:3 Archive", {"w": 1, "unordered": 1}),
    ("raw copy seq", "imap copy --seq 2 'Junk Mail' --json", {"w": 1}),
    ("raw copy from", "imap copy -m Archive 1 'Junk Mail'", {"w": 1}),
    ("raw copy absent uid", "imap copy 999 Archive", {}),
    ("raw copy missing", "imap copy 1 Nope", {}),
    ("raw copy missing json", "imap copy 1 Nope --json", {}),
    ("raw move", "imap move 1 Archive", {"w": 1}),
    ("raw move json", "imap move 1 Archive --json", {"w": 1}),
    ("raw move many", "imap move 2,3 'Junk Mail'", {"w": 1, "unordered": 1}),
    ("raw move seq", "imap move --seq 1 Archive", {"w": 1}),
    ("raw move absent uid", "imap move 999 Archive", {}),
    ("raw move missing", "imap move 1 Nope --json", {}),
    ("raw move no select", "imap move 1 Archive --no-select", {}),
    # raw
    ("raw raw noop", "imap raw -- 'A1 NOOP'", {}),
    ("raw raw capability json", "imap raw --json -- 'A1 CAPABILITY'", {}),
    ("raw raw list", "imap raw -- 'A1 LIST \"\" *'", {}),
    ("raw raw pipelined", "imap raw", {"stdin": "A1 NOOP\r\nA2 SELECT INBOX\r\nA3 UID FETCH 1 FLAGS\r\n"}),
    ("raw raw pipelined json", "imap raw --json", {"stdin": "A1 SELECT INBOX\r\nA2 UID SEARCH ALL\r\n"}),
    ("raw raw bad", "imap raw -- 'A1 BOGUS'", {}),
    ("raw raw no", "imap raw --json -- 'A1 SELECT Nope'", {}),
    ("raw raw untagged", "imap raw -- NOOP", {}),
    ("raw raw create", "imap raw -- 'A1 CREATE New'", {"w": 1}),
    # the session: SASL variants, refusals, configuration
    ("raw login", "-a st-login imap status INBOX", {}),
    ("raw no sasl-ir", "-a st-noir imap list -A", {}),
    ("raw authzid", "-a st-authzid imap select INBOX --json", {}),
    ("raw no sasl", "-a st-nosasl imap list", {}),
    ("raw no sasl json", "-a st-nosasl imap list --json", {}),
    ("raw anonymous", "-a st-anon imap list", {}),
    ("raw secret command", "-a st-cmd-ok imap status INBOX", {}),
    ("raw secret failing", "-a st-cmd-false imap list", {}),
    ("raw secret failing json", "-a st-cmd-false imap list --json", {}),
    ("raw secret missing", "-a st-cmd-missing imap list", {}),
    ("raw secret empty", "-a st-cmd-empty imap list --json", {}),
    ("raw tls on cleartext", "-a st-tls imap list", {}),
    ("raw tls on cleartext json", "-a st-tls imap list --json", {}),
    ("raw tls bare host", "-a st-bare imap list", {}),
    ("raw starttls refused", "-a st-starttls imap list", {}),
    ("raw tls cert missing", "-a st-cert imap list --json", {}),
    ("raw scheme", "-a st-scheme imap list", {}),
    ("raw proxy down", "-a st-proxy-down imap list", {}),
    ("raw id fields", "-a st-id-bad imap status INBOX", {}),
    ("raw bad password", "-a {BAD} imap list", {}),
    ("raw bad password json", "-a {BAD} imap select INBOX --json", {}),
    ("raw bad password raw", "-a {BAD} imap raw -- 'A1 NOOP'", {}),
    ("raw down", "-a {DOWN} imap list", {}),
    ("raw down json", "-a {DOWN} imap fetch 1 --json", {}),
    ("raw no imap block", "-a st-jmap imap list", {}),
    ("raw no imap block json", "-a st-jmap imap list --json", {}),
    ("raw unknown account", "-a nope imap list", {}),
    ("raw unknown account json", "-a nope imap status INBOX --json", {}),
    ("raw backend flag ignored", "-b jmap imap status INBOX", {}),
    # sessions
    ("raw repl session", "repl", {"w": 1, "stdin": REPL_RAW}),
    ("raw repl session json", "--json repl", {"w": 1, "stdin": REPL_RAW}),
]

# `account check` over the IMAP accounts, its IMAP probe on the binding.
CHECK = [
    ("check", "account check", {}),
    ("check json", "account check --json", {}),
    ("check imap only", "-b imap account check", {}),
    ("check imap only json", "-b imap account check --json", {}),
    ("check smtp only", "-b smtp account check", {}),
    ("check bad password", "-a {BAD} account check", {}),
    ("check bad password json", "-a {BAD} account check --json", {}),
    ("check down", "-a {DOWN} account check", {}),
    ("check down json", "-a {DOWN} account check --json", {}),
    ("check smtp down", "-a st-smtp-down account check --json", {}),
    ("check smtp bad", "-a st-smtp-bad account check", {}),
    ("check no smtp", "-a st-nosmtp account check", {}),
    ("check login", "-a st-login account check", {}),
    ("check no sasl-ir", "-a st-noir account check --json", {}),
    ("check no sasl", "-a st-nosasl account check", {}),
    ("check anonymous", "-a st-anon account check --json", {}),
    ("check id", "-a st-id account check", {}),
    ("check sort fallback", "-a st-sortfb account check", {}),
    ("check secret command", "-a st-cmd-ok account check", {}),
    ("check secret failing", "-a st-cmd-false account check", {}),
    ("check secret failing json", "-a st-cmd-false account check --json", {}),
    ("check secret missing", "-a st-cmd-missing account check", {}),
    ("check secret empty", "-a st-cmd-empty account check --json", {}),
    ("check tls on cleartext", "-a st-tls account check", {}),
    ("check tls on cleartext json", "-a st-tls account check --json", {}),
    ("check starttls refused", "-a st-starttls account check --json", {}),
    ("check tls cert missing", "-a st-cert account check", {}),
    ("check scheme", "-a st-scheme account check --json", {}),
    ("check proxy down", "-a st-proxy-down account check", {}),
    ("check jmap account", "-a st-jmap -b imap account check", {}),
    ("check unknown account", "-a nope account check", {}),
    ("check unknown account json", "-a nope account check --json", {}),
]

EXTRA["imap"] += RAW + CHECK

# The raw `jmap` commands keep their own session in a REPL, which `vacation`
# shares over JMAP as v3 shared its client; a failed one drops it.
REPL_JMAP = (
    "jmap mailbox get a\n"
    "vacation get\n"
    "jmap vacation-response set --enable --subject Away --text-body 'Back soon'\n"
    "vacation get\n"
    "vacation set --disable\n"
    "jmap vacation get\n"
    "jmap mailbox destroy a\n"
    "jmap email get {M1}\n"
    "envelope list -s 2\n"
    "jmap email update {M1} --add-keyword $flagged\n"
    "envelope list -s 1\n"
    "jmap identity get\n"
    "vacation set --text nope --from nope\n"
    "jmap thread get b\n"
)

BLOB1 = "cavhh3k1xq73t7am1pjaqvl1ao2kc7sqpvwyn7i7ucyjg2ym1eaaqaiaae"
GET_A = '[["Mailbox/get", {"accountId": "b", "ids": ["a"]}, "c0"]]'
SUBMIT = ("jmap submission create {D1} --identity-id b --mail-from test@pimalaya.org"
          " --rcpt-to test@pimalaya.org")

# Every raw `jmap` subcommand, each flag changing its output, JSON, and the
# errors: unknown ids, refused writes, the session refused (credential,
# port, TLS, secret, configuration), an unknown account.
JRAW = [
    # request, query
    ("jraw request", "jmap request '{\"methodCalls\": %s}'" % GET_A, {}),
    ("jraw request json", "jmap request --json '{\"methodCalls\": %s}'" % GET_A, {}),
    ("jraw request using", "jmap request '{\"using\": [\"urn:x\"], \"methodCalls\": []}'", {}),
    ("jraw request using json", "jmap request --json '{\"using\": [\"urn:x\"], \"methodCalls\": []}'", {}),
    ("jraw request unknown method", "jmap request '{\"methodCalls\": [[\"Nope/get\", {}, \"c0\"]]}'", {}),
    ("jraw request bad json", "jmap request '{nope'", {}),
    ("jraw request stdin", "jmap request -", {"stdin": '{"methodCalls": %s}' % GET_A}),
    ("jraw request missing file", "jmap request /nonexistent/request.json", {}),
    ("jraw query", "jmap query '%s'" % GET_A, {}),
    ("jraw query json", "jmap query --json '%s'" % GET_A, {}),
    ("jraw query using", "jmap query '[]' --using urn:x", {}),
    ("jraw query stdin", "jmap query", {"stdin": GET_A}),
    # mailbox
    ("jraw mailbox get", "jmap mailbox get a", {}),
    ("jraw mailbox get json", "jmap mailbox get a e --json", {}),
    ("jraw mailbox get missing", "jmap mailbox get zzz", {}),
    ("jraw mailbox get missing json", "jmap mailbox get a zzz --json", {}),
    ("jraw mailbox query", "jmap mailbox query", {}),
    ("jraw mailbox query json", "jmap mailbox query --json", {}),
    ("jraw mailbox query role", "jmap mailbox query --role inbox", {}),
    ("jraw mailbox query name", "jmap mailbox query --name Arch --json", {}),
    ("jraw mailbox query parent", "jmap mailbox query --parent-id h", {}),
    ("jraw mailbox query roles", "jmap mailbox query --has-any-role --subscribed", {}),
    ("jraw mailbox query custom", "jmap mailbox query --custom-role x", {}),
    ("jraw mailbox query sort", "jmap mailbox query --sort name --desc", {}),
    ("jraw mailbox query page", "jmap mailbox query -s 2 -p 2", {}),
    ("jraw mailbox query page json", "jmap mailbox query -s 3 -p 3 --json", {}),
    ("jraw mailbox query page zero", "jmap mailbox query -s 0", {}),
    ("jraw mailbox query token", "jmap mailbox query -s 2 --page-token 2", {}),
    ("jraw mailbox query bad token", "jmap mailbox query --page-token nope", {}),
    ("jraw mailbox alias", "jmap mbox query --role trash", {}),
    ("jraw mailbox create", "jmap mailbox create New", {"w": 1}),
    ("jraw mailbox create json", "jmap mailbox create New --json", {"w": 1}),
    ("jraw mailbox create parent", "jmap mailbox create Sub --parent-id h --subscribe", {"w": 1}),
    ("jraw mailbox create parent missing", "jmap mailbox create Sub --parent-id zzz", {"w": 1}),
    ("jraw mailbox create duplicate", "jmap mailbox create Archive --json", {"w": 1}),
    ("jraw mailbox update", "jmap mailbox update h --name Job", {"w": 1}),
    ("jraw mailbox update json", "jmap mailbox update h --sort-order 5 --subscribe --json", {"w": 1}),
    ("jraw mailbox update parent", "jmap mailbox update i --parent-id a", {"w": 1}),
    ("jraw mailbox update role taken", "jmap mailbox update h --role junk", {"w": 1}),
    ("jraw mailbox update missing", "jmap mailbox update zzz --name x", {}),
    ("jraw mailbox update missing json", "jmap mailbox update zzz --name x --json", {}),
    ("jraw mailbox destroy", "jmap mailbox destroy c", {"w": 1}),
    ("jraw mailbox destroy json", "jmap mailbox destroy c --json", {"w": 1}),
    ("jraw mailbox destroy full", "jmap mailbox destroy i", {"w": 1}),
    ("jraw mailbox destroy purge", "jmap mailbox destroy i --purge", {"w": 1}),
    ("jraw mailbox destroy missing", "jmap mailbox destroy zzz", {}),
    ("jraw mailbox destroy missing json", "jmap mailbox destroy zzz --json", {}),
    # email
    ("jraw email get", "jmap email get {M1}", {}),
    ("jraw email get json", "jmap email get {M1} {M2} --json", {}),
    ("jraw email get missing", "jmap email get {NOID}", {}),
    ("jraw email get missing json", "jmap email get {M1} {NOID} --json", {}),
    ("jraw email query", "jmap email query", {}),
    ("jraw email query json", "jmap email query --json", {}),
    ("jraw email query mailbox", "jmap email query -m h", {}),
    ("jraw email query mailbox missing", "jmap email query -m zzz", {}),
    ("jraw email query from", "jmap email query --from alice --json", {}),
    ("jraw email query to subject", "jmap email query --to bob --subject kickoff", {}),
    ("jraw email query keywords", "jmap email query --has-keyword '$seen' --not-keyword '$flagged'", {}),
    ("jraw email query attachment", "jmap email query --has-attachment --json", {}),
    ("jraw email query dates", "jmap email query --after 2025-03-01T00:00:00Z --before 2025-09-01T00:00:00Z", {}),
    ("jraw email query bad date", "jmap email query --after nope", {}),
    ("jraw email query sizes", "jmap email query --min-size 1000 --max-size 100000", {}),
    ("jraw email query text body", "jmap email query --text lunch --body lunch", {}),
    ("jraw email query sort", "jmap email query --sort subject --desc", {}),
    ("jraw email query sort size", "jmap email query --sort size --json", {}),
    ("jraw email query page", "jmap email query -s 5 -p 2", {}),
    ("jraw email query page last", "jmap email query -s 5 -p 4 --json", {}),
    ("jraw email query bad token", "jmap email query --page-token nope", {}),
    ("jraw email read", "jmap email read {M1}", {}),
    ("jraw email read encoded", "jmap email read {M5}", {}),
    ("jraw email read json", "jmap email read {M4} --json", {}),
    ("jraw email read html", "jmap email read {M6} --html", {}),
    ("jraw email read many", "jmap email read {M2} {M3}", {}),
    ("jraw email read missing", "jmap email read {NOID}", {}),
    ("jraw email read missing json", "jmap email read {NOID} --json", {}),
    ("jraw email update", "jmap email update {M1} --add-keyword '$flagged'", {"w": 1}),
    ("jraw email update json", "jmap email update {M1} {M2} --remove-keyword '$seen' --json", {"w": 1}),
    ("jraw email update keywords", "jmap email update {M1} --keywords '$seen' --keywords '$flagged'", {"w": 1}),
    ("jraw email update add mailbox", "jmap email update {M1} --add-mailbox h", {"w": 1}),
    ("jraw email update remove only mailbox", "jmap email update {M1} --remove-mailbox a --json", {"w": 1}),
    ("jraw email update mailboxes", "jmap email update {M1} --mailboxes h", {"w": 1}),
    ("jraw email update missing", "jmap email update {NOID} --add-keyword x", {}),
    ("jraw email update missing json", "jmap email update {NOID} --add-keyword x --json", {}),
    ("jraw email update no op", "jmap email update {M1}", {}),
    ("jraw email delete", "jmap email delete {M1}", {"w": 1}),
    ("jraw email delete json", "jmap email delete {M1} {M2} --json", {"w": 1}),
    ("jraw email delete missing", "jmap email delete {NOID}", {}),
    ("jraw email copy same account", "jmap email copy {M1} --from-account b --mailbox-id h", {"w": 1}),
    ("jraw email copy json", "jmap email copy {M1} --from-account zzz --mailbox-id h --json", {}),
    ("jraw email export", "jmap email export {M1}", {}),
    ("jraw email export attachment", "jmap email export {M4}", {}),
    ("jraw email export json", "jmap email export {M1} --json", {}),
    ("jraw email export missing", "jmap email export {NOID}", {}),
    ("jraw email import", "jmap email import --mailbox-id h {MSGS}/local.eml", {"w": 1}),
    ("jraw email import json", "jmap email import --mailbox-id h --json {MSGS}/local.eml", {"w": 1}),
    ("jraw email import stdin", "jmap email import --mailbox-id a --keyword '$seen'", {"w": 1, "stdin": MSG}),
    ("jraw email import received", "jmap email import --mailbox-id h --received-at 2025-02-02T10:00:00Z {MSGS}/local.eml", {"w": 1}),
    ("jraw email import upload only", "jmap email import --upload-only {MSGS}/local.eml", {"w": 1}),
    ("jraw email import upload only json", "jmap email import --upload-only --json {MSGS}/local.eml", {"w": 1}),
    ("jraw email import mailbox missing", "jmap email import --mailbox-id zzz {MSGS}/local.eml", {"w": 1}),
    ("jraw email import no mailbox", "jmap email import {MSGS}/local.eml", {"w": 1}),
    ("jraw email parse", "jmap email parse %s" % BLOB1, {}),
    ("jraw email parse json", "jmap email parse %s --json" % BLOB1, {}),
    ("jraw email parse missing", "jmap email parse nope", {}),
    # thread
    ("jraw thread get", "jmap thread get b", {}),
    ("jraw thread get json", "jmap thread get c --json", {}),
    ("jraw thread get missing", "jmap thread get zzz", {}),
    ("jraw thread get missing json", "jmap thread get b zzz --json", {}),
    # identity
    ("jraw identity get", "jmap identity get", {}),
    ("jraw identity get json", "jmap identity get --json", {}),
    ("jraw identity get id", "jmap identity get b", {}),
    ("jraw identity get missing", "jmap identity get zzz --json", {}),
    ("jraw identity create", "jmap identity create Parity test@pimalaya.org --text-signature sig", {"w": 1}),
    ("jraw identity create json", "jmap identity create Parity test@pimalaya.org --html-signature '<b>sig</b>' --json", {"w": 1}),
    ("jraw identity create foreign", "jmap identity create Eve eve@example.org", {"w": 1}),
    ("jraw identity update", "jmap identity update b --name Renamed", {"w": 1}),
    ("jraw identity update json", "jmap identity update b --text-signature t --json", {"w": 1}),
    ("jraw identity update missing", "jmap identity update zzz --name x", {}),
    ("jraw identity delete", "jmap identity delete b", {"w": 1}),
    ("jraw identity delete missing", "jmap identity delete zzz --json", {}),
    # submission
    ("jraw submission query", "jmap submission query", {}),
    ("jraw submission query json", "jmap submission query --json", {}),
    ("jraw submission query filter", "jmap submission query --undo-status final --after 2025-01-01T00:00:00Z", {}),
    ("jraw submission get missing", "jmap submission get zzz", {}),
    ("jraw submission get missing json", "jmap submission get zzz --json", {}),
    ("jraw submission create", SUBMIT, {"w": 1, "send": 1}),
    ("jraw submission create json", SUBMIT + " --json", {"w": 1, "send": 1}),
    ("jraw submission create then query", "jmap submission query --json", {"w": 1, "send": 1, "pre": "{BIN} " + SUBMIT}),
    ("jraw submission create rcpt alone", "jmap submission create {D1} --identity-id b --rcpt-to test@pimalaya.org", {}),
    ("jraw submission create identity missing", "jmap submission create {D1} --identity-id zzz --mail-from test@pimalaya.org --rcpt-to test@pimalaya.org", {"w": 1}),
    ("jraw submission create email missing", "jmap submission create {NOID} --identity-id b --mail-from test@pimalaya.org --rcpt-to test@pimalaya.org --json", {"w": 1}),
    ("jraw submission cancel missing", "jmap submission cancel zzz", {}),
    ("jraw submission cancel missing json", "jmap submission cancel zzz --json", {}),
    # vacation response
    ("jraw vacation get", "jmap vacation-response get", {}),
    ("jraw vacation get json", "jmap vacation get --json", {}),
    ("jraw vacation set", "jmap vacation-response set --enable --subject Away --text-body 'Back soon'", {"w": 1}),
    ("jraw vacation set json", "jmap vacation set --enable --html-body '<b>x</b>' --json", {"w": 1}),
    ("jraw vacation set dates", "jmap vacation set --from-date 2026-12-20T00:00:00Z --to-date 2026-12-31T00:00:00Z", {"w": 1}),
    ("jraw vacation set bad date", "jmap vacation set --from-date nope", {"w": 1}),
    ("jraw vacation set disable", "jmap vacation set --disable --json", {"w": 1}),
    ("jraw vacation set then get", "jmap vacation get --json", {"w": 1, "pre": "{BIN} jmap vacation set --enable --subject Away"}),
    ("jraw vacation set then unified", "vacation get --json", {"w": 1, "pre": "{BIN} jmap vacation set --enable --subject Away"}),
    # the session: credentials, refusals, configuration
    ("jraw secret command", "-a st-cmd jmap mailbox get a", {}),
    ("jraw secret failing", "-a failing jmap mailbox get a", {}),
    ("jraw secret failing json", "-a failing jmap mailbox get a --json", {}),
    ("jraw secret missing", "-a st-cmd-missing jmap identity get", {}),
    ("jraw secret empty", "-a st-cmd-empty jmap identity get --json", {}),
    ("jraw header", "-a st-header jmap identity get", {}),
    ("jraw bearer", "-a st-bearer jmap identity get", {}),
    ("jraw bearer json", "-a st-bearer jmap identity get --json", {}),
    ("jraw bad password", "-a {BAD} jmap mailbox query", {}),
    ("jraw bad password json", "-a {BAD} jmap request --json '{\"methodCalls\": []}'", {}),
    ("jraw down", "-a {DOWN} jmap mailbox query", {}),
    ("jraw down json", "-a {DOWN} jmap email get x --json", {}),
    ("jraw scheme", "-a scheme jmap mailbox query", {}),
    ("jraw tls on http", "-a st-tls jmap mailbox query", {}),
    ("jraw tls on http json", "-a st-tls jmap mailbox query --json", {}),
    ("jraw bare host", "-a st-bare jmap identity get", {}),
    ("jraw tls cert missing", "-a st-cert jmap identity get --json", {}),
    ("jraw well known", "-a st-wellknown jmap identity get", {}),
    ("jraw proxy down", "-a st-proxy-down jmap identity get", {}),
    ("jraw proxy secret", "-a st-proxy-secret jmap identity get", {}),
    ("jraw alpn", "-a st-alpn jmap identity get", {}),
    ("jraw no jmap block", "-a nojmap jmap identity get", {}),
    ("jraw no jmap block json", "-a nojmap jmap identity get --json", {}),
    ("jraw unknown account", "-a nope jmap identity get", {}),
    ("jraw unknown account json", "-a nope jmap mailbox query --json", {}),
    ("jraw backend flag ignored", "-b imap jmap identity get", {}),
    # sessions
    ("jraw repl session", "repl", {"w": 1, "stdin": REPL_JMAP}),
    ("jraw repl session json", "--json repl", {"w": 1, "stdin": REPL_JMAP}),
]

# `account check` over the JMAP accounts, its JMAP probe on the binding.
JCHECK = [
    ("check", "account check", {}),
    ("check json", "account check --json", {}),
    ("check jmap only", "-b jmap account check --json", {}),
    ("check imap only", "-b imap account check", {}),
    ("check smtp down", "-a st-smtp account check", {}),
    ("check smtp down json", "-a st-smtp account check --json", {}),
    ("check smtp only", "-a st-smtp -b smtp account check", {}),
    ("check bad password", "-a {BAD} account check", {}),
    ("check bad password json", "-a {BAD} account check --json", {}),
    ("check down", "-a {DOWN} account check", {}),
    ("check scheme", "-a scheme account check --json", {}),
    ("check secret command", "-a st-cmd account check", {}),
    ("check secret failing", "-a failing account check", {}),
    ("check secret missing", "-a st-cmd-missing account check --json", {}),
    ("check secret empty", "-a st-cmd-empty account check", {}),
    ("check header", "-a st-header account check", {}),
    ("check bearer", "-a st-bearer account check --json", {}),
    ("check tls on http", "-a st-tls account check", {}),
    ("check tls on http json", "-a st-tls account check --json", {}),
    ("check bare host", "-a st-bare account check", {}),
    ("check tls cert missing", "-a st-cert account check --json", {}),
    ("check well known", "-a st-wellknown account check", {}),
    ("check proxy down", "-a st-proxy-down account check", {}),
    ("check proxy secret", "-a st-proxy-secret account check --json", {}),
    ("check no jmap", "-a nojmap account check", {}),
    ("check unknown account", "-a nope account check", {}),
]

EXTRA["jmap"] += JRAW + JCHECK

# The raw `smtp` commands keep their own session in a REPL: a transaction
# spans commands until one fails, which drops the session.
REPL_SMTP = (
    "smtp raw -- NOOP\n"
    "smtp raw -- 'MAIL FROM:<test@pimalaya.org>'\n"
    "smtp raw -- 'RCPT TO:<test@pimalaya.org>'\n"
    "smtp raw -- RSET\n"
    "smtp raw -- 'MAIL FROM:<test@pimalaya.org>'\n"
    "smtp raw -- BOGUS\n"
    "smtp raw -- 'RCPT TO:<test@pimalaya.org>'\n"
    "smtp send -f test@pimalaya.org -t test@pimalaya.org {MSGS}/local.eml\n"
    "mailbox list\n"
    "smtp raw -- QUIT\n"
    "smtp raw -- NOOP\n"
    "smtp raw -- NOOP\n"
    "smtp send -f test@pimalaya.org -t nobody@pimalaya.org {MSGS}/refused.eml\n"
    "smtp raw -- NOOP\n"
)

SEND_ARGS = "-f test@pimalaya.org -t test@pimalaya.org"

# Every raw `smtp` subcommand, each flag changing its output, JSON, and the
# errors: refused commands and recipients, bad envelopes, the session
# refused (credential, port, TLS, secret, configuration), unknown accounts.
SRAW = [
    # raw
    ("sraw noop", "smtp raw -- NOOP", {}),
    ("sraw noop json", "smtp raw --json -- NOOP", {}),
    ("sraw ehlo", "smtp raw -- 'EHLO parity.example'", {}),
    ("sraw ehlo json", "smtp raw --json -- 'EHLO parity.example'", {}),
    ("sraw help", "smtp raw -- HELP", {}),
    ("sraw vrfy", "smtp raw -- 'VRFY test@pimalaya.org'", {}),
    ("sraw mail", "smtp raw -- 'MAIL FROM:<test@pimalaya.org>'", {}),
    ("sraw rcpt without mail", "smtp raw -- 'RCPT TO:<test@pimalaya.org>'", {}),
    ("sraw rset", "smtp raw -- RSET", {}),
    ("sraw data", "smtp raw -- DATA", {}),
    ("sraw bogus", "smtp raw -- BOGUS", {}),
    ("sraw bogus json", "smtp raw --json -- BOGUS", {}),
    ("sraw quit", "smtp raw -- QUIT", {}),
    ("sraw starttls", "smtp raw -- STARTTLS", {}),
    ("sraw stdin", "smtp raw", {"stdin": "NOOP\r\n"}),
    ("sraw batch", "smtp raw", {"stdin": "NOOP\r\nNOOP\r\n"}),
    ("sraw batch literal", "smtp raw -- 'NOOP\\r\\nNOOP'", {}),
    ("sraw batch json", "smtp raw --json -- 'NOOP\\nRSET'", {}),
    ("sraw empty", "smtp raw -- ''", {}),
    # send
    ("sraw send", "smtp send %s {MSGS}/local.eml" % SEND_ARGS, {"w": 1, "send": 1}),
    ("sraw send json", "smtp send %s --json {MSGS}/local.eml" % SEND_ARGS, {"w": 1, "send": 1}),
    ("sraw send stdin", "smtp send %s" % SEND_ARGS, {"w": 1, "send": 1, "stdin": SEND}),
    ("sraw send inline", "smtp send %s 'Subject: inline' '' 'body'" % SEND_ARGS, {"w": 1, "send": 1}),
    ("sraw send null path", "smtp send -f '' -t test@pimalaya.org {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("sraw send null path json", "smtp send -f '<>' -t test@pimalaya.org --json {MSGS}/local.eml", {"w": 1, "send": 1}),
    ("sraw send other envelope", "smtp send -f test@pimalaya.org -t test@pimalaya.org {MSGS}/refused.eml", {"w": 1, "send": 1}),
    ("sraw send dsn", "smtp send %s --notify success,failure --ret hdrs --envid parity-1 {MSGS}/local.eml" % SEND_ARGS, {"w": 1, "send": 1}),
    ("sraw send dsn json", "smtp send %s --notify never --ret full --json {MSGS}/local.eml" % SEND_ARGS, {"w": 1, "send": 1}),
    ("sraw send notify conflict", "smtp send %s --notify never,success {MSGS}/local.eml" % SEND_ARGS, {}),
    ("sraw send notify conflict json", "smtp send %s --notify success --notify never --json {MSGS}/local.eml" % SEND_ARGS, {}),
    ("sraw send bad envid", "smtp send %s --envid 'a+b' {MSGS}/local.eml" % SEND_ARGS, {}),
    ("sraw send bad rcpt", "smtp send -f test@pimalaya.org -t 'a b@x' {MSGS}/local.eml", {}),
    ("sraw send bad from", "smtp send -f nope -t test@pimalaya.org {MSGS}/local.eml", {}),
    ("sraw send no rcpt", "smtp send -f test@pimalaya.org {MSGS}/local.eml", {}),
    ("sraw send refused", "smtp send -f test@pimalaya.org -t nobody@pimalaya.org {MSGS}/refused.eml", {"w": 1, "send": 1}),
    ("sraw send refused json", "smtp send -f test@pimalaya.org -t nobody@pimalaya.org --json {MSGS}/refused.eml", {"w": 1, "send": 1}),
    ("sraw send half refused", "smtp send -f test@pimalaya.org -t test@pimalaya.org -t nobody@pimalaya.org {MSGS}/half.eml", {"w": 1, "send": 1}),
    ("sraw send half refused json", "smtp send -f test@pimalaya.org -t nobody@pimalaya.org -t test@pimalaya.org --json {MSGS}/half.eml", {"w": 1, "send": 1}),
    ("sraw send missing file", "smtp send %s /nonexistent/message.eml" % SEND_ARGS, {}),
    ("sraw send empty", "smtp send %s ''" % SEND_ARGS, {"w": 1, "send": 1}),
    # the session: SASL variants, refusals, configuration
    ("sraw login", "-a st-smtp-login smtp raw -- NOOP", {}),
    ("sraw authzid", "-a st-smtp-authzid smtp raw -- NOOP", {}),
    ("sraw no sasl", "-a st-smtp-nosasl smtp raw -- 'MAIL FROM:<test@pimalaya.org>'", {}),
    ("sraw no sasl send", "-a st-smtp-nosasl smtp send %s {MSGS}/local.eml" % SEND_ARGS, {"w": 1, "send": 1}),
    ("sraw anonymous", "-a st-smtp-anon smtp raw -- NOOP", {}),
    ("sraw scram", "-a st-smtp-scram smtp raw -- NOOP", {}),
    ("sraw xoauth2", "-a st-smtp-xoauth2 smtp raw -- NOOP", {}),
    ("sraw oauthbearer", "-a st-smtp-oauthbearer smtp raw --json -- NOOP", {}),
    ("sraw secret command", "-a st-smtp-cmd-ok smtp raw -- NOOP", {}),
    ("sraw secret failing", "-a st-cmd-false smtp raw -- NOOP", {}),
    ("sraw secret failing json", "-a st-cmd-false smtp raw --json -- NOOP", {}),
    ("sraw secret missing", "-a st-smtp-cmd-missing smtp raw -- NOOP", {}),
    ("sraw secret empty", "-a st-smtp-cmd-empty smtp raw --json -- NOOP", {}),
    ("sraw tls on cleartext", "-a st-smtp-tls smtp raw -- NOOP", {}),
    ("sraw tls on cleartext json", "-a st-smtp-tls smtp raw --json -- NOOP", {}),
    ("sraw tls bare host", "-a st-smtp-bare smtp raw -- NOOP", {}),
    ("sraw starttls refused", "-a st-smtp-starttls smtp raw -- NOOP", {}),
    ("sraw tls cert missing", "-a st-smtp-cert smtp raw --json -- NOOP", {}),
    ("sraw scheme", "-a st-smtp-scheme smtp raw -- NOOP", {}),
    ("sraw proxy down", "-a st-smtp-proxy-down smtp raw -- NOOP", {}),
    ("sraw proxy secret", "-a st-smtp-proxy-secret smtp raw -- NOOP", {}),
    ("sraw unix socket", "-a st-smtp-unix smtp raw -- NOOP", {}),
    ("sraw bad password", "-a {BAD} smtp raw -- NOOP", {}),
    ("sraw bad password json", "-a {BAD} smtp send %s --json {MSGS}/local.eml" % SEND_ARGS, {}),
    ("sraw smtp down", "-a st-smtp-down smtp raw -- NOOP", {}),
    ("sraw smtp down json", "-a st-smtp-down smtp send %s --json {MSGS}/local.eml" % SEND_ARGS, {}),
    ("sraw smtp bad", "-a st-smtp-bad smtp raw -- NOOP", {}),
    ("sraw down", "-a {DOWN} smtp raw --json -- NOOP", {}),
    ("sraw no smtp block", "-a st-nosmtp smtp raw -- NOOP", {}),
    ("sraw no smtp block json", "-a st-jmap smtp raw --json -- NOOP", {}),
    ("sraw unknown account", "-a nope smtp raw -- NOOP", {}),
    ("sraw unknown account json", "-a nope smtp send %s --json {MSGS}/local.eml" % SEND_ARGS, {}),
    ("sraw backend flag ignored", "-b imap smtp raw -- NOOP", {}),
    # sessions
    ("sraw repl session", "repl", {"w": 1, "send": 1, "stdin": REPL_SMTP}),
    ("sraw repl session json", "--json repl", {"w": 1, "send": 1, "stdin": REPL_SMTP}),
]

# `account check` over the SMTP variants, its SMTP probe on the binding.
SCHECK = [
    ("check smtp login", "-a st-smtp-login account check", {}),
    ("check smtp authzid", "-a st-smtp-authzid account check --json", {}),
    ("check smtp no sasl", "-a st-smtp-nosasl account check", {}),
    ("check smtp anonymous", "-a st-smtp-anon account check", {}),
    ("check smtp scram", "-a st-smtp-scram account check --json", {}),
    ("check smtp xoauth2", "-a st-smtp-xoauth2 account check", {}),
    ("check smtp oauthbearer", "-a st-smtp-oauthbearer account check", {}),
    ("check smtp secret command", "-a st-smtp-cmd-ok account check", {}),
    ("check smtp secret failing", "-a st-cmd-false -b smtp account check --json", {}),
    ("check smtp secret missing", "-a st-smtp-cmd-missing account check", {}),
    ("check smtp secret empty", "-a st-smtp-cmd-empty account check --json", {}),
    ("check smtp tls on cleartext", "-a st-smtp-tls account check", {}),
    ("check smtp tls on cleartext json", "-a st-smtp-tls account check --json", {}),
    ("check smtp bare host", "-a st-smtp-bare account check", {}),
    ("check smtp starttls refused", "-a st-smtp-starttls account check --json", {}),
    ("check smtp tls cert missing", "-a st-smtp-cert account check", {}),
    ("check smtp scheme", "-a st-smtp-scheme account check --json", {}),
    ("check smtp proxy down", "-a st-smtp-proxy-down account check", {}),
    ("check smtp proxy secret", "-a st-smtp-proxy-secret account check", {}),
    ("check smtp unix socket", "-a st-smtp-unix account check --json", {}),
    ("check smtp port down json", "-a {DOWN} -b smtp account check --json", {}),
    ("check smtp bad json", "-a st-smtp-bad -b smtp account check --json", {}),
]

EXTRA["imap"] += SRAW + SCHECK


def subst(text, ids, braces=True):
    for key in sorted(ids, key=len, reverse=True):
        text = text.replace("{%s}" % key, ids[key])
    if not braces:
        return text
    return text.replace("{{", "{").replace("}}", "}")


def sh(cmd):
    return subprocess.run(cmd, shell=True, capture_output=True)


def reset():
    for step in ("stop.sh", "start.sh"):
        done = sh(W + "/" + step)
        if done.returncode:
            sys.exit("%s failed: %s" % (step, done.stderr.decode()))
    done = subprocess.run([sys.executable, "-I", W + "/seed.py", IMAP[0],
                           str(IMAP[1]), USER, PASS], capture_output=True)
    if done.returncode:
        sys.exit("seed failed: %s" % done.stderr.decode())


def imap_state():
    imap = imaplib.IMAP4(*IMAP)
    imap.login(USER, PASS)
    out = []
    _, lines = imap.list()
    names = []
    for line in sorted(l.decode() for l in lines):
        out.append("LIST " + line)
        found = re.match(r'\((.*?)\) "(.)" (.*)$', line)
        names.append(found.group(3))
    for name in names:
        _, st = imap.status(name, "(MESSAGES UIDNEXT UIDVALIDITY UNSEEN)")
        out.append("STATUS " + b" ".join(st).decode())
        typ, _ = imap.select(name, readonly=True)
        if typ != "OK":
            out.append("SELECT %s %s" % (name, typ))
            continue
        typ, data = imap.uid("FETCH", "1:*", "(FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[])")
        for item in data:
            if isinstance(item, tuple):
                head = re.sub(rb"^\d+ \(", b"(", item[0]).decode()
                out.append("MSG %s %s\n%s" % (name, head, item[1].decode("utf-8", "backslashreplace")))
        imap.close()
    imap.logout()
    return "\n".join(out)


def jmap_call(calls):
    body = json.dumps({
        "using": ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail",
                  "urn:ietf:params:jmap:submission",
                  "urn:ietf:params:jmap:vacationresponse"],
        "methodCalls": calls,
    }).encode()
    req = urllib.request.Request(JMAP_API, data=body, headers={
        "Content-Type": "application/json",
        "Authorization": "Basic " + base64.b64encode(
            ("%s:%s" % (USER, PASS)).encode()).decode(),
    })
    with urllib.request.urlopen(req, timeout=30) as resp:
        return [r[1] for r in json.load(resp)["methodResponses"]]


def jmap_state():
    acc = {"accountId": JMAP_ACCOUNT}
    mb, em, sub, ident, vac = jmap_call([
        ["Mailbox/get", dict(acc, properties=[
            "name", "role", "parentId", "sortOrder", "isSubscribed",
            "totalEmails", "unreadEmails"]), "0"],
        ["Email/get", dict(acc, ids=None, properties=[
            "mailboxIds", "keywords", "receivedAt", "size", "blobId",
            "threadId", "subject"]), "1"],
        ["EmailSubmission/get", dict(acc, ids=None), "2"],
        ["Identity/get", dict(acc, ids=None), "3"],
        ["VacationResponse/get", dict(acc, ids=None), "4"],
    ])
    out = []
    for m in sorted(mb["list"], key=lambda m: m["id"]):
        out.append("MAILBOX " + json.dumps(m, sort_keys=True, ensure_ascii=False))
    for e in sorted(em["list"], key=lambda e: e["id"]):
        out.append("EMAIL " + json.dumps(e, sort_keys=True, ensure_ascii=False))
    for s in sorted(sub["list"], key=lambda s: s["id"]):
        out.append("SUBMISSION " + json.dumps(s, sort_keys=True, ensure_ascii=False))
    for i in ident["list"]:
        out.append("IDENTITY " + json.dumps(i, sort_keys=True, ensure_ascii=False))
    for v in vac["list"]:
        out.append("VACATION " + json.dumps(v, sort_keys=True, ensure_ascii=False))
    return "\n".join(out)


def server_state():
    for _ in range(5):
        try:
            return imap_state() + "\n" + jmap_state()
        except Exception as err:
            last = err
            time.sleep(1)
    return "STATE UNREADABLE %r" % last


def settle(minimum):
    time.sleep(minimum)
    last, same = server_state(), 0
    for _ in range(40):
        time.sleep(0.5)
        now = server_state()
        same = same + 1 if now == last else 0
        last = now
        if same >= 4:
            break
    return last


def normalize(text):
    """Replaces what each run draws anew, in v3 as in the new binary."""
    now = (time.gmtime(), time.localtime())
    for day in {time.strftime("%d %b %Y", t) for t in now}:
        for d in {day, day.lstrip("0")}:
            text = re.sub(r"Date: \w{3}, %s \d\d:\d\d:\d\d [+-]\d{4}" % d, "Date: NOW", text)
            text = re.sub(r"(\w{3}, )?%s \d\d:\d\d:\d\d [+-]\d{4}( \(\w+\))?" % d, "NOWRFC", text)
    for day in {time.strftime("%d-%b-%Y", t) for t in now}:
        text = re.sub(r"%s \d\d:\d\d:\d\d [+-]\d{4}" % day, "NOWINTERNAL", text)
    text = re.sub(r"[0-9a-f]{16}\.[0-9a-f]+\.\d+@[A-Za-z0-9.-]+", "GENERATED-MID", text)
    for stamp in {time.strftime("%Y-%m-%d", t) for t in now}:
        text = re.sub(r"%s[T ]\d\d:\d\d(:\d\d(\.\d+)?)?(Z|[+-]\d\d:?\d\d)?" % stamp, "NOWISO", text)
    text = re.sub(r"(\bid )[0-9A-Za-z]{10,}", r"\1QUEUEID", text)
    text = re.sub(r"UIDVALIDITY \d+", "UIDVALIDITY N", text)
    text = re.sub(r'"uidValidity":\d+', '"uidValidity":N', text)
    text = re.sub(r"(UID validity: +)\d+", r"\1N", text)
    text = re.sub(r"\bt=\d{10};", "t=NOW;", text)
    text = re.sub(r"(FUTURERELEASE \d+ )\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", r"\1LATER", text)
    text = re.sub(r"(?<=[\s;])b=[A-Za-z0-9+/=\s]+?;", "b=SIG;", text)
    return re.sub(r'"serverId":(\{[^{}]*\})', sort_server_id, text)


def sort_server_id(match):
    """The `serverId` of `imap id --json` with its keys sorted: Himalaya
    prints them from a hash map, in an order drawn per run (v3-bugs.md)."""
    params = json.loads(match.group(1))
    return '"serverId":' + json.dumps(dict(sorted(params.items())), ensure_ascii=False)


def normalize_blobs(text, known):
    seen = {}
    found = re.findall(r'"blobId": ?"([^"]+)"|blob successfully uploaded: (\S+)', text)
    for b in (a or u for a, u in found):
        if b not in known and b not in seen:
            seen[b] = "NEWBLOB%d" % len(seen)
    for b, name in seen.items():
        text = text.replace(b, name)
    return text


def sort_mailboxes(text):
    """Sorts the rows of each plain mailbox listing and the mailboxes array
    of each JSON one: Stalwart's order changes at each process start."""
    lines = text.split("\n")
    out, i = [], 0
    while i < len(lines):
        out.append(lines[i])
        if (lines[i].startswith("Account:  ") and i + 2 < len(lines)
                and lines[i + 1] == "" and lines[i + 2] != ""):
            out.append("")
            j = i + 2
            while j < len(lines) and lines[j] != "" and not lines[j].startswith("exit "):
                j += 1
            out.extend(sorted(lines[i + 2:j]))
            i = j
            continue
        i += 1

    def walk(value):
        if isinstance(value, dict):
            for key, item in value.items():
                if key == "mailboxes" and isinstance(item, list):
                    item.sort(key=lambda m: json.dumps(m, sort_keys=True))
                elif key == "text" and isinstance(item, str) and '"mailboxes"' in item:
                    try:
                        inner = json.loads(item)
                    except ValueError:
                        continue
                    walk(inner)
                    value[key] = json.dumps(inner, ensure_ascii=False, separators=(",", ":"))
                else:
                    walk(item)
        elif isinstance(value, list):
            for item in value:
                walk(item)

    for i, line in enumerate(out):
        if '"mailboxes"' not in line or not line.startswith("{"):
            continue
        try:
            value = json.loads(line)
        except ValueError:
            continue
        walk(value)
        out[i] = "SORTED " + json.dumps(value, ensure_ascii=False, separators=(",", ":"))
    return "\n".join(out)


ROLES = {"inbox": "INBOX", "sent": "Sent Items", "drafts": "Drafts",
         "trash": "Deleted Items"}


def unorder(text, pristine):
    """Masks the UIDs a multi-message COPY or MOVE assigns: Stalwart assigns
    them in an order of its own, which differs from run to run for one
    binary too. The new messages of a mailbox are sorted by content with
    their UID shown as NEW, and their ids masked in the envelope listings
    of that mailbox; the set of messages and every other id still count."""
    uidnext = {m: int(n) for m, n in re.findall(
        r'^STATUS "?(.*?)"? \(MESSAGES \d+ UIDNEXT (\d+)', pristine, re.M)}
    lines = text.split("\n")
    fresh = set()
    blocks, current = [], None
    for line in lines:
        found = re.match(r'^MSG "?(.*?)"? \(UID (\d+) ', line)
        if found:
            current = [found.group(1), line, []]
            blocks.append(current)
            if int(found.group(2)) >= uidnext.get(found.group(1), 1):
                fresh.add((found.group(1), found.group(2)))
                current[1] = line.replace("(UID %s " % found.group(2), "(UID NEW ", 1)
            continue
        if current is not None and re.match(r"^(STATUS|LIST|MAILBOX|EMAIL|SUBMISSION|IDENTITY|VACATION|-- readback)", line):
            current = None
        if current is not None:
            current[2].append(line)
        else:
            blocks.append(line)
    out, run = [], []

    def flush():
        run.sort(key=lambda b: b[1] + "\n" + "\n".join(b[2]))
        for b in run:
            out.append(b[1])
            out.extend(b[2])
        run.clear()

    for b in blocks:
        if isinstance(b, list):
            if run and run[-1][0] != b[0]:
                flush()
            run.append(b)
        else:
            flush()
            out.append(b)
    flush()
    mailbox = None
    for i, line in enumerate(out):
        found = re.match(r"^Mailbox:  (.*)$", line)
        if found:
            mailbox = ROLES.get(found.group(1), found.group(1))
            continue
        if line.startswith(("$ ", "-- ")):
            mailbox = None
            continue
        found = re.match(r"^(\d+)(\s)", line)
        if mailbox and found and (mailbox, found.group(1)) in fresh:
            out[i] = "#" * len(found.group(1)) + line[len(found.group(1)):]
    i = 0
    while i < len(out):
        j = i
        while j < len(out) and out[j].startswith("#"):
            j += 1
        out[i:j] = sorted(out[i:j])
        i = j + 1
    return "\n".join(out)


def tree(root):
    out = []
    for top, dirs, files in os.walk(root):
        dirs.sort()
        rel = os.path.relpath(top, root)
        if rel.startswith("home"):
            continue
        out.append("d " + rel)
        for name in sorted(files):
            with open(os.path.join(top, name), "rb") as f:
                data = f.read()
            if b"\0" in data or name.endswith(".pdf"):
                body = "sha256 " + hashlib.sha256(data).hexdigest()
            else:
                body = data.decode("utf-8", "backslashreplace")
            out.append("f %s\n%s" % (os.path.join(rel, name), body))
    return "\n".join(out)


def env():
    home = RUN + "/home"
    e = dict(os.environ)
    e.update({
        "HOME": home,
        "XDG_CONFIG_HOME": home + "/.config",
        "XDG_CACHE_HOME": home + "/.cache",
        "XDG_DATA_HOME": home + "/.local/share",
        "XDG_STATE_HOME": home + "/.local/state",
        "TZ": TZ,
        "EDITOR": "false",
        "VISUAL": "false",
        "NO_COLOR": "1",
    })
    e.pop("XDG_CONFIG_DIRS", None)
    e.pop("MAIL", None)
    return e


def readback(cfg, proto):
    out = []
    for args in (["mailbox", "list", "--counts"],
                 ["envelope", "list", "-s", "0"],
                 ["envelope", "list", "-s", "0", "-m", "sent"],
                 ["envelope", "list", "-s", "0", "-m", "drafts"],
                 ["envelope", "list", "-s", "0", "-m", "trash"],
                 ["envelope", "list", "-s", "0", "-m", "Archive"]):
        done = subprocess.run([V3, "-c", cfg] + args, capture_output=True,
                              cwd=P, env=env(), timeout=60)
        text = done.stdout.decode() + done.stderr.decode()
        if proto == "jmap" and args[0] == "mailbox":
            text = sort_mailboxes(text)
        out.append("$ v3 %s\n%s" % (" ".join(args), text))
    return "\n".join(out)


class Server:
    def __init__(self):
        self.pristine = None
        self.blobs = set()
        self.dirty = True

    def fresh(self):
        reset()
        state = normalize(server_state())
        if self.pristine is None:
            self.pristine = state
            self.blobs = set(re.findall(r'"blobId": "([^"]+)"', state))
        elif state != self.pristine:
            print("WARNING: the seeded state differs from the first seed")
            for line in list(difflib.unified_diff(
                    self.pristine.splitlines(), state.splitlines(),
                    "first", "now", lineterm="", n=0))[:20]:
                print("    " + line)
        self.dirty = False

    def ensure(self, write):
        if write or self.dirty:
            self.fresh()


def run_one(server, binary, proto, args, opts, ids):
    server.ensure(opts.get("w"))
    shutil.rmtree(RUN, ignore_errors=True)
    os.makedirs(RUN + "/home")
    cfg = ids["CFG"]
    prelude = ""
    pre = opts.get("pre")
    if pre:
        pre = subst(pre, dict(ids, BIN=binary + " -c " + cfg + " -a " + ids["A"]))
        done = subprocess.run(["sh", "-c", pre], cwd=RUN, env=env(), capture_output=True)
        prelude = "pre exit %d\n%s%s" % (
            done.returncode, done.stdout.decode("utf-8", "backslashreplace"),
            done.stderr.decode("utf-8", "backslashreplace"))
    stdin = opts.get("stdin")
    if stdin is not None:
        stdin = subst(stdin, ids, braces=False).encode()
    try:
        proc = subprocess.run([binary, "-c", cfg] + args,
                              input=stdin if stdin is not None else b"",
                              capture_output=True, cwd=RUN, env=env(), timeout=90)
        out, err, code = proc.stdout, proc.stderr, proc.returncode
    except subprocess.TimeoutExpired:
        out, err, code = b"", b"TIMEOUT", -1
    files = tree(RUN)
    state = settle(2) if opts.get("send") else server_state()
    if normalize(state) != server.pristine:
        server.dirty = True
    back = readback(cfg, proto)
    text = "%sexit %d\n-- stdout\n%s\n-- stderr\n%s\n-- files\n%s\n-- state\n%s\n-- readback\n%s\n" % (
        prelude, code, out.decode("utf-8", "backslashreplace"),
        err.decode("utf-8", "backslashreplace"), files, state, back)
    text = normalize_blobs(normalize(text), server.blobs)
    if proto == "jmap" and (opts.get("w") or opts.get("sorted")):
        text = sort_mailboxes(text)
    if opts.get("unordered"):
        text = unorder(text, server.pristine)
    return text, code


def main():
    args = sys.argv[1:]
    protos = ["imap", "jmap"]
    if args and args[0] in protos:
        protos, args = [args[0]], args[1:]
    filters = args
    os.makedirs(OUT, exist_ok=True)
    for f in ("start.sh", "stop.sh", "seed.sh", "seed.py"):
        shutil.copy(os.path.join(HERE, f), os.path.join(W, f))
    server = Server()
    same = diff = 0
    for proto in protos:
        ids = IDS[proto]
        cases = [c for c in CASES + EXTRA[proto] if c[2].get("only", proto) == proto]
        cases = [(l, a if a.startswith("-a ") else "-a {A} " + a, o) for l, a, o in cases]
        order = sorted(range(len(cases)), key=lambda n: bool(cases[n][2].get("w")))
        for n in order:
            label, args_, opts = cases[n]
            full = "%s %s" % (proto, label)
            if filters and not any(f in full for f in filters):
                continue
            argv = shlex.split(subst(args_, ids))
            texts = {}
            for name, binary in BINS:
                texts[name], code = run_one(server, binary, proto, argv, opts, ids)
            base = "%s/%s-%03d" % (OUT, proto, n)
            with open(base + ".v3", "w") as f:
                f.write(full + "\n" + " ".join(argv) + "\n" + texts["v3"])
            if texts["v3"] == texts["new"]:
                same += 1
                print("identical: %s (exit %d)" % (full, code), flush=True)
                if os.path.exists(base + ".new"):
                    os.remove(base + ".new")
            else:
                diff += 1
                with open(base + ".new", "w") as f:
                    f.write(full + "\n" + " ".join(argv) + "\n" + texts["new"])
                print("DIFFERENT: %s [%s]" % (full, base), flush=True)
                lines = list(difflib.unified_diff(
                    texts["v3"].splitlines(), texts["new"].splitlines(),
                    "v3", "new", lineterm="", n=1))
                for line in lines[:60]:
                    print("    " + line)
                if len(lines) > 60:
                    print("    ... %d more lines" % (len(lines) - 60))
    if server.dirty:
        server.fresh()
    print("%d identical, %d different" % (same, diff))


main()
