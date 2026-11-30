---
cairn: delta
change: tls-default-aws-post-quantum
---

# Delta

## MODIFIED Requirements

### Requirement: TLS provider features
The TLS providers SHALL be cargo features forwarded to pimalaya-stream and every network backend: `rustls-aws` (default, forwarding rustls's `prefer-post-quantum` so the offered key share is `X25519MLKEM768`), `rustls-ring`, `native-tls`. The Nix derivation SHALL add CMake to its native build inputs when the build features carry `rustls-aws`, aws-lc-sys building its C library through it.

## ADDED Requirements

### Requirement: Aliyun requires a hybrid key share
The Aliyun Mail front (mxhichina.com, shared by every Aliyun-hosted domain) drops a TLS 1.3 ClientHello whose key share is a classic group, before the IMAP greeting: a himalaya offering no post-quantum key share fails it with `unexpected end of file` on every configuration. The client SHALL offer `X25519MLKEM768` first to reach it. Its IMAP also accepts only the bare LOGIN command, as 163 Mail does (`imap.sasl.login`), and a run of failed logins locks the account out for tens of minutes, correct credentials answered with `NO LOGIN failed.` in that window.
