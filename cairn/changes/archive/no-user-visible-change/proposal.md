---
cairn: change
id: no-user-visible-change
status: landed
created: 2026-12-09
---

# No user-visible change

## Why

The owner ruled on 2026-12-09 that the app catalogue (cairn/log/2026-12-09-the-app-catalogue.md) is internal machinery: nothing a user sees may change. The core followed (io-free 84df986, io-free-hosts fe5300a, pimalaya-config 1db01d3): the environment's proxy is read as before for every connection, and an `App` owns its `NetView` through an `Arc`, so no application leaks it.

Himalaya's port left three differences and does not build on the new core:

- the CHANGELOG and the config spec announce the environment's proxy order that changed (**BREAKING**), which the core restored;
- with an IMAP store and an `smtp` block, the `smtp` proxy's password command runs when the IMAP client is built, where it ran at the first send;
- a refused `proxy.url` reads `Invalid proxy url`, its cause among the sources, where the URL's own error was the message.

A Basic user-id holding a colon stays refused (RFC 7617), ruled a bug fix.

## What

1. Follow the core: `App::open(NetView)` builds an `App<'static>` owning its view through an `Arc`, the clients lose their lifetime, the session's `NetViews` and every `Box::leak` go, and the configuration loads with `FsPath`s built by `fs_path_from_std`.
2. Restore the timing of the `smtp` proxy password: the IMAP client opens with its own profile alone, and a send filing its copy there adds the SMTP profile at the send, on a net module of Himalaya's own (src/app/late.rs) holding io-free-hosts' module beside a second one for the profiles added later, since io-free-hosts' module takes no profile once built.
3. Restore the message of a refused proxy URL: the URL's error is the error itself.
4. Drop the CHANGELOG entries and the spec text of the differences gone.
