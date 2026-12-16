"""Compares Himalaya v3 and the io-pim binary on the local backends.

Each case runs each binary on a fresh copy of the template stores
(store-local.py) at the same path, with HOME and the XDG directories
inside the run directory, and compares stdout, stderr, the exit status
and the whole run directory afterwards (stores, mbox caches, downloads):
file names, modes and contents, SQLite databases as their dump.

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
