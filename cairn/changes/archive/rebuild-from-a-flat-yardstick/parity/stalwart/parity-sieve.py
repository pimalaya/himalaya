"""Compares Himalaya v3 and the io-pim binary on the local Stalwart's
ManageSieve listener (host port 21190, cleartext, mapped by start.sh).

Each case runs each binary with config-sieve.toml, HOME and the XDG
directories inside a fresh run directory, and compares stdout, stderr, the
exit status, the run directory afterwards and the server's scripts
afterwards: every script LISTSCRIPTS names, its active mark and its
content, read over a ManageSieve session of the script's own.

The scripts are reset before each binary of a write case (`w`), and before
a read case when the previous run changed them: the active script is
deactivated, every script deleted, then SEED is uploaded (`filters`,
active, and `spam`). Nothing else of the container is reset: the IMAP and
SMTP listeners serve the `account check` and `vacation` cases of the
st-full account, which only log in or read.

The cases cover every `sieve` subcommand (capability, list, get, put,
check, rename, delete, activate, deactivate, raw), text and JSON, their
errors (a missing script, an invalid script, a name taken), the session
refused (password, port, TLS, STARTTLS, cleartext authentication, scheme,
socket, proxy, secret commands, SASL mechanisms), `account check` and
`account capability` on sieve blocks, `vacation` on accounts with a sieve
block, `-b` on a raw command, and a REPL session.

Normalized, because v3 draws them anew on each run too: nothing found so
far. The FUTURERELEASE and date rules of parity-stalwart.py are applied
should a case reach SMTP.

If port 21190 does not answer (a container created before start.sh mapped
it), the container is recreated and seeded (stop.sh, start.sh, seed.sh).

Usage, from this directory:
  nix-shell -p python3 --run "python3 -I parity-sieve.py [FILTER...]"
A FILTER keeps the cases whose label holds it. Outputs go to OUT
(`sieve-<n>.v3`, and `.new` when different). The container is left
running.
"""

import base64
import difflib
import hashlib
import os
import re
import shlex
import shutil
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
S = "/tmp/claude-1000/s/000664943403/scratchpad"
W = S + "/stalwart"
P = S + "/stalwart-parity"
RUN = P + "/sieve-run"
OUT = P + "/out"
V3 = os.environ.get("PARITY_V3", S + "/parity/v3/himalaya")
NEW = os.environ.get("PARITY_NEW", S + "/parity/new/himalaya")
BINS = [("v3", V3), ("new", NEW)]
CFG = HERE + "/config-sieve.toml"

USER = "test@pimalaya.org"
PASS = "P!malaya-test-2026"
IMAP = ("127.0.0.1", 21143)
SIEVE = ("127.0.0.1", 21190)

TZ = "Asia/Kolkata"
os.environ["TZ"] = TZ
time.tzset()

SEED = [
    ("filters", 'require ["fileinto"];\r\n'
                'if header :contains "subject" "invoice" {\r\n'
                '  fileinto "Archive";\r\n'
                '}\r\n', True),
    ("spam", 'require ["fileinto"];\r\n'
             'if header :contains "x-spam-flag" "yes" {\r\n'
             '  fileinto "Junk Mail";\r\n'
             '}\r\n', False),
]

BAD = "if true { fileinto"
STDIN_GOOD = 'require "fileinto";\nif header :is "from" "a@b.c" { fileinto "Archive"; }\n'
STDIN_BAD = "this is not sieve\n"

REPL = (
    "sieve list\n"
    "sieve get filters\n"
    "sieve put repl 'keep;'\n"
    "sieve list\n"
    "sieve get nope\n"
    "sieve activate repl\n"
    "sieve list\n"
    "sieve check 'keep;'\n"
    "sieve rename repl repl2\n"
    "sieve deactivate\n"
    "sieve delete repl2\n"
    "sieve raw -- LISTSCRIPTS\n"
    "sieve capability\n"
    "sieve list\n"
)

# (label, arguments, options): `w` resets the scripts before each binary,
# `stdin` feeds the binary. Arguments without `-a` run on st-sieve.
CASES = [
    # capability
    ("capability", "sieve capability", {}),
    ("capability json", "sieve capability --json", {}),
    # list
    ("list", "sieve list", {}),
    ("list json", "sieve list --json", {}),
    ("list after deactivate", "sieve list", {"w": 1, "pre": "deactivate"}),
    ("list after deactivate json", "sieve list --json", {"w": 1, "pre": "deactivate"}),
    ("list empty", "sieve list", {"w": 1, "pre": "empty"}),
    ("list empty json", "sieve list --json", {"w": 1, "pre": "empty"}),
    # get
    ("get", "sieve get filters", {}),
    ("get json", "sieve get filters --json", {}),
    ("get inactive", "sieve get spam", {}),
    ("get missing", "sieve get nope", {}),
    ("get missing json", "sieve get nope --json", {}),
    ("get empty name", "sieve get ''", {}),
    ("get no name", "sieve get", {}),
    # put
    ("put inline", "sieve put new %s" % shlex.quote('require "fileinto"; fileinto "Archive";'), {"w": 1}),
    ("put inline json", "sieve put new --json %s" % shlex.quote('require "fileinto"; fileinto "Archive";'), {"w": 1}),
    ("put words", "sieve put new keep ';'", {"w": 1}),
    ("put stdin", "sieve put new", {"w": 1, "stdin": STDIN_GOOD}),
    ("put stdin json", "sieve put new --json", {"w": 1, "stdin": STDIN_GOOD}),
    ("put replace", "sieve put spam 'discard;'", {"w": 1}),
    ("put replace active", "sieve put filters 'keep;'", {"w": 1}),
    ("put invalid", "sieve put new %s" % shlex.quote(BAD), {"w": 1}),
    ("put invalid json", "sieve put new --json %s" % shlex.quote(BAD), {"w": 1}),
    ("put invalid stdin", "sieve put new", {"w": 1, "stdin": STDIN_BAD}),
    ("put empty stdin", "sieve put new", {"w": 1, "stdin": ""}),
    ("put unicode name", "sieve put 'café' 'keep;'", {"w": 1}),
    ("put empty name", "sieve put '' 'keep;'", {"w": 1}),
    ("put no name", "sieve put", {}),
    # check
    ("check valid", "sieve check %s" % shlex.quote('require "fileinto"; fileinto "Archive";'), {}),
    ("check valid json", "sieve check --json 'keep;'", {}),
    ("check invalid", "sieve check %s" % shlex.quote(BAD), {}),
    ("check invalid json", "sieve check --json %s" % shlex.quote(BAD), {}),
    ("check stdin", "sieve check", {"stdin": STDIN_GOOD}),
    ("check stdin invalid", "sieve check", {"stdin": STDIN_BAD}),
    ("check empty stdin", "sieve check", {"stdin": ""}),
    ("check unknown extension", "sieve check %s" % shlex.quote('require "nope"; keep;'), {}),
    # rename
    ("rename", "sieve rename spam junk", {"w": 1}),
    ("rename json", "sieve rename spam junk --json", {"w": 1}),
    ("rename active", "sieve rename filters rules", {"w": 1}),
    ("rename missing", "sieve rename nope other", {"w": 1}),
    ("rename missing json", "sieve rename nope other --json", {"w": 1}),
    ("rename taken", "sieve rename spam filters", {"w": 1}),
    ("rename same", "sieve rename spam spam", {"w": 1}),
    # delete
    ("delete", "sieve delete spam", {"w": 1}),
    ("delete json", "sieve delete spam --json", {"w": 1}),
    ("delete active", "sieve delete filters", {"w": 1}),
    ("delete active json", "sieve delete filters --json", {"w": 1}),
    ("delete missing", "sieve delete nope", {"w": 1}),
    ("delete missing json", "sieve delete nope --json", {"w": 1}),
    # activate
    ("activate", "sieve activate spam", {"w": 1}),
    ("activate json", "sieve activate spam --json", {"w": 1}),
    ("activate active", "sieve activate filters", {"w": 1}),
    ("activate missing", "sieve activate nope", {"w": 1}),
    ("activate missing json", "sieve activate nope --json", {"w": 1}),
    ("activate empty name", "sieve activate ''", {"w": 1}),
    # deactivate
    ("deactivate", "sieve deactivate", {"w": 1}),
    ("deactivate json", "sieve deactivate --json", {"w": 1}),
    ("deactivate none active", "sieve deactivate", {"w": 1, "pre": "deactivate"}),
    # raw
    ("raw capability", "sieve raw -- CAPABILITY", {}),
    ("raw capability json", "sieve raw --json -- CAPABILITY", {}),
    ("raw listscripts", "sieve raw -- LISTSCRIPTS", {}),
    ("raw getscript", "sieve raw -- GETSCRIPT '\"filters\"'", {}),
    ("raw getscript missing", "sieve raw -- GETSCRIPT '\"nope\"'", {}),
    ("raw noop", "sieve raw -- NOOP", {}),
    ("raw noop tag", "sieve raw -- NOOP '\"tag\"'", {}),
    ("raw unknown", "sieve raw -- FROB", {}),
    ("raw unknown json", "sieve raw --json -- FROB", {}),
    ("raw stdin", "sieve raw", {"stdin": "LISTSCRIPTS\n"}),
    ("raw stdin crlf", "sieve raw", {"stdin": "LISTSCRIPTS\r\n"}),
    ("raw empty", "sieve raw", {"stdin": ""}),
    ("raw setactive", "sieve raw -- SETACTIVE '\"spam\"'", {"w": 1}),
    ("raw logout", "sieve raw -- LOGOUT", {}),
    ("raw havespace", "sieve raw -- HAVESPACE '\"x\"' 10", {}),
    # the backend flag and accounts without a sieve block
    ("backend flag ignored", "-b imap sieve list", {}),
    ("backend flag sieve", "-b sieve sieve list", {}),
    ("no sieve block", "-a st-nosieve sieve list", {}),
    ("no sieve block json", "-a st-nosieve sieve list --json", {}),
    ("full list", "-a st-full sieve list", {}),
    ("unknown account", "-a nope sieve list", {}),
    ("unknown account json", "-a nope sieve list --json", {}),
    # sessions refused or reached otherwise
    ("bad password", "-a st-bad sieve list", {}),
    ("bad password json", "-a st-bad sieve list --json", {}),
    ("down", "-a st-down sieve list", {}),
    ("down json", "-a st-down sieve list --json", {}),
    ("cleartext auth refused", "-a st-cleartext sieve list", {}),
    ("cleartext auth refused json", "-a st-cleartext sieve list --json", {}),
    ("starttls", "-a st-starttls sieve list", {}),
    ("starttls json", "-a st-starttls sieve list --json", {}),
    ("bare authority", "-a st-bare sieve list", {}),
    ("tls on cleartext", "-a st-tls sieve list", {}),
    ("tls on cleartext json", "-a st-tls sieve list --json", {}),
    ("tls with starttls", "-a st-tls-starttls sieve list", {}),
    ("tls cert missing", "-a st-cert sieve list", {}),
    ("scheme", "-a st-scheme sieve list", {}),
    ("scheme json", "-a st-scheme sieve list --json", {}),
    ("unix socket", "-a st-unix sieve list", {}),
    ("proxy down", "-a st-proxy-down sieve list", {}),
    ("proxy secret", "-a st-proxy-secret sieve list", {}),
    ("login", "-a st-login sieve list", {}),
    ("authzid", "-a st-authzid sieve list", {}),
    ("scram", "-a st-scram sieve list", {}),
    ("scram json", "-a st-scram sieve list --json", {}),
    ("xoauth2", "-a st-xoauth2 sieve list", {}),
    ("oauthbearer", "-a st-oauthbearer sieve list", {}),
    ("anonymous", "-a st-anon sieve list", {}),
    ("no sasl", "-a st-nosasl sieve list", {}),
    ("no sasl json", "-a st-nosasl sieve list --json", {}),
    ("secret command", "-a st-cmd-ok sieve list", {}),
    ("secret failing", "-a st-cmd-false sieve list", {}),
    ("secret failing json", "-a st-cmd-false sieve list --json", {}),
    ("secret missing", "-a st-cmd-missing sieve list", {}),
    ("secret empty", "-a st-cmd-empty sieve list --json", {}),
    # account check
    ("check", "account check", {}),
    ("check json", "account check --json", {}),
    ("check sieve only", "-b sieve account check", {}),
    ("check full", "-a st-full account check", {}),
    ("check full json", "-a st-full account check --json", {}),
    ("check full sieve only", "-a st-full -b sieve account check --json", {}),
    ("check full imap only", "-a st-full -b imap account check", {}),
    ("check bad password", "-a st-bad account check", {}),
    ("check bad password json", "-a st-bad account check --json", {}),
    ("check down", "-a st-down account check", {}),
    ("check down json", "-a st-down account check --json", {}),
    ("check cleartext refused", "-a st-cleartext account check", {}),
    ("check cleartext refused json", "-a st-cleartext account check --json", {}),
    ("check starttls", "-a st-starttls account check --json", {}),
    ("check bare", "-a st-bare account check", {}),
    ("check tls on cleartext", "-a st-tls account check", {}),
    ("check tls on cleartext json", "-a st-tls account check --json", {}),
    ("check tls with starttls", "-a st-tls-starttls account check", {}),
    ("check tls cert missing", "-a st-cert account check", {}),
    ("check scheme", "-a st-scheme account check --json", {}),
    ("check unix socket", "-a st-unix account check --json", {}),
    ("check proxy down", "-a st-proxy-down account check", {}),
    ("check proxy secret", "-a st-proxy-secret account check", {}),
    ("check login", "-a st-login account check", {}),
    ("check authzid", "-a st-authzid account check --json", {}),
    ("check scram", "-a st-scram account check --json", {}),
    ("check xoauth2", "-a st-xoauth2 account check", {}),
    ("check anonymous", "-a st-anon account check --json", {}),
    ("check no sasl", "-a st-nosasl account check", {}),
    ("check secret command", "-a st-cmd-ok account check", {}),
    ("check secret failing", "-a st-cmd-false account check", {}),
    ("check secret failing json", "-a st-cmd-false account check --json", {}),
    ("check secret missing", "-a st-cmd-missing account check", {}),
    ("check secret empty", "-a st-cmd-empty account check --json", {}),
    ("check no sieve block", "-a st-nosieve -b sieve account check", {}),
    # account capability
    ("capability table", "account capability", {}),
    ("capability table json", "account capability --json", {}),
    ("capability full", "-a st-full account capability", {}),
    ("capability full json", "-a st-full account capability --json", {}),
    # vacation over an account holding a sieve block
    ("vacation get", "vacation get", {}),
    ("vacation get json", "vacation get --json", {}),
    ("vacation set", "vacation set --enable --subject Away --text 'Back soon'", {"w": 1}),
    ("vacation full get", "-a st-full vacation get", {}),
    ("vacation full get json", "-a st-full vacation get --json", {}),
    ("vacation full set", "-a st-full vacation set --enable --subject Away --text 'Back soon'", {"w": 1}),
    ("vacation full sieve", "-a st-full -b sieve vacation get", {}),
    # the unified commands refused on a sieve-only account
    ("mailbox list", "mailbox list", {}),
    ("mailbox list json", "mailbox list --json", {}),
    ("envelope list", "envelope list", {}),
    # sessions
    ("repl session", "repl", {"w": 1, "stdin": REPL}),
    ("repl session json", "--json repl", {"w": 1, "stdin": REPL}),
]


class Sieve:
    """A minimal ManageSieve client (RFC 5804) for the readback and the
    reset, logged in with PLAIN over the cleartext listener."""

    def __init__(self):
        self.sock = socket.create_connection(SIEVE, timeout=20)
        self.buf = b""
        self.response()
        self.command(b'AUTHENTICATE "PLAIN" "%s"' % base64.b64encode(
            ("\0%s\0%s" % (USER, PASS)).encode()))

    def line(self):
        while b"\r\n" not in self.buf:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise EOFError("ManageSieve connection closed")
            self.buf += chunk
        line, self.buf = self.buf.split(b"\r\n", 1)
        return line

    def exact(self, n):
        while len(self.buf) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise EOFError("ManageSieve connection closed")
            self.buf += chunk
        data, self.buf = self.buf[:n], self.buf[n:]
        return data

    def response(self):
        lines = []
        while True:
            line = self.line()
            found = re.search(rb"\{(\d+)\+?\}$", line)
            if found:
                lines.append(line[:found.start()] + b'"' + self.exact(int(found.group(1))) + b'"')
                continue
            if re.match(rb"^(OK|NO|BYE)\b", line):
                if not line.startswith(b"OK"):
                    raise RuntimeError(line.decode("utf-8", "replace"))
                return lines
            lines.append(line)

    def command(self, cmd):
        self.sock.sendall(cmd + b"\r\n")
        return self.response()

    def literal(self, data):
        return b"{%d+}\r\n%s" % (len(data), data)

    def scripts(self):
        out = []
        for line in self.command(b"LISTSCRIPTS"):
            found = re.match(rb'^"((?:[^"\\]|\\.)*)"( ACTIVE)?$', line)
            if found:
                out.append((found.group(1), bool(found.group(2))))
        return out

    def get(self, name):
        lines = self.command(b'GETSCRIPT "%s"' % name)
        data = b"\n".join(lines)
        return data[1:-1] if data.startswith(b'"') else data

    def close(self):
        try:
            self.command(b"LOGOUT")
        except Exception:
            pass
        self.sock.close()


def sh(cmd):
    return subprocess.run(cmd, shell=True, capture_output=True)


def port_open():
    try:
        socket.create_connection(SIEVE, timeout=3).close()
        return True
    except OSError:
        return False


def recreate():
    for step in ("stop.sh", "start.sh"):
        done = sh(W + "/" + step)
        if done.returncode:
            sys.exit("%s failed: %s" % (step, done.stderr.decode()))
    done = subprocess.run([sys.executable, "-I", W + "/seed.py", IMAP[0],
                           str(IMAP[1]), USER, PASS], capture_output=True)
    if done.returncode:
        sys.exit("seed failed: %s" % done.stderr.decode())


def state():
    for _ in range(5):
        try:
            s = Sieve()
            out = []
            for name, active in sorted(s.scripts()):
                out.append("SCRIPT %s%s\n%s" % (
                    name.decode("utf-8", "backslashreplace"),
                    " ACTIVE" if active else "",
                    s.get(name).decode("utf-8", "backslashreplace")))
            s.close()
            return "\n".join(out)
        except Exception as err:
            last = err
            time.sleep(1)
    return "STATE UNREADABLE %r" % last


def reset(variant=None):
    s = Sieve()
    s.command(b'SETACTIVE ""')
    for name, _ in s.scripts():
        s.command(b'DELETESCRIPT "%s"' % name)
    if variant != "empty":
        for name, body, active in SEED:
            s.command(b'PUTSCRIPT "%s" %s' % (name.encode(), s.literal(body.encode())))
            if active and variant != "deactivate":
                s.command(b'SETACTIVE "%s"' % name.encode())
    s.close()


def normalize(text):
    """Replaces what each run draws anew, in v3 as in the new binary."""
    now = (time.gmtime(), time.localtime())
    for day in {time.strftime("%d %b %Y", t) for t in now}:
        for d in {day, day.lstrip("0")}:
            text = re.sub(r"(\w{3}, )?%s \d\d:\d\d:\d\d [+-]\d{4}( \(\w+\))?" % d, "NOWRFC", text)
    text = re.sub(r"(FUTURERELEASE \d+ )\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", r"\1LATER", text)
    return text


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
            if b"\0" in data:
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
    for key in ("XDG_CONFIG_DIRS", "MAIL", "all_proxy", "ALL_PROXY",
                "https_proxy", "HTTPS_PROXY", "http_proxy", "HTTP_PROXY"):
        e.pop(key, None)
    return e


class Server:
    def __init__(self):
        self.pristine = None
        self.dirty = True

    def ensure(self, opts):
        variant = opts.get("pre")
        if opts.get("w") or self.dirty:
            reset(variant)
            now = state()
            if variant is None:
                self.pristine = now
            self.dirty = variant is not None


def run_one(server, binary, args, opts):
    server.ensure(opts)
    shutil.rmtree(RUN, ignore_errors=True)
    os.makedirs(RUN + "/home")
    stdin = opts.get("stdin")
    try:
        proc = subprocess.run([binary, "-c", CFG] + args,
                              input=stdin.encode() if stdin is not None else b"",
                              capture_output=True, cwd=RUN, env=env(), timeout=60)
        out, err, code = proc.stdout, proc.stderr, proc.returncode
    except subprocess.TimeoutExpired:
        out, err, code = b"", b"TIMEOUT", -1
    files = tree(RUN)
    now = state()
    if now != server.pristine:
        server.dirty = True
    text = "exit %d\n-- stdout\n%s\n-- stderr\n%s\n-- files\n%s\n-- state\n%s\n" % (
        code, out.decode("utf-8", "backslashreplace"),
        err.decode("utf-8", "backslashreplace"), files, now)
    return normalize(text), code


def main():
    filters = sys.argv[1:]
    os.makedirs(OUT, exist_ok=True)
    for f in ("start.sh", "stop.sh", "seed.sh", "seed.py"):
        shutil.copy(os.path.join(HERE, f), os.path.join(W, f))
    if not port_open():
        print("port %d closed: recreating the container" % SIEVE[1], flush=True)
        recreate()
    server = Server()
    same = diff = 0
    cases = [(l, a if a.startswith("-a ") else "-a st-sieve " + a, o) for l, a, o in CASES]
    for n, (label, args, opts) in enumerate(cases):
        full = "sieve " + label
        if filters and not any(f in full for f in filters):
            continue
        argv = shlex.split(args)
        texts = {}
        for name, binary in BINS:
            texts[name], code = run_one(server, binary, argv, opts)
        base = "%s/sieve-%03d" % (OUT, n)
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
        reset()
    shutil.rmtree(RUN, ignore_errors=True)
    print("%d identical, %d different" % (same, diff))


main()
