"""Seeds the Stalwart test account over IMAP APPEND.

Usage: python3 -I seed.py HOST PORT USER PASSWORD [--force]

Refuses to seed twice (INBOX not empty) unless --force is given.
"""

import imaplib
import re
import sys
import time
from email.message import EmailMessage
from email.utils import format_datetime, parsedate_to_datetime
from email.headerregistry import Address

ME = Address("Test User", "test", "pimalaya.org")
ALICE = Address("Alice Martin", "alice", "example.org")
BOB = Address("Bob Durand", "bob", "example.net")
CAROL = Address("Carol Lee", "carol", "example.com")
NEWS = Address("Pimalaya News", "news", "lists.pimalaya.org")
ZOE = Address("Zoé Lefèvre", "zoe", "example.fr")


COUNTER = [0]


def msg(frm, to, subject, date, body, cc=None, reply_to=None, msgid=None,
        in_reply_to=None, html=None, attachment=None, extra=None):
    # Message-IDs and boundaries are fixed, so that two seeds store the
    # same bytes (parity runs compare the server state across seeds).
    COUNTER[0] += 1
    n = COUNTER[0]
    m = EmailMessage()
    m["From"] = frm
    m["To"] = to
    if cc:
        m["Cc"] = cc
    if reply_to:
        m["Reply-To"] = reply_to
    m["Subject"] = subject
    m["Date"] = date
    m["Message-ID"] = msgid or "<seed-%02d@seed.pimalaya.test>" % n
    if in_reply_to:
        m["In-Reply-To"] = in_reply_to
        m["References"] = in_reply_to
    for k, v in (extra or {}).items():
        m[k] = v
    m.set_content(body)
    if html:
        m.add_alternative(html, subtype="html")
    if attachment:
        name, ctype, data = attachment
        maintype, subtype = ctype.split("/")
        m.add_attachment(data, maintype=maintype, subtype=subtype,
                         filename=name)
    if m.is_multipart():
        m.set_boundary("seed-boundary-%02d" % n)
    return m


THREAD_ID = "<thread-root@seed.pimalaya.test>"

PDF = (b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n"
       b"2 0 obj<</Type/Pages/Kids[]/Count 0>>endobj\ntrailer<</Root 1 0 R>>\n"
       b"%%EOF\n")

# (mailbox role or name, flags, message)
MESSAGES = [
    ("INBOX", r"(\Seen)", msg(
        ALICE, ME, "Welcome to the test account",
        "Mon, 06 Jan 2025 09:15:00 +0100",
        "Hello,\n\nThis is the first message of the seeded account.\n\nAlice\n")),
    ("INBOX", r"(\Seen \Answered)", msg(
        BOB, ME, "Project kickoff", "Tue, 04 Feb 2025 14:30:00 -0500",
        "Kickoff is on Thursday at 10.\n", msgid=THREAD_ID,
        cc=[ALICE])),
    ("INBOX", r"(\Seen)", msg(
        ALICE, ME, "Re: Project kickoff", "Wed, 05 Feb 2025 08:02:00 +0100",
        "Thursday works for me.\n", in_reply_to=THREAD_ID)),
    ("INBOX", r"(\Flagged)", msg(
        CAROL, ME, "Invoice 2025-031 attached",
        "Fri, 14 Mar 2025 16:45:00 +0000",
        "Please find the invoice attached.\n\nCarol\n",
        attachment=("invoice-2025-031.pdf", "application/pdf", PDF))),
    ("INBOX", r"()", msg(
        ZOE, ME, "Réunion du café ☕ demain à 9h",
        "Thu, 10 Apr 2025 18:20:00 +0200",
        "On se retrouve au café de la gare.\n\nZoé\n")),
    ("INBOX", r"(\Seen)", msg(
        NEWS, ME, "Pimalaya newsletter, May 2025",
        "Thu, 01 May 2025 07:00:00 +0000",
        "Plain text version of the newsletter.\n",
        html="<html><body><h1>Newsletter</h1><p>HTML version.</p>"
             "</body></html>\n",
        reply_to=Address("No Reply", "noreply", "lists.pimalaya.org"),
        extra={"List-Id": "<news.lists.pimalaya.org>"})),
    ("INBOX", r"(\Seen $Important)", msg(
        BOB, [ME, CAROL], "Quarterly numbers",
        "Mon, 30 Jun 2025 11:11:11 -0700",
        "Numbers are in the shared folder.\n")),
    ("INBOX", r"()", msg(
        CAROL, ME, "Lunch on Friday?", "Wed, 13 Aug 2025 12:00:00 +0900",
        "Sushi or ramen?\n")),
    ("INBOX", r"(\Seen)", msg(
        ALICE, ME, "Holiday schedule", "Mon, 01 Sep 2025 10:00:00 +0100",
        "Office closed on the 25th.\n")),
    ("INBOX", r"(\Flagged \Seen)", msg(
        BOB, ME, "Server maintenance window",
        "Sat, 18 Oct 2025 22:30:00 +0000",
        "Maintenance from 23:00 to 01:00 UTC.\n")),
    ("INBOX", r"()", msg(
        ALICE, ME, "A message with a very long subject line that goes on "
        "and on to test truncation in envelope listings",
        "Tue, 25 Nov 2025 09:45:00 +0100",
        "Short body, long subject.\n")),
    ("INBOX", r"()", msg(
        CAROL, ME, "Latest unread message", "Mon, 01 Dec 2025 08:00:00 +0100",
        "This should be the newest message in INBOX.\n")),
    ("\\Sent", r"(\Seen)", msg(
        ME, BOB, "Re: Project kickoff", "Wed, 05 Feb 2025 09:00:00 +0100",
        "See you there.\n", in_reply_to=THREAD_ID)),
    ("\\Sent", r"(\Seen)", msg(
        ME, CAROL, "Re: Lunch on Friday?", "Wed, 13 Aug 2025 12:30:00 +0200",
        "Ramen.\n")),
    ("\\Drafts", r"(\Draft)", msg(
        ME, ALICE, "Draft: notes for the next meeting",
        "Thu, 04 Dec 2025 17:00:00 +0100",
        "- budget\n- timeline\n")),
    ("\\Trash", r"(\Seen \Deleted)", msg(
        NEWS, ME, "Old promotion", "Sun, 01 Jun 2025 06:00:00 +0000",
        "Expired offer.\n")),
    ("Archive", r"(\Seen)", msg(
        ALICE, ME, "Archived: 2024 retrospective",
        "Fri, 20 Dec 2024 15:00:00 +0100",
        "Thanks everyone for 2024.\n")),
    ("Archive", r"(\Seen)", msg(
        BOB, ME, "Archived: contract signed", "Mon, 13 Jan 2025 10:30:00 +0000",
        "Signed copy on file.\n")),
    ("Archive/2024", r"(\Seen)", msg(
        CAROL, ME, "Archived in a nested mailbox",
        "Tue, 05 Mar 2024 08:00:00 +0000",
        "This one lives in Archive/2024.\n")),
]


def main():
    host, port, user, password = sys.argv[1:5]
    force = "--force" in sys.argv[5:]

    imap = imaplib.IMAP4(host, int(port))
    imap.login(user, password)

    typ, data = imap.select("INBOX", readonly=True)
    count = int(data[0])
    imap.unselect() if hasattr(imap, "unselect") else imap.close()
    if count and not force:
        print(f"INBOX already holds {count} messages, not seeding "
              "(use --force)")
        imap.logout()
        return

    roles = {}
    typ, lines = imap.list()
    for line in lines:
        found = re.match(r'\((.*?)\) "(.)" "?([^"]*)"?$', line.decode())
        for flag in found.group(1).split():
            roles[flag] = found.group(3)

    if "\\Archive" not in roles:
        typ, data = imap._simple_command("CREATE", "Archive",
                                         "(USE (\\Archive))")
        print(f"CREATE Archive (USE (\\Archive)): {typ}")
    typ, _ = imap.create("Archive/2024")
    print(f"CREATE Archive/2024: {typ}")

    for target, flags, m in MESSAGES:
        mailbox = roles[target] if target.startswith("\\") else target
        date = parsedate_to_datetime(m["Date"])
        typ, data = imap.append(mailbox, flags, date, m.as_bytes())
        print(f"APPEND {mailbox!r} {flags} {m['Subject'][:40]!r}: {typ}")
        if typ != "OK":
            sys.exit(1)

    imap.logout()


if __name__ == "__main__":
    main()
