---
cairn: log
change: the-memo-forgotten-on-failure
landed: 2026-12-20
---

# The secrets forgotten after a failed command

The owner ruled on 2026-12-20 that keeping a command secret after a failed command is a bug. Any failed command now clears the session's memo (src/cli.rs `Command::execute`, and the unified runner in src/unified/run.rs), unified and raw alike, so the next command runs the secret commands again, as v3 did.

- Spec: config.md "A credential command is spawned once per account" replaces "once per backend": the memo shared since d4f34138 was not folded then, and the failure rule is added with a REPL scenario.
- Gate: the four HTTP parity cases left by the memo (`gm repl`, `gr repl`, `gm-cmd repl vacation`, `both repl`) are identical again.
