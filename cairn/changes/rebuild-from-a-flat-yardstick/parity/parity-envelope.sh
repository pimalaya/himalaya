#!/bin/sh
# Compares, per case, what Himalaya v3 (7f046588) and the io-pim binary
# print (stdout, stderr, exit status) for envelope list on the same
# configuration and stores. Both run through a file named himalaya, so
# that clap's usage lines name the same binary.
# Usage: parity-envelope.sh [ref]  (ref: print the reference alone)
S=/tmp/claude-1000/s/000664943403/scratchpad/step5a
H=/tmp/claude-1000/s/000664943403/scratchpad/parity/v3/himalaya
F=/tmp/claude-1000/s/000664943403/scratchpad/parity/new/himalaya
cd "$S" || exit 1
sh store.sh

run() {
  "$1" -c config.toml $2 >out.$3 2>err.$3
  echo "exit $?" >>out.$3
}

for args in \
  "envelope list" \
  "envelope list --json" \
  "-a local envelope list" \
  "-a local envelope list --json" \
  "envelope list --has-attachment" \
  "envelope list -s 3" \
  "envelope list -s 3 --json" \
  "envelope list -s 3 -p 2" \
  "envelope list -s 3 -p 2 --json" \
  "envelope list -s 3 -p 4" \
  "envelope list -s 3 -p 5 --json" \
  "envelope list -s 3 --page-token 3" \
  "envelope list --page-token 0" \
  "envelope list --page-token x --json" \
  "envelope list -s 0" \
  "envelope list -s 0 -p 2 --json" \
  "envelope list -p 0" \
  "envelope list -p 2 --page-token 2" \
  "-a fmt envelope list" \
  "-a fmt envelope list -p 3" \
  "-a fmt envelope list -s 20" \
  "envelope list -m Sent" \
  "envelope list -m Sent --recipient" \
  "envelope list -m Sent -r --json" \
  "envelope list -m sent -r --json" \
  "envelope list -m Edge --json" \
  "envelope list -m Edge" \
  "envelope list -m Empty" \
  "envelope list -m Empty --json" \
  "envelope list -m ./Empty/" \
  "envelope list -m INBOX -s 2" \
  "envelope list -m Nope" \
  "envelope list -m Nope --json" \
  "envelope list -m DRAFTS" \
  "-a aliased envelope list" \
  "-a aliased envelope list -m WORK" \
  "-a aliased envelope list -m Sent -r" \
  "-a pp envelope list" \
  "-a pp envelope list -m Sent" \
  "-a pp envelope list -m .Sent --json" \
  "-a keywords envelope list --json" \
  "-a many envelope list" \
  "-a many envelope list -p 3 --json" \
  "-a many envelope list -s 100" \
  "-a missing envelope list" \
  "-a missing envelope list --json" \
  "-a unix envelope list" \
  "-a unix envelope list --json" \
  "-a unix envelope list --page-token x" \
  "-a refused envelope list -m Sent" \
  "-a refused envelope list -m sent --json" \
  "-a secret envelope list" \
  "-a secret envelope list --page-token x" \
  "-a nope envelope list --json"
do
  run "$H" "$args" ref
  if [ "$1" = ref ]; then
    echo "== $args"; cat out.ref err.ref; continue
  fi
  run "$F" "$args" flat
  if cmp -s out.ref out.flat && cmp -s err.ref err.flat; then
    echo "identical: $args ($(tail -n 1 out.ref))"
  else
    echo "DIFFERENT: $args"
    diff out.ref out.flat
    diff err.ref err.flat
  fi
done

chmod -R u+rwx mail
rm -f out.ref out.flat err.ref err.flat
