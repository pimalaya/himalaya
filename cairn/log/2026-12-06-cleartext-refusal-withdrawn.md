---
cairn: log
change: pre-merge-review
landed: 2026-12-06
---

# Cleartext refusal withdrawn

The owner withdrew, the same day it landed, the refusal pre-merge-review added to IMAP and SMTP: a user who writes `imap://` or `smtp://` without STARTTLS chose cleartext, and Himalaya does what the configuration says, as on master. io-imap and io-smtp dropped their `CleartextAuth` refusal and `allow_cleartext_auth` option the same day; ManageSieve keeps its own refusal, which follows RFC 5804 section 5, and `sieve.allow-cleartext-auth`.

Removed: the `imap.allow-cleartext-auth` and `smtp.allow-cleartext-auth` keys (src/config/imap.rs, src/config/smtp.rs, config.sample.toml), their wiring in src/imap/client.rs, src/smtp/client.rs, src/pim.rs and src/account/check.rs, the tests `imap::client::tests::a_password_goes_in_cleartext_only_when_allowed`, `smtp::client::tests::a_password_goes_in_cleartext_only_when_allowed`, `unified::client::tests::a_send_takes_a_password_in_cleartext_only_when_allowed` and tests/account.rs `an_account_check_sends_a_password_in_cleartext_only_when_allowed`, and the opt-in of `unified::client::tests::a_send_reuses_the_credential_the_storage_resolved`. Neither key reached a release, so a 3.0.0 configuration needs no change.

The CHANGELOG `[Unreleased]` section, for a 3.1.0, carries no **BREAKING** mark: the cleartext entries are gone, the MSRV raise stays under Changed, and the `https://` proxy refusal, the failure on an invalid proxy variable and the refused proxy credentials move under Security, worded as fixes.

Capabilities moved: [config](../spec/config.md): *Multi-account schema* refuses a credential over cleartext on ManageSieve only, `sieve.allow-cleartext-auth` opting in.
