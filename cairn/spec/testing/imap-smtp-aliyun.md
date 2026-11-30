---
cairn: spec
capability: testing
status: current
---

# IMAP + SMTP on Aliyun Mail: TLS and SASL report

Connection-level checks on the IMAP/SMTP backend against **Aliyun Mail**
(a domain hosted on the Aliyun enterprise mail platform; the front is
`imap.mxhichina.com` / `smtp.mxhichina.com`). Not the full
[provider test plan](provider-test-plan.md): account check and envelope
listing only, on a live account.

- himalaya: `v3.0.0 +imap +smtp +rustls-aws` (rev `24f28e0`), rustls's
  `prefer-post-quantum` unified into the build — the manifest change
  proposed in
  [tls-default-aws-post-quantum](../../changes/tls-default-aws-post-quantum/)
- account: `doopai`: IMAP `imaps://imap.mxhichina.com:993`, SMTP
  `smtps://smtp.mxhichina.com:465`, SASL LOGIN
- date: 2026-11-30
- server: the Aliyun enterprise front, the 59.82.x family; the stock
  `+rustls-ring` binaries (2.2.1, 3.0.0) cannot connect at all, see below

> ⚠️ **Three quirks confirmed.** The Aliyun front (1) drops a TLS 1.3
> handshake whose key share is a classic group — the ClientHello must
> offer `X25519MLKEM768` first, which a `prefer-post-quantum`
> rustls/aws-lc build does; (2) accepts only the bare LOGIN command,
> every `AUTHENTICATE` form answered `BAD` then `BYE`, so the account
> uses `imap.sasl.login`; and (3) locks the account out for tens of
> minutes after a run of failed logins, answering `NO LOGIN failed.` to
> correct credentials in that window — space the attempts when probing.

## Scope: it is not one hostname

The enterprise fronts are one server family: `imap.mxhichina.com` (the
front every Aliyun-hosted domain reaches) and `imap.qiye.aliyun.com`
(the platform's default enterprise front) resolve to the same four
addresses (59.82.13.252, 59.82.44.41, 59.82.8.66, 59.82.9.180 on
2026-11-30), and both drop the classic-only hello the same way.

| front | addresses (2026-11-30) | classic-only hello | `AUTHENTICATE` |
|---|---|---|---|
| `imap.mxhichina.com` (any Aliyun-hosted domain) | the four above | dropped | BAD |
| `imap.qiye.aliyun.com` (default enterprise) | the same four | dropped | BAD |
| `imap.aliyun.com` (personal) | 59.82.43.123 | accepted (spot check) | BAD |

The personal front keeps the family's SASL quirk without the TLS gate:
a stock binary fails it at the credential step instead of the
handshake. Every Aliyun front fails a stock binary, each in its own
layer.

## TLS key exchange bisect

`openssl s_client` against all four front IPs, the same answer each:

| groups offered | handshake |
|---|---|
| default (system list, PQ first) | OK |
| X25519MLKEM768:X25519 | OK |
| X25519MLKEM768 alone | dropped |
| X25519, prime256v1, any classic-only list | dropped |
| TLS 1.2 only | dropped |

ring has no MLKEM, so a `+rustls-ring` himalaya cannot reach the server
under any configuration: both 2.2.1 and 3.0.0 fail with
`unexpected end of file`, before the IMAP greeting. A `+rustls-aws`
build without `prefer-post-quantum` fails the same way (rustls offers
X25519 first); with it, the handshake completes.

## Configuration

```toml
[accounts.doopai]
imap.server = "imaps://imap.mxhichina.com:993"
imap.sasl.login.username = "user@doopai.com"
imap.sasl.login.password.raw = "***"

smtp.server = "smtps://smtp.mxhichina.com:465"
smtp.sasl.plain.username = "user@doopai.com"
smtp.sasl.plain.password.raw = "***"
```

## Results

- `account check`: imap OK (TLS), smtp OK (TLS)
- `envelope list -s 5`: lists the live inbox (21 unread at the time)
- No flag written, no message read beyond the envelope listing

## Regression

163 Mail (Coremail, `imaps://imap.163.com:993`), same build: `account
check` imap OK / smtp OK — a server that needs none of this accepts the
PQ-first hello too.
