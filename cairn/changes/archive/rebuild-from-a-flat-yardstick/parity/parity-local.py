"""Compares Himalaya v3 and the io-pim binary on the local backends.

Each case runs each binary on a fresh copy of the template stores
(store-local.py) at the same path, with HOME and the XDG directories
inside the run directory, and compares stdout, stderr, the exit status
and the whole run directory afterwards (stores, mbox caches, downloads):
file names, modes and contents, SQLite databases as their dump.

The mbox caches are compared apart: a unified case only counts a
different cache, while the cases of the raw `maildir`, `mbox` and
`pimdir` commands and of `account check` (made by raw()) must match it
too, its inode and times masked.

Normalized, because v3 draws them anew on each run too: Maildir unique
names (time, counter, nanoseconds, pid, host), the time of day of an mbox
From line written today, the Date and Message-ID headers a composed
message gets, and the pimdir columns holding the current time.

Usage, from this directory:
  nix-shell -p python3 --run "python3 -I parity-local.py [FILTER...]"
A FILTER keeps the cases whose label holds it. Outputs go to OUT.
"""

import difflib
import hashlib
import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
import time

P = "/tmp/claude-1000/s/000664943403/scratchpad/parity"
HERE = os.path.dirname(os.path.abspath(__file__))
CFG = HERE + "/config-local.toml"
TPL = P + "/tpl"
RUN = P + "/run"
OUT = P + "/out"
BINS = [
    ("v3", os.environ.get("PARITY_V3", P + "/v3/himalaya")),
    ("new", os.environ.get("PARITY_NEW", P + "/new/himalaya")),
]
SQLITE = next(
    (
        "/nix/store/%s/bin/sqlite3" % d
        for d in sorted(os.listdir("/nix/store"))
        if re.match(r"^[a-z0-9]{32}-sqlite-[0-9.]+-bin$", d)
        and os.path.exists("/nix/store/%s/bin/sqlite3" % d)
    ),
    None,
)

TZ = "Asia/Kolkata"
os.environ["TZ"] = TZ
time.tzset()

IDS = {
    "md": {
        "M1": "1700000001.M01P1.host", "M2": "1700000002.M02P1.host",
        "M3": "1700000003.M03P1.host", "M4": "1700000004.M04P1.host",
        "M5": "1700000005.M05P1.host", "M6": "1700000006.M06P1.host",
        "M7": "1700000007.M07P1.host", "M8": "1700000008.M08P1.host",
        "M9": "1700000009.M09P1.host", "M10": "1700000010.M10P1.host",
        "S1": "1700000101.M01P1.host", "T1": "1700000201.M01P1.host",
        "W1": "1700000301.M01P1.host",
        "WORK": "Work", "ARCHIVE": "Archive", "DRAFTS": "Drafts",
        "NEW": "New", "A": "md", "AA": "mdalias",
        "MISSING": "mdmissing", "LOCKED": "mdlocked",
        "LOCK": "chmod 000 locked/md", "BARE": "mdbare", "BACKEND": "maildir",
        "ZEDGE": "Zedge", "Z2": "1700000402.M02P1.host",
    },
    "mbox": {
        "M1": "73ffjthkc5xzzpi4", "M2": "eyuzfmkk4mof5gtz",
        "M3": "en55iit7ibkx2v2v", "M4": "pqkscxnddj4wegof",
        "M5": "g376ujkj5c2ccdsk", "M6": "z2mx74axsnz3m7wo",
        "M7": "yzbcl3dw76jphkz6", "M8": "ethez4tmikc2rtzr",
        "M9": "nxrb53wbsbfurdnu", "M10": "iurddf2vv5drvpo6",
        "S1": "tnwm5aww2wwayy6e", "T1": "6vfzpgf7rmg5pzyf",
        "W1": "v3ecfdqo7yqtlscq",
        "WORK": "Work", "ARCHIVE": "Archive", "DRAFTS": "Drafts",
        "NEW": "New", "A": "mbox", "AA": "mboxalias",
        "MISSING": "mboxmissing", "LOCKED": "mboxlocked",
        "LOCK": "chmod 000 locked/mbox", "BARE": "mboxbare", "BACKEND": "mbox",
        "ZEDGE": "Zedge", "Z2": "wnlj3fpiiisa5ki5",
    },
    "pd": {
        "M1": "1", "M2": "2", "M3": "3", "M4": "4", "M5": "7", "M6": "8",
        "M7": "9", "M8": "12", "M9": "13", "M10": "15",
        "S1": "16", "T1": "17", "W1": "18",
        "WORK": "imap/Work", "ARCHIVE": "imap/Archive",
        "DRAFTS": "imap/Drafts", "NEW": "imap/New", "A": "pd",
        "AA": "pdalias", "MISSING": "pdmissing", "LOCKED": "pd",
        "LOCK": "chmod 000 pd", "BARE": "pdbare", "BACKEND": "pimdir",
        "ZEDGE": "imap/Zedge", "Z2": "21",
    },
}

MSG = (
    "From: Me <me@example.org>\n"
    "To: Bob <bob@example.org>\n"
    "Subject: Added\n"
    "Date: Thu, 19 Nov 2026 10:00:00 +0000\n"
    "Message-ID: <added@example.org>\n"
    "\n"
    "added body\n"
)

REPL = (
    "mailbox list --counts\n"
    "mailbox create {NEW}\n"
    "mailbox create {NEW}\n"
    "flag add {M1} -f flagged\n"
    "envelope list -s 3\n"
    "message move {M1} -t {WORK}\n"
    "envelope list -m {WORK}\n"
    "envelope search from:eve\n"
    "message read {M3} --seen\n"
    "message read nope\n"
    "mailbox rename {WORK} Job\n"
    "mailbox delete {ARCHIVE}\n"
    "mailbox list --counts\n"
    "attachment list {M4}\n"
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
    + mcp_call(6, "message_move", '{"message-ids":["{M1}"],"to":"{WORK}"}')
    + mcp_call(7, "envelope_search", '{"mailbox":"{WORK}","query":["from:alice"]}')
    + mcp_call(8, "mailbox_create", '{"name":"{NEW}"}')
    + mcp_call(9, "message_read", '{"message-id":"nope"}')
    + mcp_call(10, "attachment_list", '{"message-id":"{M4}"}')
    + mcp_call(11, "mailbox_list", '{}')
)

# (label, arguments, options): options may hold `stdin` (bytes) and
# `pre` (a shell line run in the run directory before the binary).
CASES = [
    # mailbox list
    ("mailbox list", "mailbox list", {}),
    ("mailbox list json", "mailbox list --json", {}),
    ("mailbox list counts", "mailbox list --counts", {}),
    ("mailbox list counts json", "mailbox list --counts --json", {}),
    ("mailbox list alias", "-a {AA} mailbox list", {}),
    # mailbox create
    ("mailbox create", "mailbox create {NEW}", {}),
    ("mailbox create json", "mailbox create {NEW} --json", {}),
    ("mailbox create duplicate", "mailbox create {WORK}", {}),
    ("mailbox create duplicate json", "mailbox create {WORK} --json", {}),
    ("mailbox create parent", "mailbox create Sub --parent {WORK}", {}),
    ("mailbox create parent json", "mailbox create Sub --parent {WORK} --json", {}),
    ("mailbox create parent missing", "mailbox create Sub --parent Nope", {}),
    ("mailbox create slash", "mailbox create a/b", {}),
    ("mailbox create inbox", "mailbox create INBOX", {}),
    ("mailbox create empty", "mailbox create ''", {}),
    # mailbox rename
    ("mailbox rename", "mailbox rename {WORK} Job", {}),
    ("mailbox rename json", "mailbox rename {WORK} Job --json", {}),
    ("mailbox rename missing", "mailbox rename Nope Job", {}),
    ("mailbox rename missing json", "mailbox rename Nope Job --json", {}),
    ("mailbox rename onto existing", "mailbox rename {WORK} Sent", {}),
    ("mailbox rename inbox", "mailbox rename INBOX Job", {}),
    ("mailbox rename alias", "-a {AA} mailbox rename boss Job", {}),
    # mailbox delete
    ("mailbox delete empty", "mailbox delete {ARCHIVE}", {}),
    ("mailbox delete empty json", "mailbox delete {ARCHIVE} --json", {}),
    ("mailbox delete full", "mailbox delete {WORK}", {}),
    ("mailbox delete missing", "mailbox delete Nope", {}),
    ("mailbox delete missing json", "mailbox delete Nope --json", {}),
    ("mailbox delete inbox", "mailbox delete INBOX", {}),
    ("mailbox delete role", "mailbox delete trash", {}),
    # envelope list
    ("envelope list", "envelope list", {}),
    ("envelope list json", "envelope list --json", {}),
    ("envelope list recipient", "envelope list -r", {}),
    ("envelope list attachment", "envelope list --has-attachment", {}),
    ("envelope list attachment json", "envelope list --has-attachment --json", {}),
    ("envelope list page", "envelope list -s 3 -p 2", {}),
    ("envelope list page json", "envelope list -s 3 -p 2 --json", {}),
    ("envelope list last page", "envelope list -s 3 -p 4", {}),
    ("envelope list past page", "envelope list -s 3 -p 5", {}),
    ("envelope list past page json", "envelope list -s 3 -p 5 --json", {}),
    ("envelope list all", "envelope list -s 0", {}),
    ("envelope list token", "envelope list -s 4 --page-token 2", {}),
    ("envelope list bad token", "envelope list --page-token x", {}),
    ("envelope list bad token json", "envelope list --page-token 0 --json", {}),
    ("envelope list sent", "envelope list -m Sent", {}),
    ("envelope list sent role", "envelope list -m sent -r --json", {}),
    ("envelope list work", "envelope list -m {WORK}", {}),
    ("envelope list empty", "envelope list -m {ARCHIVE}", {}),
    ("envelope list empty json", "envelope list -m {ARCHIVE} --json", {}),
    ("envelope list missing", "envelope list -m Nope", {}),
    ("envelope list missing json", "envelope list -m Nope --json", {}),
    ("envelope list alias", "-a {AA} envelope list -m boss", {}),
    ("envelope list alias page size", "-a {AA} envelope list", {}),
    ("envelope list alias page 2 json", "-a {AA} envelope list -p 2 --json", {}),
    # envelope search
    ("search none", "envelope search", {}),
    ("search word", "envelope search hello", {}),
    ("search subject", "envelope search subject:report", {}),
    ("search from", "envelope search from:alice", {}),
    ("search from domain", "envelope search from:@example.org --sort sender", {}),
    ("search to", "envelope search to:bob", {}),
    ("search cc", "envelope search cc:carol", {}),
    ("search with", "envelope search with:bob --json", {}),
    ("search unread", "envelope search is:unread", {}),
    ("search read", "envelope search is:read --sort oldest-first", {}),
    ("search flagged", "envelope search is:flagged", {}),
    ("search answered", "envelope search is:answered", {}),
    ("search draft", "envelope search is:draft", {}),
    ("search tag", "envelope search tag:work", {}),
    ("search attachment", "envelope search has:attachment", {}),
    ("search attachment json", "envelope search has:attachment --has-attachment --json", {}),
    ("search date day", "envelope search date:2026-11-13", {}),
    ("search date range", "envelope search date:2026-11-11..2026-11-15", {}),
    ("search date open", "envelope search date:2026-11-15..", {}),
    ("search date instant", "envelope search date:2026-11-12T23:15-05:00", {}),
    ("search mid", "envelope search mid:m4@example.org", {}),
    ("search mid brackets", "envelope search 'mid:<m2@example.org>'", {}),
    ("search body", "envelope search body:desk", {}),
    ("search phrase", "envelope search '\"plain version\"'", {}),
    ("search prefix", "envelope search 'rep*'", {}),
    ("search or", "envelope search from:alice or from:eve", {}),
    ("search not", "envelope search not is:read", {}),
    ("search minus", "envelope search -- -is:read", {}),
    ("search group", "envelope search '(' from:alice or from:dave ')' is:read", {}),
    ("search sort title", "envelope search --sort title", {}),
    ("search sort sender json", "envelope search --sort sender --json", {}),
    ("search sort newest", "envelope search --sort newest-first -s 4", {}),
    ("search sort oldest page", "envelope search --sort oldest-first -s 4 -p 2", {}),
    ("search sort relevance", "envelope search hello --sort relevance", {}),
    ("search page", "envelope search is:read -s 2 -p 2", {}),
    ("search page json", "envelope search is:read -s 2 -p 2 --json", {}),
    ("search token", "envelope search is:read -s 2 --page-token 3", {}),
    ("search bad token", "envelope search is:read --page-token y", {}),
    ("search mailbox", "envelope search -m Sent bob", {}),
    ("search mailbox missing", "envelope search -m Nope bob", {}),
    ("search invalid", "envelope search 'from:'", {}),
    ("search invalid json", "envelope search '(' --json", {}),
    ("search reserved", "envelope search '~x'", {}),
    ("search unknown field", "envelope search foo:bar", {}),
    ("search recipient", "envelope search -r is:read", {}),
    # flag
    ("flag add", "flag add {M1} -f flagged", {}),
    ("flag add json", "flag add {M1} {M3} -f flagged -f seen --json", {}),
    ("flag add answered", "flag add {M3} -f answered", {}),
    ("flag add draft", "flag add {M1} -f draft", {}),
    ("flag add mailbox", "flag add -m Sent {S1} -f flagged", {}),
    ("flag add missing id", "flag add nope -f seen", {}),
    ("flag add missing id json", "flag add nope {M1} -f seen --json", {}),
    ("flag add missing mailbox", "flag add -m Nope {M1} -f seen", {}),
    ("flag add junk", "flag add {M1} -f junk", {}),
    ("flag add keyword", "flag add {M1} -f work", {}),
    ("flag add important", "flag add {M1} -f important", {}),
    ("flag remove", "flag remove {M2} -f answered", {}),
    ("flag remove json", "flag remove {M2} {M4} -f seen --json", {}),
    ("flag remove absent", "flag remove {M3} -f seen", {}),
    ("flag set", "flag set {M4} -f seen -f draft", {}),
    ("flag set json", "flag set {M4} {M1} -f answered --json", {}),
    ("flag set missing id", "flag set nope -f seen", {}),
    # message add
    ("message add", "message add -m {WORK}", {"stdin": MSG}),
    ("message add json", "message add -m {WORK} --json", {"stdin": MSG}),
    ("message add flags", "message add -m {WORK} -f seen -f flagged", {"stdin": MSG}),
    ("message add arg", "message add -m INBOX 'Subject: arg\n\nbody'", {}),
    ("message add role", "message add -m sent", {"stdin": MSG}),
    ("message add missing mailbox", "message add -m Nope", {"stdin": MSG}),
    ("message add missing mailbox json", "message add -m Nope --json", {"stdin": MSG}),
    ("message add empty", "message add -m {WORK} ''", {}),
    ("message add file", "message add -m {WORK} /nonexistent.eml", {}),
    ("message add send", "message add -m {WORK} --send", {"stdin": MSG}),
    # message copy
    ("message copy", "message copy {M1} -t {WORK}", {}),
    ("message copy json", "message copy {M1} {M4} -t {WORK} --json", {}),
    ("message copy from", "message copy -f Sent {S1} -t {WORK}", {}),
    ("message copy missing id", "message copy nope -t {WORK}", {}),
    ("message copy missing id json", "message copy nope {M1} -t {WORK} --json", {}),
    ("message copy missing target", "message copy {M1} -t Nope", {}),
    ("message copy missing source", "message copy -f Nope {M1} -t {WORK}", {}),
    ("message copy same", "message copy {M1} -t INBOX", {}),
    # message move
    ("message move", "message move {M1} -t {WORK}", {}),
    ("message move json", "message move {M1} {M4} -t {WORK} --json", {}),
    ("message move from", "message move -f Sent {S1} -t {ARCHIVE}", {}),
    ("message move missing id", "message move nope -t {WORK}", {}),
    ("message move missing id json", "message move nope {M1} -t {WORK} --json", {}),
    ("message move missing target", "message move {M1} -t Nope", {}),
    ("message move same", "message move {M1} -t INBOX", {}),
    ("message move alias", "-a {AA} message move {M1} -t boss", {}),
    # message delete
    ("message delete", "message delete {M1}", {}),
    ("message delete json", "message delete {M1} {M3} --json", {}),
    ("message delete trash", "message delete -m Trash {T1}", {}),
    ("message delete trash json", "message delete -m trash {T1} --json", {}),
    ("message delete missing id", "message delete nope", {}),
    ("message delete missing id json", "message delete nope {M1} --json", {}),
    ("message delete missing mailbox", "message delete -m Nope {M1}", {}),
    ("message delete alias", "-a {AA} message delete {M1}", {}),
    # message read
    ("message read", "message read {M1}", {}),
    ("message read json", "message read {M1} --json", {}),
    ("message read unseen", "message read {M3}", {}),
    ("message read seen", "message read {M3} --seen", {}),
    ("message read seen json", "message read {M3} --seen --json", {}),
    ("message read raw", "message read {M10} --raw", {}),
    ("message read raw json", "message read {M4} --raw --json", {}),
    ("message read multipart", "message read {M4}", {}),
    ("message read multipart json", "message read {M4} --json", {}),
    ("message read html", "message read {M6}", {}),
    ("message read html json", "message read {M6} --json", {}),
    ("message read files", "message read {M7} --json", {}),
    ("message read rfc822", "message read {M9}", {}),
    ("message read encoded", "message read {M10}", {}),
    ("message read undated", "message read {M5} --json", {}),
    ("message read reply", "message read {M2} --json", {}),
    ("message read mailbox", "message read -m Sent {S1}", {}),
    ("message read missing id", "message read nope", {}),
    ("message read missing id json", "message read nope --json", {}),
    ("message read missing mailbox", "message read -m Nope {M1}", {}),
    # message write
    ("write print", "message write -t bob@example.org -s Hello --body Hi", {}),
    ("write print json", "message write -t bob@example.org -s Hello --body Hi --json", {}),
    ("write stdin", "message write -t bob@example.org -s Hello", {"stdin": "from stdin\n"}),
    ("write attach", "message write -t bob@example.org -s Att --body Hi --attach /tmp/claude-1000/s/000664943403/scratchpad/parity/run/att.txt", {"pre": "printf 'attached\\n' >att.txt"}),
    ("write save", "message write -t bob@example.org -s Saved --body Hi --save {DRAFTS}", {}),
    ("write save json", "message write -t bob@example.org -s Saved --body Hi --save {DRAFTS} --json", {}),
    ("write save role", "message write -t bob@example.org -s Saved --body Hi --save drafts", {}),
    ("write save missing", "message write -t bob@example.org -s Saved --body Hi --save Nope", {}),
    ("write send", "message write -t bob@example.org -s Sent --body Hi --send", {}),
    ("write send json", "message write -t bob@example.org -s Sent --body Hi --send --json", {}),
    ("write send no save", "message write -t bob@example.org -s Sent --body Hi --send --no-save", {}),
    ("write send smtp refused", "-a mdsmtp message write -t bob@example.org -s Sent --body Hi --send", {}),
    ("write signature", "message write -t bob@example.org -s Sig --body Hi --signature Bye --save {DRAFTS}", {}),
    # message reply
    ("reply print", "message reply {M2} --body Thanks", {}),
    ("reply print json", "message reply {M2} --body Thanks --json", {}),
    ("reply all", "message reply {M10} -A --body Thanks", {}),
    ("reply all json", "message reply {M2} -A --body Thanks --json", {}),
    ("reply undated", "message reply {M5} --body Thanks", {}),
    ("reply style bad", "message reply {M1} -P interleaved --body Thanks", {}),
    ("reply style bottom", "message reply {M1} -P bottom --body Thanks", {}),
    ("reply style none", "message reply {M2} -P none --body Thanks --json", {}),
    ("reply headline", "message reply {M1} -Q 'On {{date}}, {{sender}} wrote:' --body Thanks", {}),
    ("reply save", "message reply {M1} --body Thanks --save {DRAFTS}", {}),
    ("reply send", "message reply {M1} --body Thanks --send", {}),
    ("reply missing id", "message reply nope --body Thanks", {}),
    ("reply mailbox", "message reply -m Sent {S1} --body Again", {}),
    # message forward
    ("forward print", "message forward {M4} -t bob@example.org --body FYI", {}),
    ("forward print json", "message forward {M4} -t bob@example.org --body FYI --json", {}),
    ("forward no attachments", "message forward {M4} -t bob@example.org --no-attachments --body FYI", {}),
    ("forward rfc822", "message forward {M9} -t bob@example.org --body FYI", {}),
    ("forward plain", "message forward {M1} -t bob@example.org", {}),
    ("forward save", "message forward {M4} -t bob@example.org --save {DRAFTS}", {}),
    ("forward send", "message forward {M1} -t bob@example.org --send", {}),
    ("forward missing id", "message forward nope -t bob@example.org", {}),
    # message send
    ("send", "message send", {"stdin": MSG}),
    ("send json", "message send --json", {"stdin": MSG}),
    ("send no save", "message send --no-save", {"stdin": MSG}),
    ("send smtp refused", "-a mdsmtp message send", {"stdin": MSG}),
    # attachment
    ("attachment list", "attachment list {M4}", {}),
    ("attachment list json", "attachment list {M4} --json", {}),
    ("attachment list files", "attachment list {M7}", {}),
    ("attachment list inline", "attachment list {M6} --inline --json", {}),
    ("attachment list none", "attachment list {M1}", {}),
    ("attachment list none json", "attachment list {M1} --json", {}),
    ("attachment list rfc822", "attachment list {M9}", {}),
    ("attachment list missing id", "attachment list nope", {}),
    ("attachment list missing mailbox", "attachment list -m Nope {M4}", {}),
    ("attachment download", "attachment download {M4}", {}),
    ("attachment download json", "attachment download {M4} --json", {}),
    ("attachment download dir", "attachment download {M7} -d /tmp/claude-1000/s/000664943403/scratchpad/parity/run/dl2", {}),
    ("attachment download one", "attachment download {M4} 3", {}),
    ("attachment download two json", "attachment download {M7} 3 4 --json", {}),
    ("attachment download stdout", "attachment download {M4} 4 --stdout", {}),
    ("attachment download stdout json", "attachment download {M4} 3 --stdout --json", {}),
    ("attachment download text part", "attachment download {M4} 2", {}),
    ("attachment download inline", "attachment download {M6} --inline", {}),
    ("attachment download bad id", "attachment download {M4} 9", {}),
    ("attachment download none", "attachment download {M1}", {}),
    ("attachment download missing id", "attachment download nope", {}),
    ("attachment download new dir", "attachment download {M4} -d /tmp/claude-1000/s/000664943403/scratchpad/parity/run/dl3/sub", {}),
    ("attachment download dir is file", "attachment download {M4} -d /tmp/claude-1000/s/000664943403/scratchpad/parity/run/afile", {"pre": "touch afile"}),
    ("write attach missing", "message write -t b@example.org --body x --attach /nonexistent.bin", {}),
    ("forward attach", "message forward {M1} -t b@example.org --attach /tmp/claude-1000/s/000664943403/scratchpad/parity/run/att.txt --save {DRAFTS}", {"pre": "printf 'attached\\n' >att.txt"}),
    ("attachment download twice", "attachment download {M4}", {"pre": "mkdir -p dl && printf old >dl/r.pdf"}),
    # vacation
    ("vacation get", "vacation get", {}),
    ("vacation get json", "vacation get --json", {}),
    ("vacation set", "vacation set --enable", {}),
    # accounts without aliases (pimdir: a store declaring nothing)
    ("bare mailbox create", "-a {BARE} mailbox create {NEW}", {}),
    ("bare message delete", "-a {BARE} message delete {M1}", {}),
    ("bare message copy", "-a {BARE} message copy {M1} -t {WORK} --json", {}),
    ("bare flag add", "-a {BARE} flag add {M1} -f junk", {}),
    ("bare envelope list role", "-a {BARE} envelope list -m sent", {}),
    ("bare write save role", "-a {BARE} message write -t b@example.org --body x --save drafts", {}),
    ("bare send", "-a {BARE} message send", {"stdin": MSG}),
    ("bare envelope list local tz", "-a {BARE} envelope list -s 4", {}),
    ("bare envelope list local tz json", "-a {BARE} envelope list -s 4 --json", {}),
    ("bare message read local tz", "-a {BARE} message read {M10}", {}),
    # sequences: a write by the binary under test, then a read
    ("seq flag then list", "envelope list -s 4", {"pre": "{BIN} -a {A} flag add {M10} {M9} -f flagged"}),
    ("seq add then list", "envelope list -m {WORK} --json", {"pre": "{BIN} -a {A} message add -m {WORK} -f seen 'Subject: seq\n\nx'"}),
    ("seq move then list", "envelope list -m {WORK}", {"pre": "{BIN} -a {A} message move {M1} {M2} -t {WORK}"}),
    ("seq copy then search", "envelope search -m {WORK} from:alice", {"pre": "{BIN} -a {A} message copy {M1} -t {WORK}"}),
    ("seq delete then list trash", "envelope list -m trash", {"pre": "{BIN} -a {A} message delete {M1}"}),
    ("seq rename then list", "mailbox list --counts", {"pre": "{BIN} -a {A} mailbox rename {WORK} Job"}),
    ("seq seen then search", "envelope search is:unread", {"pre": "{BIN} -a {A} message read {M3} --seen"}),
    ("seq set then read", "message read {M4} --json", {"pre": "{BIN} -a {A} flag set {M4} -f answered"}),
    ("message parse", "message parse --json", {"stdin": MSG}),
    # sessions: the REPL and the MCP server keep one storage open
    ("repl session", "repl", {"stdin": REPL}),
    ("repl session json", "--json repl", {"stdin": REPL}),
    ("mcp session", "mcp --allow-write", {"stdin": MCP}),
    ("mcp session read only", "mcp", {"stdin": MCP}),
    # malformed encoded words (owner ruling of 2026-12-15: left to mime-rs)
    ("edge envelope list", "envelope list -m {ZEDGE}", {}),
    ("edge envelope list json", "envelope list -m {ZEDGE} --json", {}),
    ("edge search", "envelope search -m {ZEDGE} from:b", {}),
    ("edge read", "message read -m {ZEDGE} {Z2} --json", {}),
    # the backend flag
    ("backend flag own", "-b {BACKEND} envelope list -s 2", {}),
    ("backend flag other", "-b imap envelope list", {}),
    ("backend flag other json", "-b jmap mailbox list --json", {}),
    # errors
    ("missing store mailbox list", "-a {MISSING} mailbox list", {}),
    ("missing store envelope list", "-a {MISSING} envelope list --json", {}),
    ("missing store read", "-a {MISSING} message read {M1}", {}),
    ("missing store add", "-a {MISSING} message add -m INBOX", {"stdin": MSG}),
    ("missing store create", "-a {MISSING} mailbox create X", {}),
    ("unreadable store mailbox list", "-a {LOCKED} mailbox list", {"pre": "{LOCK}"}),
    ("unreadable store envelope list", "-a {LOCKED} envelope list", {"pre": "{LOCK}"}),
    ("unreadable store json", "-a {LOCKED} envelope list --json", {"pre": "{LOCK}"}),
    ("unreadable store search", "-a {LOCKED} envelope search hello", {"pre": "{LOCK}"}),
    ("bad account", "-a nope mailbox list", {}),
    ("bad account json", "-a nope envelope list --json", {}),
    ("empty account", "-a empty mailbox list", {}),
    ("empty account json", "-a empty envelope list --json", {}),
]

NESTED_PP = ("mkdir -p pp/.Work.Sub/cur pp/.Work.Sub/new pp/.Work.Sub/tmp && cp"
             " pp/.Sent/cur/* pp/.Work.Sub/cur/")
NESTED_FS = ("mkdir -p md/Work/Sub/cur md/Work/Sub/new md/Work/Sub/tmp && cp"
             " md/Sent/cur/* md/Work/Sub/cur/")
HEADER_KW = ("printf 'Message-ID: <k1@example.org>\\nFrom: k@example.org\\n"
             "Subject: keyworded\\nX-Keywords: work, $Important\\n"
             "Date: Mon, 02 Nov 2026 09:00:00 +0000\\n\\nx\\n'"
             " >md/cur/1700000099.M99P1.host:2,S")

KEYWORDS = ("printf '0 $Important\\n' >md/dovecot-keywords && mv"
            " md/cur/1700000001.M01P1.host:2,S md/cur/1700000001.M01P1.host:2,Sa")

REFUSED = ("{SQLITE} pd/pimdir.db \"UPDATE capabilities SET support = 'none',"
           " detail = 'the server refuses it' WHERE capability IN"
           " ('collection.create', 'mail.flags.junk', 'mail.message.copy',"
           " 'mail.submit'); UPDATE capabilities SET support = 'partial',"
           " detail = 'not across accounts' WHERE capability ="
           " 'mail.message.move'\" && test \"$({SQLITE} pd/pimdir.db"
           " \"SELECT count(*) FROM capabilities WHERE support != 'full'\")\" = 5")

UNKNOWN = ("{SQLITE} pd/pimdir.db \"UPDATE items SET flags_known = 0, marks = 0,"
           " keywords = '' WHERE seq = 1\"")

EXTRA = {
    "md": [
        ("mdkw flag add important", "-a mdkw flag add {M1} -f important", {}),
        ("mdkw flag add keywords", "-a mdkw flag add {M1} {M2} -f important -f junk --json", {}),
        ("mdkw flag remove keyword", "-a mdkw flag remove {M1} -f important", {"pre": KEYWORDS}),
        ("mdkw flag set keyword", "-a mdkw flag set {M1} -f junk", {"pre": KEYWORDS}),
        ("mdkw envelope list", "-a mdkw envelope list --json", {"pre": KEYWORDS}),
        ("mdkw message read", "-a mdkw message read {M1} --json", {"pre": KEYWORDS}),
        ("mdkw message add", "-a mdkw message add -m Work -f important", {"stdin": MSG}),
        ("pp mailbox list", "-a pp mailbox list --counts", {}),
        ("pp mailbox create", "-a pp mailbox create New", {}),
        ("pp mailbox create parent", "-a pp mailbox create Sub --parent Work", {}),
        ("pp mailbox rename", "-a pp mailbox rename Work Job", {}),
        ("pp mailbox delete", "-a pp mailbox delete Archive", {}),
        ("pp envelope list", "-a pp envelope list -m Sent", {}),
        ("pp message move", "-a pp message move {M1} -t Work", {}),
        ("pp message delete", "-a pp message delete {M1}", {}),
        ("pp message add", "-a pp message add -m Work", {"stdin": MSG}),
        ("pp flag add", "-a pp flag add {M3} -f seen", {}),
        ("pp rename nested", "-a pp mailbox rename Work Job", {"pre": NESTED_PP}),
        ("pp delete nested", "-a pp mailbox delete Work", {"pre": NESTED_PP}),
        ("pp list nested", "-a pp mailbox list --json", {"pre": NESTED_PP}),
        ("pp list nested child", "-a pp envelope list -m Work.Sub", {"pre": NESTED_PP}),
        ("fs rename nested", "mailbox rename Work Job", {"pre": NESTED_FS}),
        ("fs delete nested", "mailbox delete Work --json", {"pre": NESTED_FS}),
        ("fs list nested", "mailbox list --counts", {"pre": NESTED_FS}),
        ("fs list nested child", "envelope list -m Work/Sub", {"pre": NESTED_FS}),
        ("fs create nested twice", "mailbox create Sub --parent Work", {"pre": NESTED_FS}),
        ("header keywords list", "-a mdhdr envelope list --json", {"pre": HEADER_KW}),
        ("header keywords add", "-a mdhdr flag add {M1} -f important", {"pre": HEADER_KW}),
        ("header keywords search", "-a mdhdr envelope search tag:work", {"pre": HEADER_KW}),
        ("inbox alias list", "-a mdinbox mailbox list", {}),
        ("inbox alias envelope list", "-a mdinbox envelope list -s 2", {}),
        ("inbox alias read", "-a mdinbox message read -m inbox {M1}", {}),
        ("dovecot keywords file list", "-a mdkw envelope list --json -s 1", {"pre": "printf '0 work\\n1 $Junk\\n' >md/dovecot-keywords && mv md/cur/1700000010.M10P1.host:2,S md/cur/1700000010.M10P1.host:2,Sab"}),
        ("unreadable mailbox", "mailbox list --counts", {"pre": "chmod 000 md/Work"}),
        ("unreadable message", "envelope list", {"pre": "chmod 000 md/cur/1700000004.M04P1.host:2,FS"}),
        ("unreadable message json", "envelope list --json", {"pre": "chmod 000 md/cur/1700000004.M04P1.host:2,FS"}),
        ("unreadable message search", "envelope search is:read", {"pre": "chmod 000 md/cur/1700000004.M04P1.host:2,FS"}),
        ("unreadable message read", "message read {M4}", {"pre": "chmod 000 md/cur/1700000004.M04P1.host:2,FS"}),
        ("readonly mailbox add", "message add -m Work", {"stdin": MSG, "pre": "chmod 500 md/Work/cur md/Work/tmp md/Work/new"}),
        ("readonly flag", "flag add {M1} -f flagged", {"pre": "chmod 500 md/cur"}),
        ("readonly flag json", "flag add {M1} {M2} -f flagged --json", {"pre": "chmod 500 md/cur"}),
        ("readonly add json", "message add -m Work --json", {"stdin": MSG, "pre": "chmod 500 md/Work/cur md/Work/tmp md/Work/new"}),
        ("readonly move target", "message move {M1} -t Work --json", {"pre": "chmod 500 md/Work/cur md/Work/tmp md/Work/new"}),
        ("readonly move source", "message move {M1} -t Work", {"pre": "chmod 500 md/cur"}),
        ("readonly copy target", "message copy {M1} {M2} -t Work", {"pre": "chmod 500 md/Work/cur md/Work/tmp md/Work/new"}),
        ("readonly delete", "message delete {M1} --json", {"pre": "chmod 500 md/cur"}),
        ("readonly create", "mailbox create New --json", {"pre": "chmod 500 md"}),
        ("readonly rename", "mailbox rename Work Job", {"pre": "chmod 500 md"}),
        ("readonly delete mailbox", "mailbox delete Archive", {"pre": "chmod 500 md"}),
        ("readonly seen", "message read {M3} --seen", {"pre": "chmod 500 md/new md/cur"}),
        ("readonly seen json", "message read {M3} --seen --json", {"pre": "chmod 500 md/new md/cur"}),
        ("readonly save", "message write -t b@example.org --body x --save Drafts", {"pre": "chmod 500 md/Drafts/tmp"}),
    ],
    "mbox": [
        ("mboxtb mailbox list", "-a mboxtb mailbox list", {}),
        ("mboxtb mailbox create parent", "-a mboxtb mailbox create Sub --parent Work", {}),
        ("mboxtb mailbox rename", "-a mboxtb mailbox rename Work Job", {"pre": "mkdir -p mbox/root/Work.sbd && cp mbox/root/Sent mbox/root/Work.sbd/Sub"}),
        ("mboxtb mailbox delete", "-a mboxtb mailbox delete Work", {"pre": "mkdir -p mbox/root/Work.sbd && cp mbox/root/Sent mbox/root/Work.sbd/Sub"}),
        ("mboxtb envelope list sub", "-a mboxtb envelope list -m Work/Sub", {"pre": "mkdir -p mbox/root/Work.sbd && cp mbox/root/Sent mbox/root/Work.sbd/Sub"}),
        ("busy lock", "flag add {M1} -f flagged", {"pre": "touch mbox/spool.lock"}),
        ("unreadable mailbox", "mailbox list --counts", {"pre": "chmod 000 mbox/root/Work"}),
        ("unreadable spool", "envelope list", {"pre": "chmod 000 mbox/spool"}),
        ("readonly spool flag", "flag add {M1} -f flagged", {"pre": "chmod 400 mbox/spool"}),
        ("readonly spool flag json", "flag add {M1} -f flagged --json", {"pre": "chmod 400 mbox/spool"}),
        ("readonly spool dir flag", "flag add {M1} -f flagged", {"pre": "chmod 500 mbox"}),
        ("readonly target add", "message add -m Work --json", {"stdin": MSG, "pre": "chmod 400 mbox/root/Work"}),
        ("readonly target move", "message move {M1} -t Work", {"pre": "chmod 400 mbox/root/Work"}),
        ("readonly source move", "message move {M1} -t Work --json", {"pre": "chmod 500 mbox && chmod 400 mbox/spool"}),
        ("readonly root create", "mailbox create New", {"pre": "chmod 500 mbox/root"}),
        ("readonly root rename", "mailbox rename Work Job --json", {"pre": "chmod 500 mbox/root"}),
        ("readonly root delete", "mailbox delete Archive", {"pre": "chmod 500 mbox/root"}),
        ("readonly seen", "message read {M3} --seen --json", {"pre": "chmod 400 mbox/spool"}),
        ("mboxo add", "-a mboxo message add -m Work -f flagged", {"stdin": MSG + "From the body\n>From quoted\n"}),
        ("mboxo move", "-a mboxo message move {M1} {M4} -t Work", {}),
        ("mboxo delete", "-a mboxo message delete {M2}", {}),
        ("mboxo read", "-a mboxo message read {M1}", {}),
        ("mboxcl2 add", "-a mboxcl2 message add -m Work", {"stdin": MSG + "From the body\n"}),
        ("mboxcl2 flag", "-a mboxcl2 flag add {M1} {M3} -f answered -f seen", {}),
        ("mboxcl2 move", "-a mboxcl2 message move {M1} -t Work --json", {}),
        ("mboxcl2 copy", "-a mboxcl2 message copy {M4} -t Archive", {}),
        ("mboxcl2 delete", "-a mboxcl2 message delete {M2}", {}),
        ("mboxcl add", "-a mboxcl message add -m Work", {"stdin": MSG}),
        ("mboxcl flag nolock", "-a mboxcl flag set {M1} -f draft", {"pre": "touch mbox/spool.lock"}),
        ("busy lock json", "message delete {M1} --json", {"pre": "touch mbox/spool.lock"}),
        ("busy lock read", "message read {M1}", {"pre": "touch mbox/spool.lock"}),
        ("busy lock list", "envelope list -s 2", {"pre": "touch mbox/spool.lock"}),
        ("cache stale", "envelope list", {"pre": "printf 'From x@y Tue Nov 10 09:00:00 2026\\nSubject: appended\\nDate: Fri, 20 Nov 2026 09:00:00 +0000\\n\\nx\\n\\n' >>mbox/spool"}),
    ],
    "pd": [
        ("pdother mailbox list", "-a pdother mailbox list", {}),
        ("pdother envelope list", "-a pdother envelope list", {}),
        ("pd refused create", "mailbox create {NEW}", {"pre": REFUSED}),
        ("pd refused create json", "mailbox create {NEW} --json", {"pre": REFUSED}),
        ("pd refused junk", "flag add {M1} -f junk", {"pre": REFUSED}),
        ("pd refused copy", "message copy {M1} -t {WORK}", {"pre": REFUSED}),
        ("pd partial move", "message move {M1} -t {WORK} --json", {"pre": REFUSED}),
        ("pd refused send", "message send", {"stdin": MSG, "pre": REFUSED}),
        ("pd refused write send", "message write -t b@example.org --body x --send", {"pre": REFUSED}),
        ("pd queued then listed", "envelope list -m {WORK} --json", {"pre": "{BIN} -a pd message add -m {WORK} 'Subject: queued\n\nx' && {BIN} -a pd flag add -m {WORK} {W1} -f seen"}),
        ("pd queued then searched", "envelope search -m {WORK} is:read", {"pre": "{BIN} -a pd message add -m {WORK} -f seen 'Subject: queued\n\nx'"}),
        ("pd moved then read", "message read {M1} -m {WORK}", {"pre": "{BIN} -a pd message move {M1} -t {WORK}"}),
        ("pd created then listed", "mailbox list --counts", {"pre": "{BIN} -a pd mailbox create {NEW}"}),
        ("pd deleted then listed", "envelope list -s 3", {"pre": "{BIN} -a pd message delete {M10} {M9}"}),
        ("pd meta list", "envelope list -m {WORK} --has-attachment --json", {}),
        ("pd meta read", "message read -m {WORK} 19", {}),
        ("pd meta read json", "message read -m {WORK} 19 --json", {}),
        ("pd meta attachment list", "attachment list -m {WORK} 19", {}),
        ("pd meta attachment download", "attachment download -m {WORK} 19", {}),
        ("pd meta reply", "message reply -m {WORK} 19 --body x", {}),
        ("pd meta forward", "message forward -m {WORK} 19 -t b@example.org", {}),
        ("pd meta flag", "flag add -m {WORK} 19 -f flagged", {}),
        ("pd meta move", "message move -f {WORK} 19 -t {ARCHIVE}", {}),
        ("pd meta search body", "envelope search -m {WORK} body:fetched", {}),
        ("pd meta search attachment", "envelope search -m {WORK} has:attachment", {}),
        ("pd meta counts", "mailbox list --counts --json", {}),
        ("pd exposed store", "envelope list -s 2", {"pre": "chmod 755 pd"}),
        ("pd readonly db", "flag add {M1} -f flagged --json", {"pre": "chmod 400 pd/pimdir.db"}),
        ("pd readonly dir", "message add -m {WORK}", {"stdin": MSG, "pre": "chmod 500 pd"}),
        ("pd unknown flags add", "flag add {M1} -f seen", {"pre": UNKNOWN}),
        ("pd unknown flags set", "flag set {M1} -f seen --json", {"pre": UNKNOWN}),
        ("pd unknown flags list", "envelope list --json", {"pre": UNKNOWN}),
        ("pd unknown flags read seen", "message read {M1} --seen", {"pre": UNKNOWN}),
    ],
}


def raw(label, args, opts=None):
    """A case of the raw commands or `account check`, whose mbox cache is
    compared too (the unified commands no longer write it)."""
    return (label, args, dict(opts or {}, cache=True))


R = RUN
INBOX_DIR = "mkdir -p md/Inbox/cur md/Inbox/new md/Inbox/tmp"
RO_WORK = "chmod 500 md/Work/cur md/Work/tmp md/Work/new"
TB_SBD = "mkdir -p mbox/root/Work.sbd && cp mbox/root/Sent mbox/root/Work.sbd/Sub"
SPOOL_DIR = "rm mbox/spool && mkdir mbox/spool"
APPENDED = ("printf 'From x@y Tue Nov 10 09:00:00 2026\\nSubject: appended\\n"
            "\\nx\\n\\n' >>mbox/spool")

MD_REPL = (
    "maildir list\n"
    "maildir create New\n"
    "maildir create New\n"
    "mailbox list\n"
    "maildir message copy {M1} -t New\n"
    "envelope list -m New\n"
    "maildir flag add {M1} -f flagged\n"
    "maildir message move {M1} -t Nope\n"
    "maildir flag set {M1} -f seen\n"
    "maildir rename -m New Job\n"
    "maildir list\n"
    "maildir delete -m Job\n"
    "envelope list -s 2\n"
    "maildir list\n"
)

MBOX_REPL_RAW = (
    "mbox list\n"
    "mbox create New\n"
    "mbox create New\n"
    "mbox message copy {M1} -t New\n"
    "mbox flag add {M1} -f flagged\n"
    "mbox message move {M1} -t Nope\n"
    "mbox flag set {M1} -f seen\n"
    "mbox message move {M2} -t New\n"
    "mbox rename -m New Job\n"
    "mbox message add -m Job 'Subject: repl\n\nx'\n"
    "mbox list\n"
    "mbox delete -m Job\n"
)

MBOX_REPL = MBOX_REPL_RAW + "mailbox list\nenvelope list -s 2\nmbox list\n"

EXTRA["md"] += [
    raw("raw list", "maildir list"),
    raw("raw list json", "maildir list --json"),
    raw("raw list pp", "-a pp maildir list"),
    raw("raw list pp json", "-a pp maildir list --json"),
    raw("raw list pp nested", "-a pp maildir list", {"pre": NESTED_PP}),
    raw("raw list nested", "maildir list --json", {"pre": NESTED_FS}),
    raw("raw list inbox folder", "maildir list", {"pre": INBOX_DIR}),
    raw("raw list missing store", "-a mdmissing maildir list"),
    raw("raw list missing store json", "-a mdmissing maildir list --json"),
    raw("raw list root file", "-a mdmissing maildir list", {"pre": "touch nowhere"}),
    raw("raw list unreadable store", "-a mdlocked maildir list", {"pre": "{LOCK}"}),
    raw("raw list unreadable folder", "maildir list", {"pre": "chmod 000 md/Work"}),
    raw("raw list unreadable folder json", "maildir list --json", {"pre": "chmod 000 md/Work"}),
    raw("raw list backend flag", "-b imap maildir list"),
    raw("raw create", "maildir create New"),
    raw("raw create json", "maildir create New --json"),
    raw("raw create nested", "maildir create New/Sub/Deep"),
    raw("raw create under existing", "maildir create Work/Sub --json"),
    raw("raw create duplicate", "maildir create Work"),
    raw("raw create duplicate json", "maildir create Work --json"),
    raw("raw create file in way", "maildir create Blocker", {"pre": "touch md/Blocker"}),
    raw("raw create file in way json", "maildir create Blocker --json", {"pre": "touch md/Blocker"}),
    raw("raw create absolute", "maildir create " + R + "/md/Abs"),
    raw("raw create empty", "maildir create ''"),
    raw("raw create escape", "maildir create ../x"),
    raw("raw create root", "maildir create ./"),
    raw("raw create reserved", "maildir create cur"),
    raw("raw create reserved nested", "maildir create Work/new"),
    raw("raw create hidden", "maildir create .hidden"),
    raw("raw create blank", "maildir create ' '"),
    raw("raw create control", "maildir create 'a\x01b'"),
    raw("raw create dot level", "maildir create ./New"),
    raw("raw create trailing slash", "maildir create New/ --json"),
    raw("raw create pp", "-a pp maildir create New"),
    raw("raw create pp nested", "-a pp maildir create New/Sub --json"),
    raw("raw create pp dot", "-a pp maildir create a.b"),
    raw("raw create pp on disk name", "-a pp maildir create .New.Sub"),
    raw("raw create pp duplicate", "-a pp maildir create Work"),
    raw("raw create readonly", "maildir create New --json", {"pre": "chmod 500 md"}),
    raw("raw create missing store", "-a mdmissing maildir create New"),
    raw("raw rename", "maildir rename -m Work Job"),
    raw("raw rename json", "maildir rename -m Work Job --json"),
    raw("raw rename across", "maildir rename -m Work Sent/Job"),
    raw("raw rename parent missing", "maildir rename -m Work Nope/Job"),
    raw("raw rename onto existing", "maildir rename -m Work Archive"),
    raw("raw rename missing", "maildir rename -m Nope Job"),
    raw("raw rename missing json", "maildir rename -m Nope Job --json"),
    raw("raw rename root", "maildir rename -m . Job"),
    raw("raw rename inbox", "maildir rename -m INBOX Job --json"),
    raw("raw rename inbox folder", "maildir rename -m inbox Job", {"pre": INBOX_DIR}),
    raw("raw rename absolute", "maildir rename -m " + R + "/md/Work Job"),
    raw("raw rename outside", "maildir rename -m /tmp Job"),
    raw("raw rename outside json", "maildir rename -m /tmp Job --json"),
    raw("raw rename escape source", "maildir rename -m Work/../Sent Job"),
    raw("raw rename escape", "maildir rename -m Work ../Job"),
    raw("raw rename reserved", "maildir rename -m Work tmp"),
    raw("raw rename nested", "maildir rename -m Work Job", {"pre": NESTED_FS}),
    raw("raw rename child", "maildir rename -m Work/Sub Job", {"pre": NESTED_FS}),
    raw("raw rename pp", "-a pp maildir rename -m Work Job/Sub"),
    raw("raw rename pp nested", "-a pp maildir rename -m Work Job", {"pre": NESTED_PP}),
    raw("raw rename pp dot", "-a pp maildir rename -m Work a.b"),
    raw("raw rename no source", "maildir rename Job"),
    raw("raw rename readonly", "maildir rename -m Work Job", {"pre": "chmod 500 md"}),
    raw("raw delete", "maildir delete -m Archive"),
    raw("raw delete json", "maildir delete -m Archive --json"),
    raw("raw delete full", "maildir delete -m Work"),
    raw("raw delete nested", "maildir delete -m Work --json", {"pre": NESTED_FS}),
    raw("raw delete missing", "maildir delete -m Nope"),
    raw("raw delete missing json", "maildir delete -m Nope --json"),
    raw("raw delete root", "maildir delete -m ."),
    raw("raw delete inbox", "maildir delete -m INBOX --json"),
    raw("raw delete absolute", "maildir delete -m " + R + "/md/Archive/"),
    raw("raw delete no target", "maildir delete"),
    raw("raw delete pp", "-a pp maildir delete -m Work", {"pre": NESTED_PP}),
    raw("raw delete readonly", "maildir delete -m Archive", {"pre": "chmod 500 md"}),
    raw("raw delete missing store", "-a mdmissing maildir delete -m Archive"),
    raw("raw message add", "maildir message add -m Work", {"stdin": MSG}),
    raw("raw message add json", "maildir message add -m Work --json", {"stdin": MSG}),
    raw("raw message add default", "maildir message add", {"stdin": MSG}),
    raw("raw message add cur flags", "maildir message add -m Work -s cur -f seen -f flagged", {"stdin": MSG}),
    raw("raw message add cur json", "maildir message add -m Work --subdir cur --json", {"stdin": MSG}),
    raw("raw message add new flags", "maildir message add -m Work -f seen", {"stdin": MSG}),
    raw("raw message add arg", "maildir msg save -m Sent 'Subject: arg\n\nbody'"),
    raw("raw message add missing", "maildir message add -m Nope", {"stdin": MSG}),
    raw("raw message add missing json", "maildir message add -m Nope --json", {"stdin": MSG}),
    raw("raw message add empty", "maildir message add -m Work ''"),
    raw("raw message add file", "maildir message add -m Work /nonexistent.eml"),
    raw("raw message add inbox folder", "maildir message add -m inbox", {"stdin": MSG, "pre": INBOX_DIR}),
    raw("raw message add pp", "-a pp maildir message add -m Work -s cur -f draft", {"stdin": MSG}),
    raw("raw message add kw", "-a mdkw maildir message add -m Work -s cur -f passed", {"stdin": MSG}),
    raw("raw message add readonly", "maildir message add -m Work --json", {"stdin": MSG, "pre": RO_WORK}),
    raw("raw message add missing store", "-a mdmissing maildir message add", {"stdin": MSG}),
    raw("raw message copy", "maildir message copy {M1} -t Work"),
    raw("raw message copy json", "maildir message copy {M1} {M4} -t Work --json"),
    raw("raw message copy twice", "maildir message copy {M1} {M1} -t Work"),
    raw("raw message copy new", "maildir message copy {M3} -t Work"),
    raw("raw message copy subdir new", "maildir message copy {M1} -t Work -s new"),
    raw("raw message copy subdir cur", "maildir message copy {M3} -t Work --subdir cur --json"),
    raw("raw message copy from", "maildir message copy -m Sent {S1} -t Archive"),
    raw("raw message copy missing id", "maildir message copy nope -t Work"),
    raw("raw message copy missing ids json", "maildir message copy nope {M1} nope other -t Work --json"),
    raw("raw message copy missing target", "maildir message copy {M1} -t Nope"),
    raw("raw message copy missing source", "maildir message copy -m Nope {M1} -t Work"),
    raw("raw message copy same", "maildir message copy {M1} -t ."),
    raw("raw message copy no target", "maildir message copy {M1}"),
    raw("raw message copy readonly", "maildir message copy {M1} {M2} -t Work", {"pre": RO_WORK}),
    raw("raw message move", "maildir message move {M1} -t Work"),
    raw("raw message move json", "maildir message move {M1} {M4} -t Work --json"),
    raw("raw message move twice", "maildir message move {M1} {M1} -t Work --json"),
    raw("raw message move subdir", "maildir message move {M1} -t Work -s new"),
    raw("raw message move same", "maildir message move {M1} {M2} -t INBOX --json"),
    raw("raw message move same subdir", "maildir message move {M1} -t . -s new"),
    raw("raw message move from", "maildir message move -m Sent {S1} -t Archive"),
    raw("raw message move missing id", "maildir message move nope -t Work"),
    raw("raw message move missing id json", "maildir message move {M1} nope -t Work --json"),
    raw("raw message move missing target", "maildir message move {M1} -t Nope --json"),
    raw("raw message move readonly source", "maildir message move {M1} -t Work", {"pre": "chmod 500 md/cur"}),
    raw("raw message move readonly target", "maildir message move {M1} -t Work --json", {"pre": RO_WORK}),
    raw("raw message move pp", "-a pp maildir message move {M1} -t Work"),
    raw("raw flag list", "maildir flag list"),
    raw("raw flag list json", "maildir flags list --json"),
    raw("raw flag add", "maildir flag add {M1} -f flagged"),
    raw("raw flag add json", "maildir flag add {M1} {M3} -f flagged -f seen --json"),
    raw("raw flag add twice", "maildir flag add {M1} {M1} -f replied"),
    raw("raw flag add many", "maildir flag add {M2} -f trashed -f passed -f draft"),
    raw("raw flag add mailbox", "maildir flag add -m Sent {S1} -f flagged"),
    raw("raw flag add missing id", "maildir flag add nope -f seen"),
    raw("raw flag add missing ids json", "maildir flag add nope {M1} other nope -f seen --json"),
    raw("raw flag add missing mailbox", "maildir flag add -m Nope {M1} -f seen"),
    raw("raw flag add bad flag", "maildir flag add {M1} -f junk"),
    raw("raw flag add kw", "-a mdkw maildir flag add {M1} -f flagged", {"pre": KEYWORDS}),
    raw("raw flag add readonly", "maildir flag add {M1} -f flagged --json", {"pre": "chmod 500 md/cur"}),
    raw("raw flag set", "maildir flag set {M4} -f seen -f draft"),
    raw("raw flag set json", "maildir flag set {M4} {M1} -f replied --json"),
    raw("raw flag set new", "maildir flag set {M3} -f seen"),
    raw("raw flag set missing id", "maildir flag set nope -f seen"),
    raw("raw flag set kw", "-a mdkw maildir flag set {M1} -f seen", {"pre": KEYWORDS}),
    raw("raw flag remove", "maildir flag remove {M2} -f replied"),
    raw("raw flag remove json", "maildir flag remove {M2} {M4} -f seen --json"),
    raw("raw flag remove absent", "maildir flag remove {M3} -f seen"),
    raw("raw flag remove missing id", "maildir flag remove nope -f seen --json"),
    raw("raw flag remove readonly", "maildir flag remove {M1} -f seen", {"pre": "chmod 500 md/cur"}),
    raw("raw seq create then list", "maildir list", {"pre": "{BIN} -a {A} maildir create New/Sub"}),
    raw("raw seq add then list", "envelope list -m Work --json", {"pre": "{BIN} -a {A} maildir message add -m Work -s cur -f seen 'Subject: seq\n\nx'"}),
    raw("raw seq move then list", "envelope list -m Work", {"pre": "{BIN} -a {A} maildir message move {M1} {M2} -t Work"}),
    raw("raw seq flag then read", "message read {M3} --json", {"pre": "{BIN} -a {A} maildir flag add {M3} -f flagged"}),
    raw("raw seq rename then list", "maildir list --json", {"pre": "{BIN} -a {A} maildir rename -m Work Sent/Job"}),
    raw("check", "account check"),
    raw("check json", "account check --json"),
    raw("check pp", "-a pp account check"),
    raw("check missing store", "-a mdmissing account check"),
    raw("check missing store json", "-a mdmissing account check --json"),
    raw("check root file", "-a mdmissing account check", {"pre": "touch nowhere"}),
    raw("check unreadable store", "-a mdlocked account check --json", {"pre": "{LOCK}"}),
    raw("check unreadable folder", "account check", {"pre": "chmod 000 md/Work"}),
    raw("check backend own", "-b maildir account check --json"),
    raw("check backend other", "-b imap account check"),
    raw("check smtp refused", "-a mdsmtp account check --json"),
    raw("raw repl", "repl", {"stdin": MD_REPL}),
    raw("raw repl json", "--json repl", {"stdin": MD_REPL}),
]

EXTRA["mbox"] += [
    raw("raw list", "mbox list"),
    raw("raw list json", "mbox list --json"),
    raw("raw list tb", "-a mboxtb mbox list --json", {"pre": TB_SBD}),
    raw("raw list missing store", "-a mboxmissing mbox list"),
    raw("raw list missing store json", "-a mboxmissing mbox list --json"),
    raw("raw list root file", "-a mboxmissing mbox list", {"pre": "touch nowhere"}),
    raw("raw list unreadable store", "-a mboxlocked mbox list", {"pre": "{LOCK}"}),
    raw("raw list unreadable file", "mbox list", {"pre": "chmod 000 mbox/root/Work"}),
    raw("raw list side files", "mbox list", {"pre": "touch mbox/root/Work.lock mbox/root/.hidden mbox/root/Work.msf && printf 'junk\\n' >mbox/root/Junk"}),
    raw("raw create", "mbox create New"),
    raw("raw create json", "mbox create New --json"),
    raw("raw create nested", "mbox create Lists/rust"),
    raw("raw create under file", "mbox create Work/Sub"),
    raw("raw create duplicate", "mbox create Work"),
    raw("raw create duplicate json", "mbox create Work --json"),
    raw("raw create dir in way", "mbox create Dir", {"pre": "mkdir mbox/root/Dir"}),
    raw("raw create empty", "mbox create ''"),
    raw("raw create absolute", "mbox create /tmp/x"),
    raw("raw create escape", "mbox create ../x"),
    raw("raw create hidden", "mbox create .hidden"),
    raw("raw create side", "mbox create New.lock"),
    raw("raw create tb", "-a mboxtb mbox create Work/Sub/Deep --json"),
    raw("raw create tb sbd", "-a mboxtb mbox create X.sbd"),
    raw("raw create readonly", "mbox create New", {"pre": "chmod 500 mbox/root"}),
    raw("raw create missing store", "-a mboxmissing mbox create New"),
    raw("raw rename", "mbox rename -m Work Job"),
    raw("raw rename json", "mbox rename -m Work Lists/Job --json"),
    raw("raw rename onto existing", "mbox rename -m Work Sent"),
    raw("raw rename missing", "mbox rename -m Nope Job"),
    raw("raw rename missing json", "mbox rename -m Nope Job --json"),
    raw("raw rename spool", "mbox rename -m INBOX Job"),
    raw("raw rename onto spool", "mbox rename -m Work INBOX"),
    raw("raw rename absolute", "mbox rename -m " + R + "/mbox/root/Work Job"),
    raw("raw rename tb", "-a mboxtb mbox rename -m Work Job", {"pre": TB_SBD}),
    raw("raw rename tb child", "-a mboxtb mbox rename -m Work/Sub Job --json", {"pre": TB_SBD}),
    raw("raw rename dir", "mbox rename -m Dir Job", {"pre": "mkdir mbox/root/Dir"}),
    raw("raw rename readonly", "mbox rename -m Work Job", {"pre": "chmod 500 mbox/root"}),
    raw("raw delete", "mbox delete -m Archive"),
    raw("raw delete json", "mbox delete -m Work --json"),
    raw("raw delete missing", "mbox delete -m Nope"),
    raw("raw delete missing json", "mbox delete -m Nope --json"),
    raw("raw delete spool", "mbox delete -m INBOX"),
    raw("raw delete tb parent", "-a mboxtb mbox delete -m Work", {"pre": TB_SBD}),
    raw("raw delete tb child", "-a mboxtb mbox delete -m Work/Sub --json", {"pre": TB_SBD}),
    raw("raw delete busy", "mbox delete -m Archive", {"pre": "touch mbox/root/Archive.lock"}),
    raw("raw delete busy json", "mbox delete -m Archive --json", {"pre": "touch mbox/root/Archive.lock"}),
    raw("raw delete readonly", "mbox delete -m Archive", {"pre": "chmod 500 mbox/root"}),
    raw("raw message add", "mbox message add -m Work", {"stdin": MSG}),
    raw("raw message add json", "mbox message add -m Work --json", {"stdin": MSG}),
    raw("raw message add default", "mbox message add", {"stdin": MSG}),
    raw("raw message add flags", "mbox message add -m Work -f seen -f flagged -f old", {"stdin": MSG}),
    raw("raw message add seen", "mbox message add -m Work -f seen --json", {"stdin": MSG}),
    raw("raw message add answered", "mbox message add -m Work -f answered -f draft -f deleted --json", {"stdin": MSG}),
    raw("raw message add arg", "mbox msg save -m Sent 'Subject: arg\n\nFrom here\nbody'"),
    raw("raw message add duplicate", "mbox message add -m Work", {"stdin": MSG, "pre": "{BIN} -a {A} mbox message add -m Work '" + MSG + "'"}),
    raw("raw message add missing", "mbox message add -m Nope", {"stdin": MSG}),
    raw("raw message add missing json", "mbox message add -m Nope --json", {"stdin": MSG}),
    raw("raw message add absolute", "mbox message add -m " + R + "/mbox/root/Work", {"stdin": MSG}),
    raw("raw message add absolute other", "mbox message add -m " + R + "/other.mbox", {"stdin": MSG, "pre": "touch other.mbox"}),
    raw("raw message add dir", "mbox message add -m Dir", {"stdin": MSG, "pre": "mkdir mbox/root/Dir"}),
    raw("raw message add not mbox", "mbox message add -m Junk", {"stdin": MSG, "pre": "printf 'junk\\n' >mbox/root/Junk"}),
    raw("raw message add empty", "mbox message add -m Work ''"),
    raw("raw message add busy", "mbox message add -m Work --json", {"stdin": MSG, "pre": "touch mbox/root/Work.lock"}),
    raw("raw message add nolock", "-a mboxcl mbox message add -m Work", {"stdin": MSG, "pre": "touch mbox/root/Work.lock"}),
    raw("raw message add readonly", "mbox message add -m Work", {"stdin": MSG, "pre": "chmod 400 mbox/root/Work"}),
    raw("raw message add unreadable", "mbox message add -m Work", {"stdin": MSG, "pre": "chmod 200 mbox/root/Work"}),
    raw("raw message add mboxo", "-a mboxo mbox message add -m Work -f flagged", {"stdin": MSG + "From the body\n>From quoted\n"}),
    raw("raw message add mboxcl2", "-a mboxcl2 mbox message add -m Work", {"stdin": MSG + "From the body\n"}),
    raw("raw message add no spool", "-a mboxtb mbox message add", {"stdin": MSG}),
    raw("raw message add spool dir", "mbox message add", {"stdin": MSG, "pre": SPOOL_DIR}),
    raw("raw message add missing store", "-a mboxmissing mbox message add -m Work", {"stdin": MSG}),
    raw("raw message copy", "mbox message copy {M1} -t Work"),
    raw("raw message copy json", "mbox message copy {M1} {M4} -t Work --json"),
    raw("raw message copy twice", "mbox message copy {M1} {M1} -t Work"),
    raw("raw message copy from", "mbox message copy -m Sent {S1} -t Archive --json"),
    raw("raw message copy same", "mbox message copy {M1} -t INBOX"),
    raw("raw message copy missing id", "mbox message copy nope -t Work"),
    raw("raw message copy missing ids json", "mbox message copy nope {M1} nope other -t Work --json"),
    raw("raw message copy missing target", "mbox message copy {M1} -t Nope"),
    raw("raw message copy missing source", "mbox message copy -m Nope {M1} -t Work"),
    raw("raw message copy busy", "mbox message copy {M1} -t Work --json", {"pre": "touch mbox/root/Work.lock"}),
    raw("raw message copy mboxcl2", "-a mboxcl2 mbox message copy {M4} -t Archive"),
    raw("raw message copy readonly", "mbox message copy {M1} -t Work", {"pre": "chmod 400 mbox/root/Work"}),
    raw("raw message move", "mbox message move {M1} -t Work"),
    raw("raw message move json", "mbox message move {M1} {M4} -t Work --json"),
    raw("raw message move twice", "mbox message move {M1} {M1} -t Work"),
    raw("raw message move same", "mbox message move {M1} {M2} -t INBOX --json"),
    raw("raw message move same absolute", "mbox message move {M1} -t " + R + "/mbox/spool"),
    raw("raw message move from", "mbox message move -m Sent {S1} -t Archive"),
    raw("raw message move missing id", "mbox message move nope -t Work"),
    raw("raw message move missing id json", "mbox message move {M1} nope -t Work --json"),
    raw("raw message move missing target", "mbox message move {M1} -t Nope"),
    raw("raw message move busy source", "mbox message move {M1} -t Work", {"pre": "touch mbox/spool.lock"}),
    raw("raw message move busy target", "mbox message move {M1} -t Work --json", {"pre": "touch mbox/root/Work.lock"}),
    raw("raw message move readonly source", "mbox message move {M1} -t Work --json", {"pre": "chmod 500 mbox && chmod 400 mbox/spool"}),
    raw("raw message move mboxo", "-a mboxo mbox message move {M1} {M4} -t Work"),
    raw("raw flag list", "mbox flag list"),
    raw("raw flag list json", "mbox flags list --json"),
    raw("raw flag add", "mbox flag add {M1} -f flagged"),
    raw("raw flag add json", "mbox flag add {M1} {M3} -f flagged -f seen --json"),
    raw("raw flag add twice", "mbox flag add {M3} {M3} -f answered"),
    raw("raw flag add many", "mbox flag add {M3} -f old -f draft -f deleted"),
    raw("raw flag add seen", "mbox flag add {M3} -f seen"),
    raw("raw flag add mailbox", "mbox flag add -m Sent {S1} -f flagged"),
    raw("raw flag add missing id", "mbox flag add nope -f seen"),
    raw("raw flag add missing ids json", "mbox flag add nope {M1} other nope -f seen --json"),
    raw("raw flag add missing mailbox", "mbox flag add -m Nope {M1} -f seen"),
    raw("raw flag add bad flag", "mbox flag add {M1} -f junk"),
    raw("raw flag add busy", "mbox flag add {M1} -f flagged", {"pre": "touch mbox/spool.lock"}),
    raw("raw flag add busy json", "mbox flag add {M1} -f flagged --json", {"pre": "touch mbox/spool.lock"}),
    raw("raw flag add nolock", "-a mboxcl mbox flag add {M1} -f flagged", {"pre": "touch mbox/spool.lock"}),
    raw("raw flag add readonly", "mbox flag add {M1} -f flagged", {"pre": "chmod 400 mbox/spool"}),
    raw("raw flag add readonly dir", "mbox flag add {M1} -f flagged --json", {"pre": "chmod 500 mbox"}),
    raw("raw flag add mboxcl2", "-a mboxcl2 mbox flag add {M1} {M3} -f answered -f seen"),
    raw("raw flag add stale cache", "mbox flag add {M1} -f flagged", {"pre": "{BIN} -a {A} mbox flag add {M2} -f flagged && " + APPENDED}),
    raw("raw flag add rewritten", "mbox flag add {M1} -f flagged", {"pre": "{BIN} -a {A} mbox flag add {M2} -f flagged && sed -i 's/Plain hello/Plain hullo/' mbox/spool"}),
    raw("raw flag set", "mbox flag set {M4} -f seen -f draft"),
    raw("raw flag set json", "mbox flag set {M4} {M1} -f answered --json"),
    raw("raw flag set old", "mbox flag set {M1} -f flagged"),
    raw("raw flag set missing id", "mbox flag set nope -f seen"),
    raw("raw flag remove", "mbox flag remove {M2} -f answered"),
    raw("raw flag remove json", "mbox flag remove {M2} {M4} -f seen -f old --json"),
    raw("raw flag remove absent", "mbox flag remove {M3} -f seen"),
    raw("raw flag remove missing id", "mbox flag remove nope -f seen --json"),
    raw("raw seq add then add", "mbox message add -m Work 'Subject: two\n\ny'", {"pre": "{BIN} -a {A} mbox message add -m Work 'Subject: one\n\nx'"}),
    raw("raw seq flag then copy", "mbox message copy {M1} -t Work --json", {"pre": "{BIN} -a {A} mbox flag add {M1} -f flagged"}),
    raw("raw seq move then back", "mbox message move -m Work {M1} -t INBOX", {"pre": "{BIN} -a {A} mbox message move {M1} -t Work"}),
    raw("raw seq delete then list", "mbox list", {"pre": "{BIN} -a {A} mbox delete -m Archive"}),
    ("raw seq add then list", "envelope list -m Work --json", {"pre": "{BIN} -a {A} mbox message add -m Work -f seen 'Subject: seq\n\nx'"}),
    ("raw seq flag then read", "message read {M3} --json", {"pre": "{BIN} -a {A} mbox flag add {M3} -f flagged"}),
    raw("check", "account check"),
    raw("check json", "account check --json"),
    raw("check tb", "-a mboxtb account check"),
    raw("check missing store", "-a mboxmissing account check --json"),
    raw("check root file", "-a mboxmissing account check", {"pre": "touch nowhere"}),
    raw("check unreadable store", "-a mboxlocked account check", {"pre": "{LOCK}"}),
    raw("check spool dir", "account check --json", {"pre": SPOOL_DIR}),
    raw("check spool unreadable", "account check", {"pre": "chmod 000 mbox/spool"}),
    raw("check spool missing", "account check", {"pre": "rm mbox/spool"}),
    raw("check backend other", "-b maildir account check --json"),
    raw("raw repl", "repl", {"stdin": MBOX_REPL_RAW}),
    raw("raw repl json", "--json repl", {"stdin": MBOX_REPL_RAW}),
    ("raw repl unified", "repl", {"stdin": MBOX_REPL}),
]

STAGED = "{BIN} -a pd pimdir message add -m {WORK} 'Subject: q\n\nx'"
AMBIGUOUS = ("{SQLITE} pd/pimdir.db \"INSERT INTO capabilities VALUES"
             " ('work', 'smtp', NULL, 'mail.submit', 'full', NULL)\"")
WRITES = (STAGED + " && {BIN} -a pd pimdir flag add {M1} -f '\\Flagged'"
          " && {BIN} -a pd pimdir mailbox create New"
          " && {BIN} -a pd pimdir message send <" + R + "/msg.eml")
MSG_FILE = "printf 'From: me@example.org\\nTo: b@example.org\\nSubject: s\\n\\nx\\n' >msg.eml"
HANDLE = "9dbf6d5517a17294b59b9e2c470fffc7.1.1"
RESET_HANDLE = "9dbf6d5517a17294b59b9e2c470fffc7.2.1"
OTHER_HANDLE = "0123456789abcdef0123456789abcdef.1.1"
# A sync engine owning the store while the binary runs: flock holds the
# owner lock for three seconds, its output detached so that the prelude
# returns at once.
OWNED = "(flock pd/owner.lock sleep 3 >/dev/null 2>&1 </dev/null &) && sleep 0.3"

PD_REPL = (
    "pimdir queue list\n"
    "pimdir flag add {M1} -f '\\Flagged'\n"
    "pimdir queue list\n"
    "mailbox list --counts\n"
    "envelope list -s 3\n"
    "flag add {M2} -f seen\n"
    "pimdir flag list {M2}\n"
    "pimdir queue show 2\n"
    "pimdir queue cancel 1 --yes\n"
    "pimdir queue show 1\n"
    "message move {M3} -t {WORK}\n"
    "pimdir mailbox create New\n"
    "mailbox list\n"
    "pimdir flag list nope\n"
    "pimdir status\n"
    "envelope list -m {WORK}\n"
    "pimdir performer mail.submit\n"
    "pimdir queue list\n"
)

EXTRA["pd"] += [
    raw("raw queue list empty", "pimdir queue list"),
    raw("raw queue list empty json", "pimdir queue list --json"),
    raw("raw queue list", "pimdir queue list", {"pre": STAGED}),
    raw("raw queue list json", "pimdir queue list --json", {"pre": STAGED}),
    raw("raw queue list mailbox", "pimdir queue list -m {WORK}", {"pre": STAGED}),
    raw("raw queue list other mailbox", "pimdir queue list -m inbox --json", {"pre": STAGED}),
    raw("raw queue list missing mailbox", "pimdir queue list -m Nope"),
    raw("raw queue list writes", "pimdir queue list", {"pre": MSG_FILE + " && " + WRITES}),
    raw("raw queue list writes json", "pimdir queue list --json", {"pre": MSG_FILE + " && " + WRITES}),
    raw("raw queue show", "pimdir queue show 1", {"pre": STAGED}),
    raw("raw queue show json", "pimdir queue show 1 --json", {"pre": STAGED}),
    raw("raw queue show handle", "pimdir queue show " + HANDLE, {"pre": STAGED}),
    raw("raw queue show missing", "pimdir queue show 9", {"pre": STAGED}),
    raw("raw queue show missing json", "pimdir queue show 9 --json"),
    raw("raw queue show reset", "pimdir queue show " + RESET_HANDLE, {"pre": STAGED}),
    raw("raw queue show reset json", "pimdir queue show " + RESET_HANDLE + " --json", {"pre": STAGED}),
    raw("raw queue show other store", "pimdir queue show " + OTHER_HANDLE, {"pre": STAGED}),
    raw("raw queue show malformed", "pimdir queue show abc"),
    raw("raw queue show other account", "-a pdother pimdir queue show 1", {"pre": STAGED}),
    raw("raw queue cancel", "pimdir queue cancel 1 --yes", {"pre": STAGED}),
    raw("raw queue cancel json", "pimdir queue cancel 1 -y --json", {"pre": STAGED}),
    raw("raw queue cancel no terminal", "pimdir queue cancel 1", {"pre": STAGED}),
    raw("raw queue cancel handle", "pimdir queue cancel -y " + HANDLE, {"pre": STAGED}),
    raw("raw queue cancel missing", "pimdir queue cancel 9 -y"),
    raw("raw queue cancel missing json", "pimdir queue cancel 9 -y --json", {"pre": STAGED}),
    raw("raw queue cancel twice", "pimdir queue cancel 1 -y", {"pre": STAGED + " && {BIN} -a pd pimdir queue cancel 1 -y"}),
    raw("raw queue cancel reset", "pimdir queue cancel -y " + RESET_HANDLE, {"pre": STAGED}),
    raw("raw queue cancel other store json", "pimdir queue cancel -y " + OTHER_HANDLE + " --json", {"pre": STAGED}),
    raw("raw queue cancel readonly", "pimdir queue cancel 1 -y", {"pre": STAGED + " && chmod 400 pd/pimdir.db"}),
    raw("raw queue cancel sync running", "pimdir queue cancel 1 -y", {"pre": STAGED + " && " + OWNED}),
    raw("raw queue cancel sync running json", "pimdir queue cancel 1 -y --json", {"pre": STAGED + " && " + OWNED}),
    raw("raw queue cancel then list", "pimdir queue list --json", {"pre": STAGED + " && {BIN} -a pd pimdir queue cancel 1 -y"}),
    raw("raw message add", "pimdir message add -m {WORK}", {"stdin": MSG}),
    raw("raw message add json", "pimdir message add -m {WORK} --json", {"stdin": MSG}),
    raw("raw message add flags", "pimdir message add -m {WORK} -f seen -f junk -f important", {"stdin": MSG}),
    raw("raw message add raw flag", "pimdir message add -m {WORK} -f '\\Seen'", {"stdin": MSG}),
    raw("raw message add sync running", "pimdir message add -m {WORK} --json", {"stdin": MSG, "pre": OWNED}),
    raw("raw message add arg", "pimdir message add -m inbox 'Subject: arg\n\nx'"),
    raw("raw message add role", "pimdir message add -m sent", {"stdin": MSG}),
    raw("raw message add alias", "-a pdalias pimdir message add -m boss", {"stdin": MSG}),
    raw("raw message add missing mailbox", "pimdir message add -m Nope", {"stdin": MSG}),
    raw("raw message add bare", "-a pdbare pimdir message add -m {WORK} --json", {"stdin": MSG}),
    raw("raw message add empty", "pimdir message add -m {WORK}", {"stdin": ""}),
    raw("raw message add readonly dir", "pimdir message add -m {WORK}", {"stdin": MSG, "pre": "chmod 500 pd"}),
    raw("raw message add missing store", "-a pdmissing pimdir message add -m INBOX", {"stdin": MSG}),
    raw("raw message send", "pimdir message send", {"stdin": MSG}),
    raw("raw message send json", "pimdir message send --json", {"stdin": MSG}),
    raw("raw message send save", "pimdir message send --save {DRAFTS}", {"stdin": MSG}),
    raw("raw message send no save", "pimdir message send --no-save --json", {"stdin": MSG}),
    raw("raw message send no from", "pimdir message send", {"stdin": "Subject: s\n\nx\n"}),
    raw("raw message send refused", "pimdir message send", {"stdin": MSG, "pre": REFUSED}),
    raw("raw message send ambiguous", "pimdir message send", {"stdin": MSG, "pre": AMBIGUOUS}),
    raw("raw message send ambiguous json", "pimdir message send --json", {"stdin": MSG, "pre": AMBIGUOUS + " && {BIN} -a pd pimdir performer mail.submit smtp"}),
    raw("raw message send bare", "-a pdbare pimdir message send", {"stdin": MSG}),
    raw("raw flag list", "pimdir flag list {M1}"),
    raw("raw flag list json", "pimdir flag list {M4} --json"),
    raw("raw flag list mailbox", "pimdir flag list -m {WORK} {W1}"),
    raw("raw flag list meta", "pimdir flag list -m {WORK} 19 --json"),
    raw("raw flag list missing", "pimdir flag list 99"),
    raw("raw flag list malformed", "pimdir flag list abc --json"),
    raw("raw flag list missing mailbox", "pimdir flag list -m Nope {M1}"),
    raw("raw flag list unknown", "pimdir flag list {M1}", {"pre": UNKNOWN}),
    raw("raw flag list staged", "pimdir flag list {M1} --json", {"pre": "{BIN} -a pd pimdir flag add {M1} -f '\\Flagged'"}),
    raw("raw flag add", "pimdir flag add {M1} -f '\\Flagged'"),
    raw("raw flag add json", "pimdir flag add {M1} {M2} -f '\\Flagged' -f work --json"),
    raw("raw flag add keyword", "pimdir flag add {M1} -f '$Important'"),
    raw("raw flag add missing id", "pimdir flag add {M1} 99 -f '\\Flagged' --json"),
    raw("raw flag add malformed", "pimdir flag add abc -f '\\Flagged'"),
    raw("raw flag add mailbox", "pimdir flag add -m {WORK} {W1} -f '\\Seen'"),
    raw("raw flag add refused", "pimdir flag add {M1} -f '$Junk'", {"pre": REFUSED}),
    raw("raw flag add refused json", "pimdir flag add {M1} -f '$Junk' --json", {"pre": REFUSED}),
    raw("raw flag add bare", "-a pdbare pimdir flag add {M1} -f '\\Flagged'"),
    raw("raw flag add readonly", "pimdir flag add {M1} -f '\\Flagged'", {"pre": "chmod 400 pd/pimdir.db"}),
    raw("raw flag set", "pimdir flag set {M1} -f '\\Seen' -f '\\Flagged'"),
    raw("raw flag set json", "pimdir flag set {M3} -f '\\Answered' --json"),
    raw("raw flag set unknown", "pimdir flag set {M1} -f '\\Seen' --json", {"pre": UNKNOWN}),
    raw("raw flag remove", "pimdir flag remove {M1} -f '\\Seen'"),
    raw("raw flag remove json", "pimdir flag remove {M1} {M2} -f '\\Seen' --json"),
    raw("raw flag remove absent", "pimdir flag remove {M1} -f '\\Draft'"),
    raw("raw flag remove then list", "pimdir flag list {M1}", {"pre": "{BIN} -a pd pimdir flag remove {M1} -f '\\Seen'"}),
    raw("raw mailbox list", "pimdir mailbox list"),
    raw("raw mailbox list json", "pimdir mailbox list --json"),
    raw("raw mailbox list other", "-a pdother pimdir mailbox list"),
    raw("raw mailbox list bare", "-a pdbare pimdir mailbox list --json"),
    raw("raw mailbox list staged", "pimdir mailbox list", {"pre": STAGED}),
    raw("raw mailbox create", "pimdir mailbox create New"),
    raw("raw mailbox create json", "pimdir mailbox create New --json"),
    raw("raw mailbox create parent", "pimdir mailbox create Sub --parent {WORK}"),
    raw("raw mailbox create parent missing", "pimdir mailbox create Sub --parent Nope --json"),
    raw("raw mailbox create duplicate", "pimdir mailbox create Work"),
    raw("raw mailbox create refused", "pimdir mailbox create New", {"pre": REFUSED}),
    raw("raw mailbox create refused json", "pimdir mailbox create New --json", {"pre": REFUSED}),
    raw("raw mailbox create bare", "-a pdbare pimdir mailbox create New"),
    raw("raw mailbox create empty", "pimdir mailbox create ''"),
    raw("raw mailbox rename", "pimdir mailbox rename {WORK} Job"),
    raw("raw mailbox rename json", "pimdir mailbox rename {WORK} Job --json"),
    raw("raw mailbox rename alias", "-a pdalias pimdir mailbox rename boss Job"),
    raw("raw mailbox rename missing", "pimdir mailbox rename Nope Job"),
    raw("raw mailbox rename role", "pimdir mailbox rename trash Bin --json"),
    raw("raw mailbox delete", "pimdir mailbox delete {ARCHIVE}"),
    raw("raw mailbox delete json", "pimdir mailbox delete {ARCHIVE} --json"),
    raw("raw mailbox delete missing", "pimdir mailbox delete Nope --json"),
    raw("raw mailbox delete bare", "-a pdbare pimdir mailbox delete {ARCHIVE}"),
    raw("raw performer show", "pimdir performer mail.submit"),
    raw("raw performer show json", "pimdir performer mail.submit --json"),
    raw("raw performer show ambiguous", "pimdir performer mail.submit", {"pre": AMBIGUOUS}),
    raw("raw performer show unknown capability", "pimdir performer x-nothing"),
    raw("raw performer show none", "-a pdbare pimdir performer collection.create"),
    raw("raw performer show collection", "pimdir performer collection.delete --json"),
    raw("raw performer show bare", "-a pdbare pimdir performer mail.submit --json"),
    raw("raw performer set", "pimdir performer mail.submit imap"),
    raw("raw performer set json", "pimdir performer mail.submit smtp --json", {"pre": AMBIGUOUS}),
    raw("raw performer set unknown source", "pimdir performer mail.submit nope"),
    raw("raw performer set no performer", "-a pdbare pimdir performer collection.create imap --json"),
    raw("raw performer set collection", "pimdir performer collection.rename imap"),
    raw("raw performer set bare", "-a pdbare pimdir performer mail.submit imap"),
    raw("raw performer clear", "pimdir performer mail.submit --clear"),
    raw("raw performer clear json", "pimdir performer mail.submit --clear --json"),
    raw("raw performer set and clear", "pimdir performer mail.submit imap --clear"),
    raw("raw performer set then queue", "pimdir queue list --json", {"pre": AMBIGUOUS + " && {BIN} -a pd pimdir performer mail.submit smtp"}),
    raw("raw attachment list", "pimdir attachment list"),
    raw("raw attachment list json", "pimdir attachment list --json"),
    raw("raw attachment list page", "pimdir attachment list -s 1"),
    raw("raw attachment list token", "pimdir attachment list -s 1 --page-token 14.2026-11-17T06:00:00Z --json"),
    raw("raw attachment list bad token", "pimdir attachment list --page-token nope"),
    raw("raw attachment list bare", "-a pdbare pimdir attachment list --json"),
    raw("raw attachment search", "pimdir attachment search pdf"),
    raw("raw attachment search json", "pimdir attachment search r.pdf --json"),
    raw("raw attachment search none", "pimdir attachment search nothing-here"),
    raw("raw attachment search page", "pimdir attachment search eml -s 1 --json"),
    raw("raw search", "pimdir search from:alice"),
    raw("raw search json", "pimdir search from:alice --json"),
    raw("raw search page", "pimdir search kind:mail -s 3"),
    raw("raw search page json", "pimdir search kind:mail -s 3 --json"),
    raw("raw search sort title", "pimdir search kind:mail --sort title"),
    raw("raw search sort sender json", "pimdir search kind:mail --sort sender --json"),
    raw("raw search sort oldest", "pimdir search kind:mail --sort oldest-first -s 4"),
    raw("raw search sort relevance", "pimdir search hello --sort relevance"),
    raw("raw search threads", "pimdir search kind:mail --threads"),
    raw("raw search threads json", "pimdir search kind:mail --threads --json -s 2"),
    raw("raw search bad query", "pimdir search 'from:('"),
    raw("raw search bad token", "pimdir search kind:mail --page-token nope"),
    raw("raw search body", "pimdir search body:fetched"),
    raw("raw search staged", "pimdir search subject:q", {"pre": STAGED}),
    raw("raw search bare", "-a pdbare pimdir search from:alice --json"),
    raw("raw count", "pimdir count kind:mail"),
    raw("raw count json", "pimdir count from:alice --json"),
    raw("raw count bad", "pimdir count 'from:('"),
    raw("raw count bare", "-a pdbare pimdir count kind:mail"),
    raw("raw thread", "pimdir thread {M1}"),
    raw("raw thread json", "pimdir thread {M2} --json"),
    raw("raw thread missing", "pimdir thread 99"),
    raw("raw thread malformed", "pimdir thread abc --json"),
    raw("raw tag dry run", "pimdir tag --add '$Junk' from:alice --dry-run"),
    raw("raw tag dry run json", "pimdir tag --add '$Junk' from:alice --dry-run --json"),
    raw("raw tag add", "pimdir tag --add '\\Flagged' from:alice"),
    raw("raw tag remove json", "pimdir tag --remove '\\Seen' kind:mail --json"),
    raw("raw tag both", "pimdir tag --add work --remove '\\Seen' from:alice"),
    raw("raw tag none", "pimdir tag --add work from:nobody"),
    raw("raw tag refused", "pimdir tag --add '$Junk' from:alice", {"pre": REFUSED}),
    raw("raw tag bad", "pimdir tag --add x 'from:('"),
    raw("raw tag then queue", "pimdir queue list --json", {"pre": "{BIN} -a pd pimdir tag --add '\\Flagged' from:alice"}),
    raw("raw status", "pimdir status"),
    raw("raw status json", "pimdir status --json"),
    raw("raw status staged", "pimdir status --json", {"pre": STAGED}),
    raw("raw status bare", "-a pdbare pimdir status"),
    raw("raw status other", "-a pdother pimdir status"),
    raw("raw missing store", "-a pdmissing pimdir status"),
    raw("raw missing store json", "-a pdmissing pimdir queue list --json"),
    raw("raw unreadable store", "pimdir status", {"pre": "chmod 000 pd"}),
    raw("raw unreadable store json", "pimdir mailbox list --json", {"pre": "chmod 000 pd"}),
    raw("raw corrupt store", "pimdir status", {"pre": "printf garbage >pd/pimdir.db"}),
    raw("raw no pimdir block", "-a md pimdir status"),
    raw("raw no pimdir block json", "-a md pimdir queue list --json"),
    raw("raw backend flag", "-b imap pimdir status"),
    raw("raw unknown account", "-a nope pimdir status"),
    raw("check", "account check"),
    raw("check json", "account check --json"),
    raw("check bare", "-a pdbare account check"),
    raw("check other", "-a pdother account check --json"),
    raw("check missing store", "-a pdmissing account check"),
    raw("check missing store json", "-a pdmissing account check --json"),
    raw("check unreadable store", "account check", {"pre": "chmod 000 pd"}),
    raw("check readonly db", "account check --json", {"pre": "chmod 400 pd/pimdir.db"}),
    raw("check readonly dir", "account check", {"pre": "chmod 500 pd"}),
    raw("check corrupt store", "account check", {"pre": "printf garbage >pd/pimdir.db"}),
    raw("check sync running", "account check --json", {"pre": OWNED}),
    raw("raw status sync running", "pimdir status", {"pre": OWNED}),
    raw("check backend own", "-b pimdir account check --json"),
    raw("check backend other", "-b imap account check"),
    raw("capability", "account capability"),
    raw("capability json", "account capability --json"),
    raw("capability refused", "account capability", {"pre": REFUSED}),
    raw("capability bare", "-a pdbare account capability --json"),
    raw("capability missing store", "-a pdmissing account capability"),
    raw("capability other", "-a pdother account capability"),
    raw("raw repl", "repl", {"stdin": PD_REPL}),
    raw("raw repl json", "--json repl", {"stdin": PD_REPL}),
]


def normalize_cache(cache):
    """Masks what an mbox cache holds of the file's inode and times, and
    the hash of its tail, which holds today's From_ lines."""
    cache = re.sub(r'"mtime_secs":\w+,"mtime_nanos":\d+,"inode":\d+', '"meta":M', cache)
    return re.sub(r'"tail":"[0-9a-f]*"', '"tail":T', cache)


def subst(text, ids):
    for key in sorted(ids, key=len, reverse=True):
        text = text.replace("{%s}" % key, ids[key])
    return text.replace("{SQLITE}", SQLITE or "sqlite3").replace("{{", "{").replace("}}", "}")


def unlock(path):
    if not os.path.exists(path):
        return
    for top, dirs, files in os.walk(path):
        os.chmod(top, stat.S_IRWXU)
        for d in dirs:
            os.chmod(os.path.join(top, d), stat.S_IRWXU)
        for f in files:
            full = os.path.join(top, f)
            if not os.path.islink(full):
                os.chmod(full, os.stat(full).st_mode | stat.S_IRUSR | stat.S_IWUSR)


def reset():
    unlock(RUN)
    shutil.rmtree(RUN, ignore_errors=True)
    shutil.copytree(TPL, RUN, symlinks=True)
    os.makedirs(RUN + "/home")


TPL_HASHES = set()


def normalize(text):
    """Replaces what each run draws anew, in v3 as in the new binary."""
    text, minted = re.subn(r"\d{10}\.#[0-9a-f]+M\d+P\d+\.[A-Za-z0-9_;-]+", "UNIQUE", text)
    if minted:
        text = re.sub(r"(?<=\S)  +(?=\S)", "  ", text)
    now = (time.gmtime(), time.localtime())
    for day in {time.strftime("%d %b %Y", t) for t in now}:
        for d in {day, day.lstrip("0")}:
            text = re.sub(r"Date: \w{3}, %s \d\d:\d\d:\d\d [+-]\d{4}" % d, "Date: NOW", text)
            text = re.sub(r"\w{3}, %s \d\d:\d\d:\d\d [+-]\d{4}" % d, "NOWRFC", text)
    for day in {time.strftime("%a %b %e", t).replace("  ", " ") for t in now}:
        text = re.sub(r"(From \S+ %s )\d\d:\d\d:\d\d" % re.escape(day), r"\1TIME", text)
    text = re.sub(r"[0-9a-f]{16}\.[0-9a-f]+\.\d+@[A-Za-z0-9.-]+", "GENERATED-MID", text)
    text = re.sub(r"\b1\d{12}\b", lambda m: "NOWMS" if abs(int(m.group()) / 1000 - time.time()) < 900 else m.group(), text)
    text = re.sub(r"\b1\d{9}\b", lambda m: "NOWS" if abs(int(m.group()) - time.time()) < 900 else m.group(), text)
    for stamp in {time.strftime("%Y-%m-%d", t) for t in now}:
        text = re.sub(r"%s[T ]\d\d:\d\d(:\d\d(\.\d+)?)?(Z|[+-]\d\d:\d\d)?" % stamp, "NOWISO", text)
    return text


def normalize_hashes(records):
    """Names the pimdir object hashes a run minted by first appearance."""
    seen = {}
    for head, body in records:
        for h in re.findall(r"\b[a-z2-7]{52}\b", head + "\n" + body):
            if h not in TPL_HASHES and h not in seen:
                seen[h] = "NEWHASH%d" % len(seen)
    out = []
    for head, body in records:
        for h, name in seen.items():
            head, body = head.replace(h, name), body.replace(h, name)
        head = re.sub(r"(pd\w*/objects/)[a-z2-7]{2}/(NEWHASH\d+)", r"\1NEW/\2", head)
        out.append((head, body))
    return out


MBOX_IDS = set(IDS["mbox"].values())


def normalize_generated(text):
    """Names the mbox ids of a composed message, whose generated
    Message-ID and Date make its content hash, by first appearance."""
    if "GENERATED-MID" not in text:
        return text
    seen = {}
    for i in re.findall(r"\b[a-z2-7]{16}\b", text):
        if i not in MBOX_IDS and i not in seen:
            seen[i] = "NEWID%d" % len(seen)
    for i, name in seen.items():
        text = text.replace(i, name)
    return text


def dump_db(path):
    tmp = path + ".dump"
    shutil.copy(path, tmp)
    for suffix in ("-wal", "-shm"):
        if os.path.exists(path + suffix):
            shutil.copy(path + suffix, tmp + suffix)
    out = subprocess.run([SQLITE, tmp, ".dump"], capture_output=True)
    for suffix in ("", "-wal", "-shm"):
        if os.path.exists(tmp + suffix):
            os.remove(tmp + suffix)
    return out.stdout.decode("utf-8", "backslashreplace") + out.stderr.decode()


CACHE = "home/.cache/himalaya/mbox"


def records(root):
    """Every directory and file under root, as (header, body) pairs."""
    out = []
    for top, dirs, files in os.walk(root):
        dirs.sort()
        rel = os.path.relpath(top, root)
        out.append(("d %s %o" % (rel, stat.S_IMODE(os.stat(top).st_mode)), ""))
        for name in sorted(files):
            if name.endswith(("-wal", "-shm", ".lock")):
                continue
            full = os.path.join(top, name)
            mode = stat.S_IMODE(os.lstat(full).st_mode)
            with open(full, "rb") as f:
                data = f.read()
            if name.endswith(".db") or data.startswith(b"SQLite format 3"):
                body = dump_db(full)
            elif b"\0" in data:
                body = "binary sha256 " + hashlib.sha256(data).hexdigest() + "\n"
            else:
                body = data.decode("utf-8", "backslashreplace")
            out.append(("f %s %o" % (os.path.join(rel, name), mode), body))
    return out


def snapshot():
    """The run directory as text, the mbox caches apart: (tree, cache)."""
    unlock(RUN)
    recs = [(normalize(h), normalize(b)) for h, b in records(RUN)]
    recs = normalize_hashes(recs)
    recs = [(h, b) for h, b in recs if not re.match(r"d pd\w*/objects/", h)]
    recs.sort()
    in_cache = [h.split()[1].startswith(CACHE) for h, _ in recs]
    tree = "\n".join(
        h + "\n" + b for (h, b), c in zip(recs, in_cache)
        if not c and h.split()[1] not in ("home/.cache", "home/.cache/himalaya"))
    cache = "\n".join(h + "\n" + b for (h, b), c in zip(recs, in_cache) if c)
    return tree, cache


def learn_template():
    """The object hashes the template stores already hold."""
    for head, body in records(TPL):
        TPL_HASHES.update(re.findall(r"\b[a-z2-7]{52}\b", head + "\n" + body))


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


def run_one(binary, args, opts, ids):
    reset()
    pre = opts.get("pre")
    prelude = ""
    if pre:
        pre = subst(pre, dict(ids, BIN=binary + " -c " + CFG))
        done = subprocess.run(["sh", "-c", pre], cwd=RUN, env=env(),
                              capture_output=True)
        prelude = "pre exit %d\n%s%s" % (
            done.returncode,
            normalize(done.stdout.decode("utf-8", "backslashreplace")),
            normalize(done.stderr.decode("utf-8", "backslashreplace")))
    stdin = opts.get("stdin")
    if isinstance(stdin, str):
        for key in sorted(ids, key=len, reverse=True):
            stdin = stdin.replace("{%s}" % key, ids[key])
        stdin = stdin.encode()
    try:
        proc = subprocess.run(
            [binary, "-c", CFG] + args,
            input=stdin if stdin is not None else b"",
            capture_output=True,
            cwd=RUN,
            env=env(),
            timeout=60,
        )
        out, err, code = proc.stdout, proc.stderr, proc.returncode
    except subprocess.TimeoutExpired:
        out, err, code = b"", b"TIMEOUT", -1
    tree, cache = snapshot()
    text = "exit %d\n-- stdout\n%s\n-- stderr\n%s\n-- tree\n%s\n" % (
        code,
        normalize(out.decode("utf-8", "backslashreplace")),
        normalize(err.decode("utf-8", "backslashreplace")),
        tree,
    )
    if opts.get("cache"):
        text += "-- cache\n%s\n" % normalize_cache(cache)
    return normalize_generated(prelude + text), cache, code


def main():
    filters = sys.argv[1:]
    if not filters:
        shutil.rmtree(OUT, ignore_errors=True)
    os.makedirs(OUT, exist_ok=True)
    learn_template()
    same = diff = cached = 0
    for backend in ("md", "mbox", "pd"):
        ids = IDS[backend]
        cases = [(l, "-a {A} " + a if not a.startswith("-a ") else a, o)
                 for l, a, o in CASES + EXTRA[backend]]
        for n, (label, args, opts) in enumerate(cases):
            full = "%s %s" % (backend, label)
            if filters and not any(f in full for f in filters):
                continue
            argv = shlex.split(subst(args, ids))
            texts, caches = {}, {}
            for name, binary in BINS:
                texts[name], caches[name], code = run_one(binary, argv, opts, ids)
            base = "%s/%s-%03d" % (OUT, backend, n)
            with open(base + ".v3", "w") as f:
                f.write(full + "\n" + " ".join(argv) + "\n" + texts["v3"])
            if texts["v3"] == texts["new"]:
                same += 1
                note = ""
                if caches["v3"] != caches["new"]:
                    cached += 1
                    note = ", mbox cache differs"
                print("identical: %s (exit %d%s)" % (full, code, note))
                if os.path.exists(base + ".new"):
                    os.remove(base + ".new")
            else:
                diff += 1
                with open(base + ".new", "w") as f:
                    f.write(full + "\n" + " ".join(argv) + "\n" + texts["new"])
                print("DIFFERENT: %s [%s]" % (full, base))
                lines = list(difflib.unified_diff(
                    texts["v3"].splitlines(), texts["new"].splitlines(),
                    "v3", "new", lineterm="", n=1))
                for line in lines[:60]:
                    print("    " + line)
                if len(lines) > 60:
                    print("    ... %d more lines" % (len(lines) - 60))
    unlock(RUN)
    print("%d identical (%d with a different mbox cache), %d different" % (same, cached, diff))


main()
