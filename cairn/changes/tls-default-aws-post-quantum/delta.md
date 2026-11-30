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
The Aliyun enterprise fronts — mxhichina.com, the front every Aliyun-hosted domain reaches, and qiye.aliyun.com, the platform's default, the same four 59.82.x addresses — drop a TLS 1.3 ClientHello whose key share is a classic group, before the IMAP greeting: a himalaya offering no post-quantum key share fails them with `unexpected end of file` on every configuration. The personal front `imap.aliyun.com`, a different address of the same family, keeps the SASL quirk below without the TLS gate (a classic-only hello was accepted in a 2026-11-30 spot check). The client SHALL offer `X25519MLKEM768` first to reach the enterprise fronts. The family's IMAP also accepts only the bare LOGIN command, as 163 Mail does (`imap.sasl.login`), and a run of failed logins locks the account out for tens of minutes, correct credentials answered with `NO LOGIN failed.` in that window.
