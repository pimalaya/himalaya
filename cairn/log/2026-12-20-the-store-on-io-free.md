---
cairn: log
change: the-store-on-io-free
landed: 2026-12-20
---

# The search hit and the pimdir backend in the libraries

Himalaya gives two pieces of its glue to the libraries, planned in io-pimdir's cairn/changes/the-store-on-io-free (night.md, journal.md) and io-pim's cairn/changes/search-evaluated-in-the-binding.

- 2f665f32 "refactor: evaluate the search hit in the binding": the `search` module of src/app.rs, the query set on the `App` before the run and `SearchEmailsQuery::matches` are gone; Maildir and mbox evaluate the lowered filter in their coroutines with io-pimdir's `pim_search_hit`, and so does the pimdir backend. The lowering gives each day its span in the local zone (`PimSearchDay`), which the local backends compare, so their days stay v3's; `SearchEmailsQuery` keeps no clock nor zone.
- 76322348 "refactor: run pimdir through io-pim-backends": the backend enum is io-pim-backends' `Backend` (feature `pimdir` turning on `io-pim-backends/pimdir`); `HimalayaBackend`, `pim_backend!`, its aliases and src/pimdir/pim.rs are gone, the store operations living in io-pimdir's `client::pim`. src/pimdir/backend.rs keeps what only the raw `pimdir` commands print (queue rows, refused and parked actions, status), over the endpoint's `PimdirPimSession` reached through `PimEndpoint::session_mut()`; src/error.rs words io-pimdir's errors that name a Himalaya command. The unified email submission, mailbox, envelope and flag glue for pimdir went with it.

Gates of 2026-12-20 against v3 (7f046588, release builds), after each commit:
- Parity local: 1450 of 1456, the six malformed encoded-word cases accepted on 2026-12-15.
- Parity HTTP: 328 of 332, the four secret command run counts waiting on the owner.
- Parity Stalwart: JMAP 575 of 575; IMAP 686 then 688 of 697 at first pass, every difference a Stalwart SMTP greeting refused, each identical when rerun 3 s apart.
- The tests and the 18 clippy sets.

Known differences from v3, both seen only with logging on:
- The info log after a send queued on pimdir no longer names `himalaya pimdir queue list`.
- The store's logs come from the io-pimdir target instead of Himalaya's.

Suspected v3 bug, kept as migrated (reproduced, not fixed): the pimdir search pushdown, now io-pimdir's `PimdirPushdown`, bounds the walk by a day's calendar date as UTC day keys, so `date:D` in a zone ahead of UTC can skip the messages of D sent before midnight UTC.

Capabilities moved:
- [backends](../spec/backends.md): overview with pimdir's binding in io-pimdir and the raw `pimdir` commands on its session; "An account's blocks become ordered backends" names io-pim-backends' `Backend`.
- [commands](../spec/commands.md): "Unified commands over a resolved transport" and "Capability registry" name `Backend` and io-pimdir's `client::pim`.
- [packaging](../spec/packaging.md): "Himalaya declares one io-free catalogue" without the search module.
- [search](../spec/search.md): the overview and the translation requirement name `pim_search_hit`; "Dates are read against one clock in the local zone" gives a day its span.

Left open: the push, the git pins of io-pim, io-pimdir, io-pim-backends and the bindings (patched by path), and the merge of coroutine-v2 into master, all the owner's.
