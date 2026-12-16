#!/bin/sh
# Compares, per case, what the himalaya binary and the flat example print
# (stdout, stderr, exit status) on the same configuration and store.
S=/tmp/claude-1000/s/000664943403/scratchpad/step4
H=/tmp/claude-1000/s/000664943403/scratchpad/himalaya-ref
F=/home/soywod/code/pimalaya/himalaya/target/debug/examples/flat
cd "$S" || exit 1
chmod 000 mail/locked/Locked

run() {
  "$1" -c config.toml $2 >out.$3 2>err.$3
  echo "exit $?" >>out.$3
}

for args in \
  "mailbox list" \
  "mailbox list --json" \
  "mailbox list --counts" \
  "mailbox list --counts --json" \
  "-a dotted mailbox list" \
  "-a dotted mailbox list --json" \
  "-a aliased mailbox list" \
  "-a aliased mailbox list --json" \
  "-a pp mailbox list" \
  "-a odd mailbox list" \
  "-a odd mailbox list --json" \
  "-a missing mailbox list" \
  "-a missing mailbox list --json" \
  "-a locked mailbox list" \
  "-a locked mailbox list --counts --json" \
  "-a unix mailbox list" \
  "-a unix mailbox list --json" \
  "-a scheme mailbox list" \
  "-a scheme mailbox list --json" \
  "-a refused mailbox list --counts" \
  "-a secret mailbox list" \
  "-a secret mailbox list --json" \
  "-a empty mailbox list" \
  "-a nope mailbox list --json"
do
  run "$H" "$args" ref
  run "$F" "$args" flat
  if cmp -s out.ref out.flat && cmp -s err.ref err.flat; then
    echo "identical: $args ($(tail -n 1 out.ref))"
  else
    echo "DIFFERENT: $args"
    diff out.ref out.flat
    diff err.ref err.flat
  fi
done

chmod 755 mail/locked/Locked
rm -f out.ref out.flat err.ref err.flat
