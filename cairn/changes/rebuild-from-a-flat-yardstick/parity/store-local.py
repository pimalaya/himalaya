"""Builds the template stores of the local parity cases.

One corpus of messages, laid out three ways under TPL: a Maildir (fs
layout, the root as INBOX), a Maildir++ copy, an mbox store (a file per
mailbox and a spool as INBOX, flags in Status and X-Status) and a pimdir
store filled by the seeder (seed-pimdir.sh builds it), its source
declaring every mail capability, and a bare copy declaring none. Run with
nix-shell -p python3 --run "python3 -I store-local.py".
"""

import os
import shutil
import stat
import subprocess

P = "/tmp/claude-1000/s/000664943403/scratchpad/parity"
TPL = P + "/tpl"
SEED = P + "/seed/target/debug/seed-pimdir"

PDF = "JVBERi0xLjQKJcOkw7zDtsOfCg=="

INBOX = [
    ("01", "S", (
        "Message-ID: <m1@example.org>\n"
        "From: Alice <alice@example.org>\n"
        "To: Bob <bob@example.org>\n"
        "Subject: Plain hello\n"
        "Date: Tue, 10 Nov 2026 09:00:00 +0100\n"
        "\n"
        "Hi Bob,\n"
        "\n"
        "From the desk of Alice: how are you?\n"
        "\n"
        "-- \n"
        "Alice\n")),
    ("02", "RS", (
        "Message-ID: <m2@example.org>\n"
        "In-Reply-To: <m1@example.org>\n"
        "References: <m1@example.org>\n"
        "From: =?UTF-8?Q?Ren=C3=A9?= <rene@example.org>\n"
        "Reply-To: list@example.org\n"
        "To: Alice <alice@example.org>, me@example.org\n"
        "Cc: carol@example.org\n"
        "Subject: Re: Plain hello\n"
        "Date: Wed, 11 Nov 2026 10:30:00 +0000\n"
        "\n"
        "> Hi Bob,\n"
        "\n"
        "Fine, thanks.\n")),
    ("03", "N", (
        "Message-ID: <m3@example.org>\n"
        "From: dave@example.org\n"
        "To: me@example.org\n"
        "Subject: Lunch?\n"
        "Date: Thu, 12 Nov 2026 23:15:00 -0500\n"
        "\n"
        "Lunch tomorrow?\n")),
    ("04", "FS", (
        "Message-ID: <m4@example.org>\n"
        "From: Eve <eve@example.org>\n"
        "To: me@example.org\n"
        "Subject: Report attached\n"
        "Date: Fri, 13 Nov 2026 08:00:00 +0200\n"
        "MIME-Version: 1.0\n"
        "Content-Type: multipart/mixed; boundary=\"b4\"\n"
        "\n"
        "--b4\n"
        "Content-Type: text/plain; charset=utf-8\n"
        "\n"
        "See the report attached.\n"
        "--b4\n"
        "Content-Type: application/pdf; name=\"r.pdf\"\n"
        "Content-Disposition: attachment; filename=\"r.pdf\"\n"
        "Content-Transfer-Encoding: base64\n"
        "\n"
        + PDF + "\n"
        "--b4\n"
        "Content-Type: text/plain; charset=utf-8; name=\"notes.txt\"\n"
        "Content-Disposition: attachment; filename=\"notes.txt\"\n"
        "Content-Transfer-Encoding: quoted-printable\n"
        "\n"
        "caf=C3=A9 notes\n"
        "--b4--\n")),
    ("05", "_", (
        "From: Frank <frank@example.org>\n"
        "Subject: No date here\n"
        "\n"
        "undated\n")),
    ("06", "S", (
        "Message-ID: <m6@example.org>\n"
        "From: News <news@example.org>\n"
        "To: me@example.org\n"
        "Subject: HTML newsletter\n"
        "Date: Sat, 14 Nov 2026 07:00:00 +0000\n"
        "MIME-Version: 1.0\n"
        "Content-Type: multipart/alternative; boundary=\"b6\"\n"
        "\n"
        "--b6\n"
        "Content-Type: text/plain; charset=utf-8\n"
        "\n"
        "Plain version.\n"
        "--b6\n"
        "Content-Type: multipart/related; boundary=\"r6\"\n"
        "\n"
        "--r6\n"
        "Content-Type: text/html; charset=utf-8\n"
        "\n"
        "<p>HTML <b>version</b></p><img src=\"cid:logo\">\n"
        "--r6\n"
        "Content-Type: image/png\n"
        "Content-ID: <logo>\n"
        "Content-Transfer-Encoding: base64\n"
        "\n"
        "iVBORw0KGgo=\n"
        "--r6--\n"
        "--b6--\n")),
    ("07", "S", (
        "Message-ID: <m7@example.org>\n"
        "From: Grace <grace@example.org>\n"
        "To: me@example.org\n"
        "Subject: Files\n"
        "Date: Sun, 15 Nov 2026 12:00:00 +0000\n"
        "MIME-Version: 1.0\n"
        "Content-Type: multipart/mixed; boundary=\"b7\"\n"
        "\n"
        "--b7\n"
        "Content-Type: text/plain\n"
        "\n"
        "Two files.\n"
        "--b7\n"
        "Content-Type: text/plain; charset=utf-8\n"
        "Content-Disposition: attachment; filename*=UTF-8''r%C3%A9sum%C3%A9.txt\n"
        "\n"
        "resume\n"
        "--b7\n"
        "Content-Type: application/octet-stream\n"
        "Content-Disposition: attachment\n"
        "Content-Transfer-Encoding: base64\n"
        "\n"
        "AAECAw==\n"
        "--b7--\n")),
    ("08", "DS", (
        "Message-ID: <m8@example.org>\n"
        "From: Me <me@example.org>\n"
        "To: bob@example.org\n"
        "Subject: Draft subject\n"
        "Date: Mon, 16 Nov 2026 06:00:00 +0000\n"
        "\n"
        "draft body\n")),
    ("09", "S", (
        "Message-ID: <m9@example.org>\n"
        "From: Heidi <heidi@example.org>\n"
        "To: me@example.org\n"
        "Subject: Fwd: inner\n"
        "Date: Tue, 17 Nov 2026 06:00:00 +0000\n"
        "MIME-Version: 1.0\n"
        "Content-Type: multipart/mixed; boundary=\"b9\"\n"
        "\n"
        "--b9\n"
        "Content-Type: text/plain\n"
        "\n"
        "Forwarding this.\n"
        "--b9\n"
        "Content-Type: message/rfc822\n"
        "Content-Disposition: attachment; filename=\"inner.eml\"\n"
        "\n"
        "From: inner@example.org\n"
        "Subject: inner\n"
        "\n"
        "inner body\n"
        "--b9--\n")),
    ("10", "S", (
        "Message-ID: <m10@example.org>\r\n"
        "From: =?ISO-8859-1?Q?J=F6rg?= <jorg@example.org>\r\n"
        "To: me@example.org, Bob <bob@example.org>\r\n"
        "Cc: carol@example.org, dave@example.org\r\n"
        "Subject: =?UTF-8?B?UmVwbHkgYWxsIHRlc3Qg8J+Ygg==?=\r\n"
        "Date: Wed, 18 Nov 2026 06:00:00 +0100\r\n"
        "\r\n"
        "Reply to all of us.\r\n")),
]

CORPUS = {
    "INBOX": INBOX,
    "Sent": [
        ("01", "S", (
            "Message-ID: <s1@example.org>\n"
            "From: Me <me@example.org>\n"
            "To: Bob <bob@example.org>\n"
            "Subject: Sent one\n"
            "Date: Mon, 09 Nov 2026 09:00:00 +0100\n"
            "\n"
            "sent body\n")),
    ],
    "Trash": [
        ("01", "S", (
            "Message-ID: <t1@example.org>\n"
            "From: spam@example.org\n"
            "Subject: Trashed\n"
            "Date: Sun, 08 Nov 2026 09:00:00 +0100\n"
            "\n"
            "trash body\n")),
    ],
    "Work": [
        ("01", "FS", (
            "Message-ID: <w1@example.org>\n"
            "From: Boss <boss@example.org>\n"
            "To: me@example.org\n"
            "Subject: Work item\n"
            "Date: Sat, 07 Nov 2026 09:00:00 +0100\n"
            "\n"
            "work body\n")),
    ],
    "Archive": [],
    "Drafts": [],
    "Zedge": [
        ("01", "S", (
            "Message-ID: <z1@example.org>\n"
            "From: a@example.org\n"
            "Subject: =?utf-8?Q?a=4?= cost\n"
            "Date: Tue, 03 Nov 2026 09:00:00 +0000\n"
            "\n"
            "x\n")),
        ("02", "S", (
            "Message-ID: <z2@example.org>\n"
            "From: =?utf-8?Q?B=C3=A9a b?= <b@example.org>\n"
            "Subject: =?utf-8?B?w6k?= broken =?utf-8?Q?a b?=\n"
            "Date: Tue, 03 Nov 2026 10:00:00 +0000\n"
            "\n"
            "x\n")),
    ],
}

PDF_MSG = (
    "Message-ID: <w2@example.org>\n"
    "From: Boss <boss@example.org>\n"
    "To: me@example.org\n"
    "Subject: Summary only\n"
    "Date: Fri, 06 Nov 2026 09:00:00 +0100\n"
    "MIME-Version: 1.0\n"
    "Content-Type: multipart/mixed; boundary=\"bw\"\n"
    "\n"
    "--bw\n"
    "Content-Type: text/plain\n"
    "\n"
    "body never fetched\n"
    "--bw\n"
    "Content-Type: application/pdf; name=\"w.pdf\"\n"
    "Content-Disposition: attachment; filename=\"w.pdf\"\n"
    "Content-Transfer-Encoding: base64\n"
    "\n"
    + PDF + "\n"
    "--bw--\n"
)

SECS = {"INBOX": 1700000000, "Sent": 1700000100, "Trash": 1700000200,
        "Work": 1700000300, "Archive": 0, "Drafts": 0, "Zedge": 1700000400}


def maildir(root, plus):
    for name, msgs in CORPUS.items():
        if name == "INBOX":
            d = root
        elif plus:
            d = root + "/." + name
        else:
            d = root + "/" + name
        for sub in ("cur", "new", "tmp"):
            os.makedirs(d + "/" + sub, exist_ok=True)
        for handle, flags, body in msgs:
            unique = "%d.M%sP1.host" % (SECS[name] + int(handle), handle)
            if flags == "N":
                path = d + "/new/" + unique
            else:
                letters = "".join(sorted(flags.replace("_", "")))
                path = d + "/cur/" + unique + ":2," + letters
            with open(path, "wb") as f:
                f.write(body.encode())


def mbox_entry(flags, body):
    head, _, rest = body.partition("\n\n")
    status = ""
    if flags != "N":
        status += "Status: " + ("RO" if "S" in flags else "O") + "\n"
    xs = "".join(c for c in "AFTD" if {"A": "R", "F": "F", "T": "D", "D": "T"}[c] in flags)
    if xs:
        status += "X-Status: " + xs + "\n"
    lines = []
    for line in rest.split("\n"):
        stripped = line.lstrip(">")
        lines.append(">" + line if stripped.startswith("From ") else line)
    return ("From sender@example.org Tue Nov 10 09:00:00 2026\n"
            + head + "\n" + status + "\n" + "\n".join(lines) + "\n")


def mbox(root):
    os.makedirs(root + "/root")
    for name, msgs in CORPUS.items():
        path = root + "/spool" if name == "INBOX" else root + "/root/" + name
        with open(path, "wb") as f:
            for handle, flags, body in msgs:
                f.write(mbox_entry(flags, body.replace("\r\n", "\n")).encode())


def pimdir(root, declare):
    corpus = P + "/corpus"
    shutil.rmtree(corpus, ignore_errors=True)
    for name, msgs in CORPUS.items():
        os.makedirs(corpus + "/" + name)
        for handle, flags, body in msgs:
            with open("%s/%s/%s.%s.eml" % (corpus, name, handle, flags), "wb") as f:
                f.write(body.encode())
    with open(corpus + "/Work/02.MS.eml", "wb") as f:
        f.write(PDF_MSG.encode())
    subprocess.run([SEED, root, corpus] + (["declare"] if declare else []), check=True)


def main():
    if os.path.exists(TPL):
        for top, dirs, _ in os.walk(TPL):
            for d in dirs:
                os.chmod(os.path.join(top, d), stat.S_IRWXU)
        shutil.rmtree(TPL)
    os.makedirs(TPL)
    maildir(TPL + "/md", False)
    maildir(TPL + "/pp", True)
    mbox(TPL + "/mbox")
    pimdir(TPL + "/pd", True)
    pimdir(TPL + "/pdbare", False)
    for d in ("md", "pp", "mbox"):
        os.makedirs(TPL + "/locked/" + d)
    with open(TPL + "/locked/mbox/spool", "wb") as f:
        f.write(mbox_entry("S", CORPUS["Sent"][0][2]).encode())


main()
