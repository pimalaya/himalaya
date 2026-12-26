---
cairn: delta
change: the-review-of-2026-12-20
---

## ADDED Requirements

## MODIFIED Requirements

### Requirement: account check covers every declared backend
`account check` SHALL print pimalaya-cli's `account::AccountCheckEvent` as soon as it checked each backend, `{"event": "backend-checked", account, backend, ok, code, error, tls}`, its text `Checking <backend>… OK` or `… FAIL (<why>)`, the last one followed by a blank line; the result keeps its JSON, and its text is pimalaya-cli's count, `<answered>/<total> backends of <account> answered`, then each failed backend and why. The rest of the requirement is unchanged.

### Requirement: account capability
The row SHALL name `backends`, the list of backends the capability runs on in order (`submit.copy` over SMTP naming the sender then the backend filing the copy), empty when none serves it, in place of `backend`. The rest of the requirement is unchanged.

## REMOVED Requirements
