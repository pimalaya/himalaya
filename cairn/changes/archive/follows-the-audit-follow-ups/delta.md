---
cairn: delta
change: follows-the-audit-follow-ups
---

## ADDED Requirements

None.

## MODIFIED Requirements

### Requirement: Himalaya is an io-free host
Himalaya SHALL run every coroutine of the io-free libraries (io-imap, io-smtp, io-managesieve, io-jmap, io-gmail, io-msgraph, io-maildir, io-mbox, io-pim) on a host of its own implementing the library's client trait (`ImapClient`, `SmtpClient`, `ManagesieveClient`, `JmapClient`, `GmailClient`, `MsgraphClient`, `MaildirClient`, `MboxClient`) over pimalaya-stream's `NetHost`, `FsHost`, `ProcessHost`, `TimeHost` and `RandomHost` (the mbox host answering its locks with io-mbox's `MboxLockHost` besides), and send through io-pim's `pim_mail_send` on such a host. src/ SHALL use no std client of a family crate (`*ClientStd`); io-oauth's stays in the live suites alone.

## REMOVED Requirements

None.
