---
cairn: tasks
change: tls-default-aws-post-quantum
---

# Tasks

- [x] Cargo.toml: default `rustls-aws`, and the `rustls-aws` feature forwarding `rustls/prefer-post-quantum` through an optional carrier dependency.
- [x] package.nix: CMake in nativeBuildInputs when the build features carry `rustls-aws`.
- [x] CI: add the `--no-default-features --features rustls-aws` set to the feature matrix.
- [x] config.sample.toml, CONTRIBUTING.md, CHANGELOG.md: the default provider swap.
- [x] Live-check the default build against Aliyun Mail (needs the hybrid key share) and 163 Mail (needs nothing): report at cairn/spec/testing/imap-smtp-aliyun.md.
- [x] Build the feature sets locally: default, `rustls-aws` alone, `rustls-ring` alone; clippy and fmt over them.
- [ ] Cross builds (musl, mingw) against CMake/aws-lc-sys: needs the release pipeline.
- [ ] Fold into cairn/spec/packaging.md and cairn/spec/provider-quirks.md; log; land.
