---
cairn: change
id: tls-default-aws-post-quantum
status: active
created: 2026-11-30
---

# Default to aws-lc-rs with post-quantum key exchange

## Why

Aliyun Mail (the enterprise fronts — `imap.mxhichina.com`, the one every Aliyun-hosted domain reaches, and `imap.qiye.aliyun.com`, the platform's default, both resolving to the same four 59.82.x addresses) drops the TLS handshake before the IMAP greeting unless the ClientHello offers `X25519MLKEM768` as its key share. Both himalaya 2.2.1 and 3.0.0 fail it with `unexpected end of file`, before a single IMAP byte travels. Bisecting the group list with `openssl s_client` pins it down (all four front IPs agree):

| key exchange groups offered | handshake |
|---|---|
| default (system list, PQ first) | OK |
| X25519MLKEM768:X25519 | OK |
| X25519MLKEM768 alone | dropped |
| X25519, prime256v1, any classic-only list | dropped |
| TLS 1.2 only | dropped |

The official binaries cannot reach such a server under any configuration:

- ring has no MLKEM at all, and has not released since 0.17.14 (2025-03): there is no dependency bump to wait for.
- rustls-aws builds could, but rustls 0.23.46 orders its default aws-lc-rs groups `[X25519, SECP256R1, SECP384R1, X25519MLKEM768]` without the `prefer-post-quantum` feature, so the offered key share stays classic X25519 and the handshake dies the same way. rustls itself puts `prefer-post-quantum` in its own default features; pimalaya-stream opts out of rustls's defaults and re-adds `logging,std,tls12`, which drops it.

Verified locally on v3.0.0: a `+rustls-aws` build without the feature still fails (`unexpected end of file`); the same build with `prefer-post-quantum` unified in connects (SASL LOGIN, envelope listing, report at cairn/spec/testing/imap-smtp-aliyun.md). 163 Mail (Coremail) connects either way.

Scope, spot-checked 2026-11-30: the personal front `imap.aliyun.com` (a different 59.82.x address) accepted a classic-only hello, but keeps the family's SASL quirk — every `AUTHENTICATE` form is `BAD` — so a stock binary fails there too, at the credential step instead of the handshake.

## What

- Swap the default TLS feature from `rustls-ring` to `rustls-aws`. The release build follows the manifest defaults (pimalaya/nix reads them), so the shipped binaries carry aws-lc-rs — rustls's own default provider and a strict superset of ring's algorithms.
- Forward `rustls/prefer-post-quantum` from the `rustls-aws` feature, through an optional carrier dependency in the manifest (cargo feature unification) until pimalaya-stream forwards the feature itself; drop the carrier then.
- package.nix gains CMake when `rustls-aws` is among the build features, aws-lc-sys building its C library through it.
- CI's feature matrix gains a `--no-default-features --features rustls-aws` set; the bare set now exercises the new default.
- `rustls-ring` stays a build-time choice; `tls.rustls.crypto = "ring"` needs a build that carries it, as `aws` does today.

Risks worth a maintainer's eye: the release cross builds (six musl/mingw targets) were not exercised here, and aws-lc-sys cross-builds through CMake, which wants a per-target check. A server rejecting a PQ-first hello would regress, and a user hitting one picks a `rustls-ring` or `native-tls` build; the live providers tested (163, Aliyun) are unaffected, and rustls, Chrome and OpenSSL 3.5+ already send PQ-first by default.

The default binary's crypto backend changes, but no configuration moves: a minor, after v3.
