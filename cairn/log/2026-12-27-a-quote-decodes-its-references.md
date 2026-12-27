---
cairn: log
change: a-quote-decodes-its-references
landed: 2026-12-27
---

# A quote decodes its character references

A reply to or a forward of an HTML-only message quoted `We&#8217;re` and `caf&eacute;` as written. mail-parser's `body_text` decoded every reference; the HTML-to-text step that replaced it with mime-rs (2026-11-02) knew seven.

src/unified/message/char_reference.rs decodes the numeric references and the names of HTML 4, in one pass.

Capabilities touched: commands.
