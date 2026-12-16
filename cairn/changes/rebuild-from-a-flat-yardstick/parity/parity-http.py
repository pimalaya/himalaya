"""Compares Himalaya v3 and the io-pim binary on the raw Gmail and Graph
commands, `vacation` and `account check`, offline.

Neither v3's config nor the new one can point the Gmail or Graph API at
another URL, so no case reaches an API: each run sits in a network
namespace of its own (`unshare -rn`, the loopback alone, up), where a
SOCKS5 proxy at 127.0.0.1:1, which would resolve the API host itself,
refuses the connection. No account connects directly: the host's name
service cache (nscd) answers through its socket from outside the
namespace, so a direct connection would still look the API host up.
The broken configurations name the proxy too, should one parse. The
proxy variables are dropped from the environment, so that each case reads
its own configuration alone. What is compared is everything before and
around
the first request: the configuration read, the account and block looked
up, the secret commands run (and how many times, through a counter file),
the session built, the request refused before the session (`request` off
the API origin) and the connection error itself, with stdout, stderr and
the exit status byte for byte.

The configurations are written into SCRATCH by the script itself.

Usage, from this directory:
  nix-shell -p python3 --run "python3 -I parity-http.py [FILTER...]"
A FILTER keeps the cases whose label holds it. Outputs go to OUT.
"""

import difflib
import os
import shlex
import shutil
import subprocess
import sys

P = "/tmp/claude-1000/s/000664943403/scratchpad/parity"
SCRATCH = P + "/http"
RUN = SCRATCH + "/run"
OUT = SCRATCH + "/out"
BINS = [
    ("v3", os.environ.get("PARITY_V3", P + "/v3/himalaya")),
    ("new", os.environ.get("PARITY_NEW", P + "/new/himalaya")),
]
DOWN = 'proxy.url = "socks5://127.0.0.1:1"'
COUNT = "sh -c 'echo %s >> \"$HOME/count\"; printf tok'"


def block(proto, extra=(), token='auth.token.raw = "tok"', proxy=True):
    lines = ["%s.%s" % (proto, token)]
    if proxy:
        lines.append("%s.%s" % (proto, DOWN))
    lines += ["%s.%s" % (proto, line) for line in extra]
    return lines


def accounts():
    acc = {}
    for proto, p in (("gmail", "gm"), ("msgraph", "gr")):
        acc[p] = block(proto)
        acc[p + "-cmd"] = block(proto, token='auth.token.cmd = "%s"' % (
            COUNT % p).replace('"', '\\"'))
        acc[p + "-fail"] = block(proto, token='auth.token.cmd = "false"')
        acc[p + "-missing"] = block(
            proto, token='auth.token.cmd = "/nonexistent/ortie token"')
        acc[p + "-empty"] = block(proto, token='auth.token.cmd = "true"')
        acc[p + "-cert"] = block(proto, ['tls.cert = "/nonexistent/ca.pem"'])
        acc[p + "-proxy-secret"] = block(proto, [
            'proxy.username = "proxy"', 'proxy.password.cmd = "false"'])
        acc[p + "-proxy-scheme"] = block(proto, proxy=False, extra=[
            'proxy.url = "ftp://127.0.0.1:1"'])
        acc[p + "-user"] = block(proto, [
            'user-id = "a b@x.org"', "alpn = []"])
    acc["both"] = (
        block("gmail", token='auth.token.cmd = "%s"' % (
            COUNT % "both").replace('"', '\\"'))
        + block("msgraph", token='auth.token.cmd = "%s"' % (
            COUNT % "both").replace('"', '\\"')))
    acc["gm-jmap"] = block("gmail") + [
        'jmap.server = "http://127.0.0.1:1/jmap/session"',
        'jmap.auth.bearer.token.raw = "tok"',
    ]
    acc["md"] = ['maildir.root = "%s/md"' % RUN]
    text = ""
    for name, lines in acc.items():
        text += '[accounts.%s]\nemail = "me@example.org"\n' % name
        text += "".join(line + "\n" for line in lines) + "\n"
    return text


GOOD = accounts()
BAD = {
    "unknown": ["gmail.unknown-key = 1"],
    "notoken": ['gmail.user-id = "me"'],
    "alpn": ['msgraph.alpn = "h2"'],
    "token": ["msgraph.auth.token = 3"],
}
for name, lines in BAD.items():
    text = ""
    for proto, p in (("gmail", "gm"), ("msgraph", "gr")):
        own = ["%s.%s" % (proto, DOWN)]
        own += [line for line in lines if line.startswith(proto)]
        tokenless = name == "notoken" and proto == "gmail"
        if not tokenless and not any(".auth.token" in line for line in own):
            own.append('%s.auth.token.raw = "tok"' % proto)
        text += '[accounts.%s]\nemail = "me@example.org"\n%s\n' % (
            p, "".join(line + "\n" for line in own))
    BAD[name] = text

MSG = (
    "From: Me <me@example.org>\n"
    "To: Bob <bob@example.org>\n"
    "Subject: Hi\n"
    "Message-ID: <hi@example.org>\n"
    "\n"
    "body\n"
)

GMAIL = [
    "request get users/me/profile",
    "request delete users/me/labels/L1",
    "request post users/me/labels '{\"name\":\"x\"}'",
    "request patch users/me/labels/L1 'nojson'",
    "request get https://evil.example/gmail/v1/users/me/profile",
    "request get https://gmail.googleapis.com/gmail/v1/users/me/profile",
    "profile get",
    "labels list",
    "labels get INBOX",
    "labels create Work",
    "labels update L1 Job",
    "labels delete L1",
    "messages list",
    "messages list --max-results 2 --label-ids INBOX -q from:x",
    "messages get m1",
    "messages get m1 --format raw",
    "messages send",
    "messages import",
    "messages insert",
    "messages modify m1 --add-label-ids STARRED",
    "messages trash m1",
    "messages untrash m1",
    "messages delete m1",
    "messages batch-modify m1 m2 --add-label-ids STARRED",
    "messages batch-delete m1 m2",
    "attachments get m1 a1",
    "drafts list",
    "drafts get d1",
    "drafts create",
    "drafts update d1",
    "drafts send d1",
    "drafts delete d1",
    "threads list",
    "threads get t1",
    "threads modify t1 --add-label-ids STARRED",
    "threads trash t1",
    "threads untrash t1",
    "threads delete t1",
    "history list --start-history-id 1",
    "settings vacation get",
    "settings vacation set --enable",
    "settings imap get",
    "settings pop get",
    "settings language get",
    "settings language set --display-language fr",
    "settings auto-forwarding get",
    "settings filters list",
    "settings filters get f1",
    "settings filters delete f1",
    "settings forwarding-addresses list",
    "settings forwarding-addresses get a@x.org",
    "settings delegates list",
    "settings delegates get a@x.org",
    "settings send-as list",
    "settings send-as get a@x.org",
    "settings send-as verify a@x.org",
]

MSGRAPH = [
    "request get /me",
    "request delete /me/messages/m1",
    "request post /me/mailFolders '{\"displayName\":\"x\"}'",
    "request patch /me/mailFolders/F1 'nojson'",
    "request get https://evil.example/v1.0/me",
    "request get https://graph.microsoft.com/v1.0/me",
    "profile get",
    "mail-folders list",
    "mail-folders list --page-token https://evil.example/v1.0/me/mailFolders",
    "mail-folders child-folders inbox",
    "mail-folders get inbox",
    "mail-folders create Work",
    "mail-folders rename F1 Job",
    "mail-folders copy F1 inbox",
    "mail-folders move F1 inbox",
    "mail-folders delete F1",
    "messages list",
    "messages list -f inbox --top 2 --skip 1 --count",
    "messages list --search subject:x",
    "messages list --page-token https://evil.example/v1.0/me/messages?%24skip=2",
    "messages get m1",
    "messages get m1 --raw",
    "messages create",
    "messages update m1 --read",
    "messages send",
    "messages send-draft m1",
    "messages copy m1 inbox",
    "messages move m1 inbox",
    "messages delete m1",
    "attachments list m1",
    "attachments get m1 a1",
    "attachments create m1 /nonexistent/file.txt",
    "attachments delete m1 a1",
]

SHORT = {
    "gmail": ["profile get", "labels list --json", "request get users/me/profile"],
    "msgraph": ["profile get", "mail-folders list --json", "request get /me"],
}

WRITES = ("send", "import", "insert", "create", "update d1")


def cases():
    out = []
    for proto, p, commands in (("gmail", "gm", GMAIL), ("msgraph", "gr", MSGRAPH)):
        for command in commands:
            stdin = MSG if command.endswith(WRITES) else None
            for json in ("", " --json"):
                label = "%s %s%s" % (p, command, json)
                out.append((label, "good", "-a %s %s %s%s" % (p, proto, command, json), stdin))
        for variant in ("cmd", "fail", "missing", "empty", "cert",
                        "proxy-secret", "proxy-scheme", "user"):
            account = "%s-%s" % (p, variant)
            for command in SHORT[proto]:
                label = "%s %s" % (account, command)
                out.append((label, "good", "-a %s %s %s" % (account, proto, command), None))
            for command in ("account check", "account check --json"):
                out.append(("%s %s" % (account, command), "good",
                            "-a %s %s" % (account, command), None))
            if proto == "gmail":
                for command in ("vacation get", "vacation get --json",
                                "vacation set --enable --json"):
                    out.append(("%s %s" % (account, command), "good",
                                "-a %s %s" % (account, command), None))
        out.append(("%s other block" % p, "good", "-a md %s profile get" % proto, None))
        out.append(("%s other block json" % p, "good",
                    "-a md %s profile get --json" % proto, None))
        out.append(("%s unknown account" % p, "good", "-a nope %s profile get" % proto, None))
        out.append(("%s repl" % p, "good", "-a %s-cmd repl" % p,
                    "%s profile get\n%s profile get\naccount check\n" % (proto, proto)))
        for bad in BAD:
            out.append(("%s bad %s" % (p, bad), bad, "-a %s %s profile get" % (p, proto), None))
            out.append(("%s bad %s check" % (p, bad), bad, "-a %s account check" % p, None))
    for command in ("vacation get", "vacation get --json", "vacation set --subject S",
                    "vacation set --enable --json"):
        out.append(("gm " + command, "good", "-a gm " + command, None))
        out.append(("gm-jmap " + command, "good", "-a gm-jmap " + command, None))
        out.append(("gm-jmap --backend gmail " + command, "good",
                    "-a gm-jmap --backend gmail " + command, None))
        out.append(("gr " + command, "good", "-a gr " + command, None))
        out.append(("md " + command, "good", "-a md " + command, None))
    for command in ("account check", "account check --json",
                    "account check --backend gmail", "account check --backend msgraph"):
        out.append(("both " + command, "good", "-a both " + command, None))
    out.append(("gm-cmd repl vacation", "good", "-a gm-cmd repl",
                "vacation get\ngmail profile get\nvacation get\ngmail labels list\n"))
    out.append(("both repl", "good", "-a both repl",
                "gmail profile get\nmsgraph profile get\nvacation get\naccount check\n"))
    return out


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
    e.pop("XDG_CONFIG_DIRS", None)
    e.pop("MAIL", None)
    e.pop("RUST_LOG", None)
    return e


def run_one(binary, config, args, stdin):
    shutil.rmtree(RUN, ignore_errors=True)
    os.makedirs(RUN + "/home")
    os.makedirs(RUN + "/md/cur")
    os.makedirs(RUN + "/md/new")
    os.makedirs(RUN + "/md/tmp")
    cfg = "%s/%s.toml" % (SCRATCH, config)
    jail = 'ip link set lo up && exec "$0" "$@"'
    argv = ["unshare", "-rn", "sh", "-c", jail, binary, "-c", cfg]
    try:
        proc = subprocess.run(
            argv + shlex.split(args),
            input=(stdin or "").encode(),
            capture_output=True,
            cwd=RUN,
            env=env(),
            timeout=60,
        )
        out, err, code = proc.stdout, proc.stderr, proc.returncode
    except subprocess.TimeoutExpired:
        out, err, code = b"", b"TIMEOUT", -1
    count = ""
    if os.path.exists(RUN + "/home/count"):
        with open(RUN + "/home/count") as f:
            count = f.read()
    text = "exit %d\n-- stdout\n%s\n-- stderr\n%s\n-- secret runs\n%s" % (
        code,
        out.decode("utf-8", "backslashreplace"),
        err.decode("utf-8", "backslashreplace"),
        count,
    )
    return text, code


def main():
    filters = sys.argv[1:]
    os.makedirs(SCRATCH, exist_ok=True)
    with open(SCRATCH + "/good.toml", "w") as f:
        f.write(GOOD)
    for name, text in BAD.items():
        with open("%s/%s.toml" % (SCRATCH, name), "w") as f:
            f.write(text)
    if not filters:
        shutil.rmtree(OUT, ignore_errors=True)
    os.makedirs(OUT, exist_ok=True)
    same = diff = 0
    codes = {}
    for n, (label, config, args, stdin) in enumerate(cases()):
        if filters and not any(f in label for f in filters):
            continue
        texts = {}
        for name, binary in BINS:
            texts[name], code = run_one(binary, config, args, stdin)
        codes[code] = codes.get(code, 0) + 1
        base = "%s/%03d" % (OUT, n)
        with open(base + ".v3", "w") as f:
            f.write(label + "\n" + args + "\n" + texts["v3"])
        if texts["v3"] == texts["new"]:
            same += 1
            print("identical: %s (exit %d)" % (label, code))
            if os.path.exists(base + ".new"):
                os.remove(base + ".new")
        else:
            diff += 1
            with open(base + ".new", "w") as f:
                f.write(label + "\n" + args + "\n" + texts["new"])
            print("DIFFERENT: %s [%s]" % (label, base))
            lines = list(difflib.unified_diff(
                texts["v3"].splitlines(), texts["new"].splitlines(),
                "v3", "new", lineterm="", n=1))
            for line in lines[:40]:
                print("    " + line)
    print("exit codes (v3): %s" % sorted(codes.items()))
    print("%d identical, %d different" % (same, diff))


main()
