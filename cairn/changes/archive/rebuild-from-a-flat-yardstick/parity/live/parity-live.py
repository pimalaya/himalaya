"""Compares Himalaya v3 and the io-pim binary on the raw Gmail and Graph
commands, `vacation` and `account check`, live, on the test accounts.

Each case runs v3 first, then the new binary, on the same state. The raw
outputs (stdout, stderr, exit status, files a case writes) are kept under
OUT/<phase>/, then normalized and compared byte for byte by `compare`,
which can be run again on its own without touching the accounts.

Phases, given as arguments, in this order:
  counts-before  reads  gmail-writes  graph-writes  cleanup  counts-after
then `compare` (any phase ending runs it too). `cleanup` alone cleans an
interrupted run: it lists the `parity-*` labels and folders.

Reads touch the corpus read-only. Writes happen in a Gmail label and a
Graph folder each binary creates for itself (`parity-v3`, `parity-new`),
on items the run created; drafts and filters created by the run are
deleted by it. No send of any kind. The vacation settings are saved
before the Gmail writes (vacation-original.json) and written back after
them, then read again and compared with the saved copy.

Tokens are never read by this script: the configuration's token commands
cat the files refresh-tokens.sh writes, and the script runs that script
before each phase and on a 401.

Normalizations (only values each run draws anew), all phases:
  N1 Gmail attachment ids, drawn anew on every messages.get, in JSON
     ("attachmentId") and in the text parts list ("attachment <id>").
  N2 Graph $search page tokens (%24skiptoken=...), drawn anew per request.
Write phases only:
  N3 per-binary values: every id the binary created (captured from its
     own outputs, longest first) becomes <var>, its label or folder name
     (parity-v3, parity-new) becomes parity-BIN, its tag in the messages
     (zzv3z, zznwz, same length so sizes match) becomes <T>. Cases marked
     shared (both binaries read the same state, as `labels list`) skip N3.
  N4 Gmail historyId (JSON and "History id:" text).
  N5 Graph @odata.etag, changeKey, conversationId, conversationIndex,
     webLink (it embeds the item id).
  N6 timestamps of the run day (UTC, the day before and after), ISO 8601,
     the text rows' "YYYY-MM-DD HH:MM" and RFC 5322 dates in any zone, and
     epoch milliseconds within two days of the run (Gmail internalDate).
  N7 the byte count and hash in the stdout header line (names and ids
     differ in length between the binaries; stdout itself is compared).
  N8 raw messages in base64 (JSON "data" or "raw") are decoded first, so
     the other rules reach their headers.
  N9 Gmail writes: the hops Gmail adds to an inserted or imported message
     (X-Received, X-Forwarded-Encrypted, its "Received: by ..." with SMTP
     id), the message size they change (sizeEstimate, "Size:", the raw
     size), and the Message-Id Gmail gives a draft (<...@mail.gmail.com>).
All phases: the stdout hash in the header line is dropped (N1 and N2
change the bytes; stdout itself is compared).

Usage, from this directory:
  nix-shell -p python3 --run 'python3 -I parity-live.py reads'
"""

import difflib
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import time

LIVE = "/tmp/claude-1000/s/000664943403/scratchpad/live"
P = "/tmp/claude-1000/s/000664943403/scratchpad/parity"
RUN = LIVE + "/run"
OUT = LIVE + "/out"
STATE = LIVE + "/state.json"
CONFIG = LIVE + "/live.toml"
REFRESH = LIVE + "/refresh-tokens.sh"
VACATION = LIVE + "/vacation-original.json"
BINS = [("v3", P + "/v3/himalaya"), ("new", P + "/new/himalaya")]
V3 = BINS[0][1]

GM_MSG = "1a276d0aefbf736d"
GM_ATT_MSG = "1a273daaa95fedc2"
GM_THREAD = "1a222623906c69a0"
GM_DRAFT = "r8643406238983787280"
GM_LABEL = "Label_98"
GR_MSG = ("AAMkADczZWY5NjZhLTY4NzMtNGM4OS1hZGZiLWZmNzdiNGU3YzUxZgBGAAAAAAAwyv"
          "ki6t3BQokRIq4u7tKhBwC_mCAVB5-SQqiAnuFDrYg6AAAAAAEMAAC_mCAVB5-SQqiA"
          "nuFDrYg6AAAwVrviAAA=")
GR_MISSING = GR_MSG.replace("VrviAAA=", "VrvzAAA=")
GR_ATT = ("AAMkADczZWY5NjZhLTY4NzMtNGM4OS1hZGZiLWZmNzdiNGU3YzUxZgBGAAAAAAAwyv"
          "ki6t3BQokRIq4u7tKhBwC_mCAVB5-SQqiAnuFDrYg6AAAAAAEMAAC_mCAVB5-SQqiA"
          "nuFDrYg6AAAwVrviAAABEgAQAADgGUASAb1MrIRrTeuB5qs=")
GR_ARCHIVE = ("AAMkADczZWY5NjZhLTY4NzMtNGM4OS1hZGZiLWZmNzdiNGU3YzUxZgAuAAAAAAAw"
              "yvki6t3BQokRIq4u7tKhAQC_mCAVB5-SQqiAnuFDrYg6AAAAXQG9AAA=")

CONFIG_TEXT = """[accounts.gm]
email = "google@pimalaya.org"
gmail.auth.token.cmd = "cat %(live)s/google.token"

[accounts.gr]
email = "microsoft@pimalaya.onmicrosoft.com"
msgraph.auth.token.cmd = "cat %(live)s/graph.token"
""" % {"live": LIVE}


def mime(n, sender, sub=""):
    return (
        "From: Parity <%s>\r\n"
        "To: Nobody <nobody@pimalaya.org>\r\n"
        "Subject: Parity @{T} %s%s\r\n"
        "Date: Mon, 01 Jan 2001 10:0%d:00 +0000\r\n"
        "Message-ID: <@{T}-%s%s@parity.pimalaya.org>\r\n"
        "MIME-Version: 1.0\r\n"
        "Content-Type: text/plain; charset=utf-8\r\n"
        "Content-Transfer-Encoding: 8bit\r\n"
        "\r\n"
        "Body %s%s, caf\u00e9.\r\n" % (sender, n, sub, len(n) % 10, n, sub,
                                       n, sub))


def gm_mime(n, sub=""):
    return mime(n, "google@pimalaya.org", sub)


def gr_mime(n, sub=""):
    return mime(n, "microsoft@pimalaya.onmicrosoft.com", sub)


# Captures: functions of (stdout) returning a dict of variables.

def json_or_none(text):
    try:
        return json.loads(text)
    except ValueError:
        return None


def J(var, path="id"):
    def capture(out):
        value = json_or_none(out)
        for key in path.split("."):
            if isinstance(value, dict):
                value = value.get(key)
            elif isinstance(value, list) and key.isdigit() and int(key) < len(value):
                value = value[int(key)]
            else:
                return {}
        return {var: value} if isinstance(value, (str, int)) else {}
    return capture


def ID(var):
    """The id of a receipt, JSON `id`, or the text form's backticked or
    trailing id."""
    def capture(out):
        value = json_or_none(out)
        if isinstance(value, dict) and isinstance(value.get("id"), str):
            return {var: value["id"]}
        m = re.search(r"`([^`]+)`", out)
        if m:
            return {var: m.group(1)}
        lines = [line for line in out.splitlines() if line.strip()]
        if lines:
            m = re.search(r": (\S+)\s*$", lines[-1])
            if m:
                return {var: m.group(1)}
        return {}
    return capture


def R(var, pattern, fn=None):
    def capture(out):
        m = re.search(pattern, out)
        if not m:
            return {}
        return {var: fn(m.group(1)) if fn else m.group(1)}
    return capture


def PAGE(var):
    return lambda out: (
        J(var, "nextPage")(out) or R(var, r"--page-token (\S+)")(out))


class Case:
    def __init__(self, acct, args, stdin=None, json=False, shared=False,
                 cap=(), files=None, collect=(), label=None):
        self.acct = acct
        self.args = args
        self.stdin = stdin
        self.json = json
        self.shared = shared
        self.cap = cap
        self.files = files or {}
        self.collect = collect
        self.label = label


def expand(cases):
    out = []
    for c in cases:
        variants = [("", c)]
        if c.json:
            variants.append((" --json", c))
        for suffix, case in variants:
            out.append((case, case.args + suffix))
    return out


def G(args, **kw):
    return Case("gm", "gmail " + args, **kw)


def M(args, **kw):
    return Case("gr", "msgraph " + args, **kw)


def A(acct, args, **kw):
    return Case(acct, args, **kw)


ATT_FILES = {"att.txt": b"hello parity\n",
             "att.bin": bytes(range(256)) * 3}

READS = [
    # Gmail.
    G("profile get", json=True, cap=[J("gm_hist", "historyId"),
                                     J("gm_hist_old", "historyId")]),
    G("labels list", json=True),
    G("labels get INBOX", json=True),
    G("labels get %s" % GM_LABEL, json=True),
    G("messages list", json=True),
    G("messages list -s 3", json=True, cap=[PAGE("gm_page")]),
    G("messages list -s 3 --page-token @{gm_page}", json=True),
    G("messages list -q has:attachment -s 3", json=True),
    G("messages list -l INBOX -l UNREAD -s 3", json=True),
    G("messages list -l %s -s 5" % GM_LABEL, json=True),
    G("messages list -q from:google@pimalaya.org -s 2 --include-spam-trash",
      json=True),
    G("messages get %s" % GM_MSG, json=True),
    G("messages get %s --format minimal" % GM_MSG, json=True),
    G("messages get %s --format full" % GM_MSG, json=True),
    G("messages get %s --format raw" % GM_MSG, json=True),
    G("messages get %s --format metadata --header subject --header FROM"
      % GM_MSG, json=True),
    G("messages get %s --format full" % GM_ATT_MSG, json=True,
      cap=[R("gm_att", r'"attachmentId":"([^"]+)"')]),
    G("attachments get %s @{gm_att}" % GM_ATT_MSG, json=True),
    G("attachments get %s @{gm_att} -o att.png" % GM_ATT_MSG,
      collect=["att.png"]),
    G("drafts list", json=True),
    G("drafts list -s 1 -q is:draft", json=True),
    G("drafts get %s" % GM_DRAFT, json=True),
    G("drafts get %s --format full" % GM_DRAFT, json=True),
    G("drafts get %s --format raw" % GM_DRAFT, json=True),
    G("threads list -s 3", json=True, cap=[PAGE("gm_tpage")]),
    G("threads list -s 3 --page-token @{gm_tpage}", json=True),
    G("threads list -l INBOX -q has:attachment -s 2", json=True),
    G("threads get %s" % GM_THREAD, json=True),
    G("threads get %s --format minimal" % GM_THREAD, json=True),
    G("threads get %s --header Subject" % GM_THREAD, json=True),
    G("history list --start-history-id @{gm_hist}", json=True),
    G("history list --start-history-id @{gm_hist_old} -s 2", json=True,
      cap=[PAGE("gm_hpage")]),
    G("history list --start-history-id @{gm_hist_old} -s 2 "
      "--page-token @{gm_hpage}", json=True),
    G("history list --start-history-id @{gm_hist_old} "
      "--history-type messageAdded --label-id INBOX -s 3", json=True),
    G("settings vacation get", json=True),
    G("settings imap get", json=True),
    G("settings pop get", json=True),
    G("settings language get", json=True),
    G("settings auto-forwarding get", json=True),
    G("settings filters list", json=True),
    G("settings forwarding-addresses list", json=True),
    G("settings delegates list", json=True),
    G("settings send-as list", json=True),
    G("settings send-as get google@pimalaya.org", json=True),
    G("request get users/me/profile", json=True),
    G("request get users/me/labels/INBOX", json=True),
    G("request get https://gmail.googleapis.com/gmail/v1/users/me/profile",
      json=True),
    # Gmail refusals.
    G("messages get 0000000000000000", json=True),
    G("labels get Label_999999", json=True),
    G("drafts get r1", json=True),
    G("threads get 0000000000000000", json=True),
    G("attachments get %s nope" % GM_MSG, json=True),
    G("settings filters get nope", json=True),
    G("settings send-as get nobody@pimalaya.org", json=True),
    G("settings delegates get nobody@pimalaya.org", json=True),
    G("settings forwarding-addresses get nobody@pimalaya.org", json=True),
    G("request get users/nobody@pimalaya.org/profile", json=True),
    G("messages list -q in:nowhere-label-x", json=True),
    A("gm", "account check", json=True),
    A("gm", "vacation get", json=True),
    A("gm", "repl", stdin=(
        "gmail profile get\ngmail labels get INBOX\nvacation get\n"
        "account check\ngmail messages get 0000000000000000\n"
        "gmail profile get --json\nvacation get --json\n")),
    # Graph.
    M("profile get", json=True),
    M("mail-folders list", json=True),
    M("mail-folders list --top 3", json=True, cap=[PAGE("gr_fpage")]),
    M("mail-folders list --page-token @{gr_fpage}", json=True),
    M("mail-folders list --hidden --top 20", json=True),
    M("mail-folders list --select displayName,totalItemCount", json=True),
    M("mail-folders child-folders inbox", json=True),
    M("mail-folders child-folders %s" % GR_ARCHIVE, json=True),
    M("mail-folders child-folders deleteditems --top 5", json=True),
    M("mail-folders get inbox", json=True),
    M("mail-folders get drafts", json=True),
    M("mail-folders get %s" % GR_ARCHIVE, json=True),
    M("messages list", json=True),
    M("messages list -f inbox --top 3", json=True),
    M("messages list -f inbox --top 2 --skip 1 --count", json=True),
    M("messages list --top 2 --search invitation", json=True,
      cap=[PAGE("gr_spage")]),
    M("messages list --page-token @{gr_spage}", json=True),
    M("messages list --top 2 --search 'subject:invitation'", json=True),
    M("messages list -f inbox --top 2 --filter 'isRead eq false'", json=True,
      cap=[PAGE("gr_page")]),
    M("messages list --page-token @{gr_page}", json=True),
    M("messages list --top 3 --select subject,from", json=True),
    M("messages list -f inbox --top 3 --orderby 'receivedDateTime asc'",
      json=True),
    M("messages get %s" % GR_MSG, json=True),
    M("messages get %s --raw" % GR_MSG, json=True),
    M("attachments list %s" % GR_MSG, json=True),
    M("attachments get %s %s" % (GR_MSG, GR_ATT), json=True),
    M("attachments get %s %s -o invite.ics" % (GR_MSG, GR_ATT),
      collect=["invite.ics"]),
    M("request get /me", json=True),
    M("request get /me/mailFolders/inbox", json=True),
    M("request get https://graph.microsoft.com/v1.0/me", json=True),
    # Graph refusals.
    M("messages get abc", json=True),
    M("messages get %s" % GR_MISSING, json=True),
    M("mail-folders get nope", json=True),
    M("attachments get %s nope" % GR_MSG, json=True),
    M("request get /users", json=True),
    M("messages list -f inbox --top 2 --filter 'hasAttachments eq true'",
      json=True),
    A("gr", "account check", json=True),
    A("gr", "vacation get", json=True),
    A("gr", "repl", stdin=(
        "msgraph profile get\nmsgraph mail-folders get inbox\n"
        "account check\nmsgraph messages get abc\nvacation get\n"
        "msgraph profile get --json\n")),
]

GMAIL_WRITES = [
    G("labels create @{N}", cap=[ID("label")]),
    G("labels create @{N}-j --json", cap=[ID("label2")]),
    G("labels get @{label}", json=True),
    G("labels update @{label2} @{N}-k"),
    G("labels update @{label2} @{N}-k2 --json"),
    G("labels get @{label2}", json=True),
    G("labels list", json=True, shared=True),
    G("labels create @{N}", json=True),
    G("messages insert --label @{label}", stdin=gm_mime("one"),
      cap=[ID("m1")]),
    G("messages insert --label @{label} --json", stdin=gm_mime("two"),
      cap=[ID("m2")]),
    G("messages import --label @{label}", stdin=gm_mime("three"),
      cap=[ID("m3")]),
    G("messages import --label @{label} --json", stdin=gm_mime("four"),
      cap=[ID("m4")]),
    G("messages get @{m1} --format full", json=True,
      cap=[J("t1", "threadId")]),
    G("messages get @{m3} --format raw", json=True),
    G("messages get @{m4} --format metadata", json=True),
    G("messages list -l @{label}", json=True),
    G("messages modify @{m1} --add-label STARRED --add-label @{label2}"),
    G("messages modify @{m1} --remove-label STARRED --json"),
    G("messages trash @{m2}"),
    G("messages untrash @{m2} --json"),
    G("messages trash @{m3} --json"),
    G("messages untrash @{m3}"),
    G("messages batch-modify @{m1} @{m2} --add-label UNREAD"),
    G("messages batch-modify @{m1} @{m2} --remove-label UNREAD "
      "--remove-label @{label2} --json"),
    G("messages get @{m2} --format minimal", json=True),
    G("threads get @{t1}", json=True),
    G("drafts create", stdin=gm_mime("draft1"), cap=[ID("d1")]),
    G("drafts create --json", stdin=gm_mime("draft2"),
      cap=[ID("d2"), J("dm2", "messageId"), J("dt2", "threadId")]),
    G("drafts get @{d1}", json=True, cap=[J("dm1", "message.id"),
                                          J("dt1", "message.threadId")]),
    G("drafts update @{d1}", stdin=gm_mime("draft1", "b")),
    G("drafts update @{d2} --json", stdin=gm_mime("draft2", "b"),
      cap=[J("dm2b", "messageId")]),
    G("drafts get @{d1} --format full", json=True,
      cap=[J("dm1b", "message.id")]),
    G("drafts delete @{d1}"),
    G("drafts delete @{d2} --json"),
    G("drafts get @{d1}", json=True),
    G("settings filters create --from nobody@pimalaya.org "
      "--add-label @{label}", cap=[ID("f1")]),
    G("settings filters create --from nobody@pimalaya.org --subject @{T} "
      "--add-label @{label2} --remove-label INBOX --json", cap=[ID("f2")]),
    G("settings filters get @{f1}", json=True),
    G("settings filters get @{f2}", json=True),
    G("settings filters list", json=True, shared=True),
    G("settings filters delete @{f1}"),
    G("settings filters delete @{f2} --json"),
    G("settings filters get @{f1}", json=True),
    # Vacation: same arguments for both, so both see the same state.
    G("settings vacation set --subject 'Parity S1' --body 'Body 1'",
      json=True, shared=True),
    G("settings vacation set --restrict-to-domain true "
      "--restrict-to-contacts true --html '<p>Hi</p>' --json", shared=True),
    G("settings vacation set --enable --start-time 4070908800000 "
      "--end-time 4070995200000 --json", shared=True),
    G("settings vacation get", json=True, shared=True),
    G("settings vacation set --disable", shared=True),
    A("gm", "vacation get", json=True, shared=True),
    A("gm", "vacation set --subject 'Parity U1' --text 'Text U1'",
      json=True, shared=True),
    A("gm", "vacation set --from 2099-01-01 --to 2099-01-02 --json",
      shared=True),
    A("gm", "vacation set --enable --html '<b>U</b>' --json", shared=True),
    A("gm", "vacation set --disable", shared=True),
    A("gm", "vacation set --no-subject --no-text --no-html --no-from "
      "--no-to --json", shared=True),
    A("gm", "vacation set --from nope", json=True, shared=True),
    G("settings vacation get", json=True, shared=True),
    A("gm", "repl", shared=True, stdin=(
        "vacation get\ngmail profile get\nvacation set --subject X\n"
        "gmail settings vacation get\naccount check\nvacation get --json\n")),
    # Deletes, only on what the binary inserted.
    G("messages delete @{m4}"),
    G("messages batch-delete @{m2} @{m3} --json"),
    G("messages delete @{m1} --json"),
    G("messages get @{m1}", json=True),
    G("messages list -l @{label}", json=True),
    G("labels delete @{label2}"),
    G("labels delete @{label} --json"),
    G("labels get @{label}", json=True),
]

GRAPH_WRITES = [
    M("mail-folders create @{N}", cap=[ID("P")]),
    M("mail-folders create @{N}-c --json", cap=[ID("C")]),
    M("mail-folders get @{P}", json=True),
    M("mail-folders rename @{C} @{N}-c2"),
    M("mail-folders copy @{C} @{P}", cap=[ID("Ccopy")]),
    M("mail-folders rename @{C} @{N}-c3 --json"),
    M("mail-folders move @{C} @{P} --json", cap=[ID("Cm")]),
    M("mail-folders child-folders @{P}", json=True),
    M("mail-folders get @{Cm}", json=True),
    M("mail-folders list --top 100", json=True, shared=True),
    M("mail-folders create @{N}", json=True),
    M("messages create -f @{P}", stdin=gr_mime("one"), cap=[ID("D")]),
    M("messages create -f @{P} --json", stdin=gr_mime("two"),
      cap=[ID("D2")]),
    M("messages get @{D}", json=True),
    M("messages get @{D} --raw", json=True),
    M("messages update @{D} --read"),
    M("messages update @{D} --unread --json"),
    M("messages update @{D} --importance high"),
    M("messages update @{D} --category Parity --category Two --json"),
    M("messages get @{D}", json=True),
    M("messages update @{D} --no-categories"),
    M("messages update @{D} --importance low --read --json"),
    M("messages list -f @{P}", json=True),
    M("messages list -f @{P} --select subject,isRead,importance,categories",
      json=True),
    M("attachments create @{D} att.txt -n parity.txt -t text/plain",
      files=ATT_FILES, cap=[ID("A")]),
    M("attachments create @{D} att.bin --json", files=ATT_FILES,
      cap=[ID("A2")]),
    M("attachments list @{D}", json=True),
    M("attachments get @{D} @{A}", json=True),
    M("attachments get @{D} @{A2} -o out.bin", collect=["out.bin"]),
    M("attachments delete @{D} @{A}"),
    M("attachments delete @{D} @{A2} --json"),
    M("attachments list @{D}", json=True),
    M("messages copy @{D} @{Cm}", cap=[ID("Dc")]),
    M("messages move @{D2} @{Cm} --json", cap=[ID("D2m")]),
    M("messages list -f @{Cm}", json=True),
    M("messages delete @{Dc}"),
    M("messages delete @{D2m} --json"),
    M("messages delete @{D}"),
    M("messages get @{D}", json=True),
    M("messages list -f @{P}", json=True),
    M("mail-folders delete @{Ccopy}"),
    M("mail-folders delete @{P} --json"),
    M("mail-folders get @{P}", json=True),
]

PHASES = {"reads": READS, "gmail-writes": GMAIL_WRITES,
          "graph-writes": GRAPH_WRITES}
WRITE_PHASES = ("gmail-writes", "graph-writes")


def load_state():
    if os.path.exists(STATE):
        with open(STATE) as f:
            return json.load(f)
    return {"common": {}, "v3": {"N": "parity-v3", "T": "zzv3z"},
            "new": {"N": "parity-new", "T": "zznwz"}, "start": time.time()}


def save_state(state):
    with open(STATE + ".tmp", "w") as f:
        json.dump(state, f, indent=1, sort_keys=True)
    os.replace(STATE + ".tmp", STATE)


def env():
    home = RUN + "/home"
    e = {k: v for k, v in os.environ.items() if "proxy" not in k.lower()}
    e.update({
        "HOME": home,
        "XDG_CONFIG_HOME": home + "/.config",
        "XDG_CACHE_HOME": home + "/.cache",
        "XDG_DATA_HOME": home + "/.local/share",
        "XDG_STATE_HOME": home + "/.local/state",
        "TZ": "UTC",
        "EDITOR": "false",
        "VISUAL": "false",
        "NO_COLOR": "1",
    })
    for k in ("XDG_CONFIG_DIRS", "MAIL", "RUST_LOG"):
        e.pop(k, None)
    return e


def refresh():
    proc = subprocess.run([REFRESH], capture_output=True)
    if proc.returncode != 0:
        sys.exit("token refresh failed (exit %d)" % proc.returncode)


def subst(text, scope, quote=False):
    """Fills @{var} in. In arguments, which go through shlex.split, a
    value is quoted (Graph next links hold single quotes)."""
    def value(m):
        v = str(scope[m.group(1)])
        return shlex.quote(v) if quote else v
    return re.sub(r"@\{(\w+)\}", value, text)


def exec_bin(binary, acct, args, stdin, files):
    shutil.rmtree(RUN, ignore_errors=True)
    os.makedirs(RUN + "/home")
    for name, data in files.items():
        with open(os.path.join(RUN, name), "wb") as f:
            f.write(data)
    argv = [binary, "-c", CONFIG, "-a", acct] + shlex.split(args)
    try:
        proc = subprocess.run(argv, input=(stdin or "").encode(),
                              capture_output=True, cwd=RUN, env=env(),
                              timeout=180)
        return proc.returncode, proc.stdout, proc.stderr
    except subprocess.TimeoutExpired:
        return -1, b"", b"TIMEOUT"


def retryable(out, err):
    text = out + err
    if b"HTTP 401" in text or b'"status":401' in text:
        return "401"
    if b"HTTP 429" in text or b'"status":429' in text:
        return "429"
    return None


def run_bin(binary, case, args, stdin):
    code, out, err = exec_bin(binary, case.acct, args, stdin, case.files)
    why = retryable(out, err)
    notes = []
    if why == "401":
        refresh()
        notes.append("retried after a 401 and a token refresh")
        code, out, err = exec_bin(binary, case.acct, args, stdin, case.files)
    elif why == "429":
        time.sleep(15)
        notes.append("retried after a 429")
        code, out, err = exec_bin(binary, case.acct, args, stdin, case.files)
    collected = []
    for name in case.collect:
        path = os.path.join(RUN, name)
        if os.path.exists(path):
            with open(path, "rb") as f:
                data = f.read()
            collected.append("%s: %d bytes, sha256 %s" % (
                name, len(data), hashlib.sha256(data).hexdigest()))
        else:
            collected.append("%s: missing" % name)
    text = "exit %d\n-- stdout (%d bytes, sha256 %s)\n%s\n-- stderr\n%s\n-- files\n%s\n" % (
        code, len(out), hashlib.sha256(out).hexdigest()[:16],
        out.decode("utf-8", "backslashreplace"),
        err.decode("utf-8", "backslashreplace"),
        "\n".join(collected))
    return text, out.decode("utf-8", "replace"), notes


def run_phase(phase, filters):
    refresh()
    state = load_state()
    os.makedirs(CONFIG.rsplit("/", 1)[0], exist_ok=True)
    with open(CONFIG, "w") as f:
        f.write(CONFIG_TEXT)
    pdir = "%s/%s" % (OUT, phase)
    if not filters:
        shutil.rmtree(pdir, ignore_errors=True)
    os.makedirs(pdir, exist_ok=True)
    write = phase in WRITE_PHASES
    for n, (case, args) in enumerate(expand(PHASES[phase])):
        if filters and not any(f in args for f in filters):
            continue
        meta = {"label": "-a %s %s" % (case.acct, args), "shared": case.shared,
                "notes": []}
        attempts = 1 if write else 2
        for attempt in range(attempts):
            raws = {}
            for name, binary in BINS:
                scope = dict(state["common"])
                if write:
                    scope.update(state[name])
                try:
                    a = subst(args, scope, quote=True)
                    s = subst(case.stdin, scope) if case.stdin else None
                except KeyError as e:
                    raws[name] = "skipped: variable %s unset\n" % e
                    continue
                text, out, notes = run_bin(binary, case, a, s)
                meta["notes"] += ["%s: %s" % (name, x) for x in notes]
                raws[name] = "args: %s\n%s" % (a, text)
                if write or name == "v3":
                    target = state[name] if write else state["common"]
                    for cap in case.cap:
                        got = cap(out)
                        if "gm_hist_old" in got:
                            got["gm_hist_old"] = str(int(got["gm_hist_old"]) - 400)
                        target.update(got)
                    save_state(state)
                time.sleep(0.3)
            if write or attempt == attempts - 1:
                break
            if normalize(raws.get("v3", ""), phase, "v3", case.shared, state) == \
               normalize(raws.get("new", ""), phase, "new", case.shared, state):
                break
            meta["notes"].append("read case differed once, rerun after 3 s")
            time.sleep(3)
        for name in raws:
            with open("%s/%03d.%s.raw" % (pdir, n, name), "w") as f:
                f.write(raws[name])
        with open("%s/%03d.meta.json" % (pdir, n), "w") as f:
            json.dump(meta, f)
        print("ran %03d %s" % (n, meta["label"]), flush=True)


def run_days(state):
    start = state.get("start", time.time())
    return [time.strftime("%Y-%m-%d", time.gmtime(start + d * 86400))
            for d in (-1, 0, 1)]


def normalize(text, phase, binary, shared, state):
    text = re.sub(r'("attachmentId"\s*:\s*")[^"]+"', r'\1<attachmentId>"', text)
    text = re.sub(r"(, attachment )[A-Za-z0-9_-]{20,}", r"\1<attachmentId>",
                  text)
    text = re.sub(r"(%24skiptoken=)[A-Za-z0-9%_.=-]+", r"\1<skiptoken>", text)
    if phase not in WRITE_PHASES:
        return text
    text = re.sub(r"(-- stdout \()\d+ bytes", r"\1- bytes", text)
    text = re.sub(r'"(data|raw)":"([A-Za-z0-9_+/=-]{100,})"', decode_mime, text)
    if not shared:
        own = state.get(binary, {})
        pairs = [(str(v), "<%s>" % k) for k, v in own.items()
                 if k not in ("N", "T") and len(str(v)) >= 6]
        pairs.sort(key=lambda p: (-len(p[0]), p[1]))
        for value, mark in pairs:
            text = text.replace(value, mark)
        text = text.replace(own.get("N", "\0"), "parity-BIN")
        text = text.replace(own.get("T", "\0"), "<T>")
    text = re.sub(r'("historyId"\s*:\s*")\d+"', r'\1<historyId>"', text)
    text = re.sub(r"(History id:\s+)\d+", r"\1<historyId>", text)
    for key in ("@odata.etag", "changeKey", "conversationId",
                "conversationIndex", "webLink"):
        text = re.sub(r'("%s"\s*:\s*")(?:[^"\\]|\\.)*"' % re.escape(key),
                      r'\1<%s>"' % key, text)
    days = "|".join(run_days(state))
    text = re.sub(r"(?:%s)[T ]\d\d:\d\d(?::\d\d(?:\.\d+)?)?(?:Z|[+-]\d\d:\d\d)?"
                  % days, "<run-time>", text)
    start = state.get("start", time.time()) * 1000
    text = re.sub(r"\b1\d{12}\b", lambda m: "<run-ms>" if abs(
        int(m.group(0)) - start) < 2 * 86400000 else m.group(0), text)
    rfc_days = "|".join(time.strftime("%d %b %Y", time.strptime(d, "%Y-%m-%d"))
                        .lstrip("0") for d in run_days(state))
    text = re.sub(r"\w{3}, (?:%s) \d\d:\d\d:\d\d [+-]\d{4}(?: \([A-Z]+\))?"
                  % rfc_days, "<run-date>", text)
    if phase == "gmail-writes":
        # Gmail's own hops on the messages the run inserted or imported.
        hop = r"X-Received|X-Forwarded-Encrypted"
        text = re.sub(r"(?m)^((?:%s):\s+).*$" % hop, r"\1<gmail-hop>", text)
        text = re.sub(r"(?m)^(Received:\s+)by .*$", r"\1<gmail-hop>", text)
        text = re.sub(r'(\{"name":"(?:%s)","value":")(?:[^"\\]|\\.)*"' % hop,
                      r'\1<gmail-hop>"', text)
        text = re.sub(r'(\{"name":"Received","value":")by (?:[^"\\]|\\.)*"',
                      r'\1<gmail-hop>"', text)
        text = re.sub(r"(\\n(?:%s):\s*)(?:[^\\]|\\[^n])*" % hop,
                      r"\1<gmail-hop>", text)
        text = re.sub(r"(\\nReceived: )by (?:[^\\]|\\[^n])*", r"\1<gmail-hop>",
                      text)
        text = re.sub(r'("sizeEstimate"\s*:\s*)\d+', r"\1<size>", text)
        text = re.sub(r"(?m)^(Size:\s+)\d+$", r"\1<size>", text)
        text = re.sub(r'"size":\d+(,"mime":"message/rfc822")', r'"size":<size>\1',
                      text)
        text = re.sub(r"<[A-Za-z0-9_=+.-]+@mail\.gmail\.com>",
                      "<gmail-message-id>", text)
    return text


def decode_mime(m):
    """A raw message in base64, shown decoded so that the normalizations
    reach its headers."""
    import base64
    data = m.group(2)
    try:
        raw = base64.urlsafe_b64decode(data.replace("+", "-").replace("/", "_")
                                       + "=" * (-len(data) % 4))
        decoded = raw.decode("utf-8")
    except ValueError:
        return m.group(0)
    if "\r\n" not in decoded:
        return m.group(0)
    lines = decoded.replace("\r\n", "\n")
    return '"%s":"<base64 of>%s"' % (m.group(1), json.dumps(lines)[1:-1])


def compare():
    state = load_state()
    total = same = 0
    lines = []
    for phase in PHASES:
        pdir = "%s/%s" % (OUT, phase)
        if not os.path.isdir(pdir):
            continue
        for meta_file in sorted(os.listdir(pdir)):
            if not meta_file.endswith(".meta.json"):
                continue
            n = meta_file.split(".")[0]
            with open("%s/%s" % (pdir, meta_file)) as f:
                meta = json.load(f)
            texts = {}
            for name, _ in BINS:
                path = "%s/%s.%s.raw" % (pdir, n, name)
                raw = open(path).read() if os.path.exists(path) else ""
                raw = re.sub(r"^args: .*\n", "", raw, count=1)
                raw = re.sub(r"(-- stdout \(\d+ bytes, sha256 )\w+\)",
                             r"\1-)", raw)
                texts[name] = normalize(raw, phase, name, meta["shared"], state)
                with open("%s/%s.%s.norm" % (pdir, n, name), "w") as f:
                    f.write(texts[name])
            total += 1
            status = "identical" if texts["v3"] == texts["new"] else "DIFFERENT"
            if status == "identical":
                same += 1
            code = re.match(r"exit (-?\d+)", texts["v3"])
            lines.append("%s %s/%s exit %s %s%s" % (
                status, phase, n, code.group(1) if code else "?", meta["label"],
                (" [%s]" % "; ".join(meta["notes"])) if meta["notes"] else ""))
            if status != "identical":
                diff = difflib.unified_diff(
                    texts["v3"].splitlines(), texts["new"].splitlines(),
                    "v3", "new", lineterm="", n=1)
                lines += ["    " + d for d in list(diff)[:40]]
    lines.append("%d cases, %d identical, %d different" % (
        total, same, total - same))
    with open(LIVE + "/summary.txt", "w") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines))


def v3(acct, args, body=None):
    argv = [V3, "-c", CONFIG, "-a", acct] + args
    proc = subprocess.run(argv, capture_output=True, env=env(), cwd=LIVE,
                          timeout=180)
    return proc.returncode, proc.stdout.decode(), proc.stderr.decode()


def v3_json(acct, args):
    code, out, err = v3(acct, args + ["--json"])
    if code != 0:
        raise RuntimeError("v3 %s failed: %s %s" % (" ".join(args), out, err))
    return json.loads(out)


def counts(tag):
    refresh()
    with open(CONFIG, "w") as f:
        f.write(CONFIG_TEXT)
    gm = v3_json("gm", ["gmail", "profile", "get"])
    out = {"gmail.messagesTotal": gm["messagesTotal"],
           "gmail.threadsTotal": gm["threadsTotal"]}
    for folder in ("inbox", "drafts", "deleteditems", "archive"):
        f = v3_json("gr", ["msgraph", "mail-folders", "get", folder])
        out["graph.%s.totalItemCount" % folder] = f.get("totalItemCount")
        out["graph.%s.childFolderCount" % folder] = f.get("childFolderCount")
    whole = v3_json("gr", ["msgraph", "messages", "list", "--top", "1",
                           "--count", "--select", "id"])
    out["graph.messages.count"] = whole.get("count", whole.get("@odata.count"))
    folders = v3_json("gr", ["msgraph", "mail-folders", "list", "--top", "100"])
    out["graph.root.folders"] = len(folders.get("folders", folders.get("value", [])))
    labels = v3_json("gm", ["gmail", "labels", "list"])
    out["gmail.labels"] = len(labels.get("labels", labels if isinstance(labels, list) else []))
    with open("%s/counts-%s.json" % (LIVE, tag), "w") as f:
        json.dump(out, f, indent=1, sort_keys=True)
    print(json.dumps(out, indent=1, sort_keys=True))


def restore_vacation():
    with open(VACATION) as f:
        original = f.read().strip()
    _, raw, _ = v3("gm", ["gmail", "settings", "vacation", "get", "--json"])
    if raw.strip() == original:
        print("vacation settings unchanged, read back matches the saved copy")
        return True
    code, out, err = v3("gm", ["gmail", "request", "put",
                               "users/me/settings/vacation", original])
    if code != 0:
        raise RuntimeError("vacation restore failed: %s %s" % (out, err))
    now = json.dumps(v3_json("gm", ["gmail", "settings", "vacation", "get"]),
                     separators=(",", ":"))
    _, raw, _ = v3("gm", ["gmail", "settings", "vacation", "get", "--json"])
    ok = raw.strip() == original
    print("vacation restored, read back %s the saved copy" % (
        "matches" if ok else "DIFFERS FROM"))
    if not ok:
        print("saved:   %s\nread:    %s" % (original, now))
    return ok


def save_vacation():
    if os.path.exists(VACATION):
        print("vacation-original.json kept from an earlier run")
        return
    code, out, err = v3("gm", ["gmail", "settings", "vacation", "get", "--json"])
    if code != 0:
        sys.exit("cannot read the vacation settings: %s" % err)
    with open(VACATION, "w") as f:
        f.write(out)


def cleanup():
    refresh()
    with open(CONFIG, "w") as f:
        f.write(CONFIG_TEXT)
    state = load_state()
    # Gmail drafts and messages the run created, by the ids it captured.
    for name in ("v3", "new"):
        s = state.get(name, {})
        for key in ("d1", "d2"):
            if key in s:
                code, _, _ = v3("gm", ["gmail", "drafts", "get", s[key]])
                if code == 0:
                    print("gmail: deleting leftover draft %s" % key)
                    v3("gm", ["gmail", "drafts", "delete", s[key]])
        for key in ("m1", "m2", "m3", "m4"):
            if key in s:
                code, _, _ = v3("gm", ["gmail", "messages", "get", s[key],
                                       "--format", "minimal"])
                if code == 0:
                    print("gmail: deleting leftover message %s" % key)
                    v3("gm", ["gmail", "messages", "delete", s[key]])
    # Gmail labels named parity-*, with what they still hold (all of it
    # inserted or imported by the run).
    labels = v3_json("gm", ["gmail", "labels", "list"])
    for label in labels.get("labels", []):
        if not label.get("name", "").startswith("parity-"):
            continue
        listing = v3_json("gm", ["gmail", "messages", "list", "-l", label["id"],
                                 "--include-spam-trash", "-s", "500"])
        ids = [m["id"] for m in listing.get("messages") or []]
        if ids:
            print("gmail: deleting %d messages of %s" % (len(ids), label["name"]))
            v3("gm", ["gmail", "messages", "batch-delete"] + ids)
        print("gmail: deleting label %s" % label["name"])
        v3("gm", ["gmail", "labels", "delete", label["id"]])
    # Gmail filters matching the sender that never writes.
    filters = v3_json("gm", ["gmail", "settings", "filters", "list"])
    for flt in filters.get("filter", filters.get("filters", [])) or []:
        if (flt.get("criteria") or {}).get("from") == "nobody@pimalaya.org":
            print("gmail: deleting filter %s" % flt["id"])
            v3("gm", ["gmail", "settings", "filters", "delete", flt["id"]])
    restore_vacation()
    # Graph folders named parity-* at the root: deleted (Graph moves them
    # to Deleted Items), then deleted for good from there with what they
    # hold.
    root = v3_json("gr", ["msgraph", "mail-folders", "list", "--top", "100"])
    for folder in root.get("folders", root.get("value", [])):
        if folder.get("displayName", "").startswith("parity-"):
            print("graph: deleting folder %s" % folder["displayName"])
            v3("gr", ["msgraph", "mail-folders", "delete", folder["id"]])
    for folder in deleted_parity_folders():
        if folder.get("displayName", "").startswith("parity-"):
            print("graph: purging folder %s from Deleted Items"
                  % folder["displayName"])
            code, out, err = v3("gr", [
                "msgraph", "request", "post",
                "/me/mailFolders/%s/permanentDelete" % folder["id"], "{}"])
            if code != 0:
                print("  failed: %s %s" % (out, err))
    # Graph messages the run created and deleted, now in Deleted Items:
    # found by the Message-ID the run gave them.
    for name in ("v3", "new"):
        tag = state.get(name, {}).get("T")
        for n in ("one", "two"):
            mid = "<%s-%s@parity.pimalaya.org>" % (tag, n)
            url = ("https://graph.microsoft.com/v1.0/me/mailFolders/"
                   "deleteditems/messages?$select=id,subject&"
                   "$filter=internetMessageId%%20eq%%20'%s'" % mid.replace(
                       "@", "%40").replace("<", "%3C").replace(">", "%3E"))
            code, out, err = v3("gr", ["msgraph", "request", "get", url])
            if code != 0:
                print("graph: lookup of %s failed: %s %s" % (mid, out, err))
                continue
            for item in json.loads(out).get("value", []):
                print("graph: purging message %s from Deleted Items"
                      % item.get("subject"))
                code, out, err = v3("gr", [
                    "msgraph", "request", "post",
                    "/me/messages/%s/permanentDelete" % item["id"], "{}"])
                if code != 0:
                    print("  failed: %s %s" % (out, err))
    # What is left.
    left = [lab["name"] for lab in v3_json("gm", ["gmail", "labels", "list"])
            .get("labels", []) if lab.get("name", "").startswith("parity-")]
    print("gmail parity-* labels left: %s" % left)
    got = v3_json("gr", ["msgraph", "mail-folders", "list", "--top", "100"])
    left = [f["displayName"] for f in got.get("folders", [])
            if f.get("displayName", "").startswith("parity-")]
    print("graph parity-* folders left at the root: %s" % left)
    left = [f["displayName"] for f in deleted_parity_folders()]
    print("graph parity-* folders left in Deleted Items: %s" % left)


def deleted_parity_folders():
    """The folders of Deleted Items named parity-*, filtered by Graph (it
    holds over a thousand children, more than a listing page)."""
    url = ("https://graph.microsoft.com/v1.0/me/mailFolders/deleteditems/"
           "childFolders?$select=id,displayName&$top=100&"
           "$filter=startswith(displayName,'parity-')")
    code, out, err = v3("gr", ["msgraph", "request", "get", url])
    if code != 0:
        raise RuntimeError("Deleted Items lookup failed: %s %s" % (out, err))
    return json.loads(out).get("value", [])


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    phase, filters = args[0], args[1:]
    if phase == "compare":
        compare()
    elif phase.startswith("counts-"):
        counts(phase[len("counts-"):])
    elif phase == "cleanup":
        cleanup()
    elif phase == "restore-vacation":
        refresh()
        restore_vacation()
    elif phase in PHASES:
        if phase == "gmail-writes":
            save_vacation()
        run_phase(phase, filters)
        if phase == "gmail-writes":
            restore_vacation()
        compare()
    else:
        sys.exit("unknown phase %s" % phase)


main()
