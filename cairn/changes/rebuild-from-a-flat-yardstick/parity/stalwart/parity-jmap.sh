#!/bin/sh
# Compares, per case, what the himalaya binary built with
# rustls-ring,imap,smtp,maildir,jmap (ref) and the flat example (flat)
# print on the local Stalwart over JMAP (account st-jmap and friends, see
# config.toml): stdout, stderr and exit status, byte for byte. Both run
# through a link named himalaya, so that clap's usage lines name the same
# binary.
#
# Read cases run both binaries on the same seeded store. Send cases run
# each binary on a store reset and seeded afresh (stop.sh, start.sh,
# seed.sh), wait for the delivery, then add what the reference binary
# reads back (counts, Inbox, Sent Items, Drafts, Archive) to the case's
# output.
#
# One normalization: Stalwart answers Mailbox/get in an order that changes
# from one server process to the next (a reset restarts it), the reference
# prints it as is and the flat example sorts it (sortOrder, then name).
# Mailbox listings (the "sorted" cases and the counts read back after a
# send) are compared with their rows sorted, plus the JSON array sorted by
# id; the order each binary printed is shown on the case's line.
# Usage: parity.sh [read|send]  (default: both)
S=/tmp/claude-1000/s/000664943403/scratchpad/stalwart-jmap
W=/tmp/claude-1000/s/000664943403/scratchpad/stalwart
H=$S/ref/himalaya
F=$S/flat/himalaya
cd "$S" || exit 1

reset() {
  { "$W/stop.sh" && "$W/start.sh" && "$W/seed.sh"; } >reset.log 2>&1 || {
    echo "reset failed"; cat reset.log; exit 1
  }
}

observe() {
  for _ in $(seq 1 20); do
    "$H" -c config.toml envelope list -s 1 --json | grep -q '"total":12,' || break
    sleep 1
  done
  echo "-- after"
  "$H" -c config.toml mailbox list --counts | sort
  "$H" -c config.toml envelope list -s 3
  "$H" -c config.toml envelope list -m 'Sent Items' -r
  "$H" -c config.toml envelope list -m Drafts
  "$H" -c config.toml envelope list -m Archive
}

run() {
  eval "$1 -c config.toml $2" </dev/null >out.$3 2>err.$3
  echo "exit $?" >>out.$3
}

compare() {
  if cmp -s out.ref out.flat && cmp -s err.ref err.flat; then
    echo "identical: $1 ($(grep '^exit' out.ref))$2"
  else
    echo "DIFFERENT: $1"
    diff out.ref out.flat
    diff err.ref err.flat
  fi
}

read_case() {
  run "$H" "$1" ref
  run "$F" "$1" flat
  compare "$1"
}

order() {
  if head -c 1 out.$1 | grep -q '{'; then
    head -n 1 out.$1 | jq -j '[.mailboxes[].id] | join("")'
  else
    awk 'NR > 2 && $1 != "exit" { printf "%s", $1 }' out.$1
  fi
}

sorted_case() {
  run "$H" "$1" ref
  run "$F" "$1" flat
  orders=" order ref $(order ref), flat $(order flat)"
  for b in ref flat; do
    if head -c 1 out.$b | grep -q '{'; then
      { head -n 1 out.$b | jq -c '.mailboxes |= sort_by(.id)'; tail -n +2 out.$b; } >sorted.$b
    else
      sort out.$b >sorted.$b
    fi
    mv sorted.$b out.$b
  done
  compare "$1 [sorted]" "$orders"
}

send_case() {
  for b in ref flat; do
    reset
    case $b in ref) bin=$H ;; flat) bin=$F ;; esac
    run "$bin" "$1" $b
    observe >>out.$b
  done
  compare "$1"
}

if [ "${1:-read}" = read ]; then
  reset
  sorted_case "mailbox list"
  sorted_case "mailbox list --json"
  sorted_case "mailbox list --counts"
  sorted_case "mailbox list --counts --json"
  sorted_case "-a st-cmd mailbox list --counts"
  sorted_case "-a st-header mailbox list"
  read_case "envelope list"
  read_case "envelope list --json"
  read_case "envelope list -s 5 -p 1"
  read_case "envelope list -s 5 -p 2"
  read_case "envelope list -s 5 -p 3"
  read_case "envelope list -s 5 -p 4"
  read_case "envelope list -s 5 --json"
  read_case "envelope list -s 5 -p 3 --json"
  read_case "envelope list -s 5 -p 4 --json"
  read_case "envelope list -s 0"
  read_case "envelope list -s 5 --page-token 2"
  read_case "envelope list -s 5 --page-token 3 --json"
  read_case "envelope list --page-token bogus"
  read_case "envelope list -m INBOX"
  read_case "envelope list -m Inbox"
  read_case "envelope list -m 'Sent Items'"
  read_case "envelope list -m Drafts"
  read_case "envelope list -m 'Deleted Items'"
  read_case "envelope list -m Archive"
  read_case "envelope list -m 2024"
  read_case "envelope list -m 2024 --json"
  read_case "envelope list -m 'Junk Mail'"
  read_case "envelope list -m 'Junk Mail' --json"
  read_case "envelope list -m a"
  read_case "envelope list -m i"
  read_case "envelope list -m inbox"
  read_case "envelope list -m sent"
  read_case "envelope list -m trash"
  read_case "envelope list -m archive"
  read_case "envelope list -m drafts"
  read_case "envelope list -m junk"
  read_case "envelope list -m sent --json"
  read_case "envelope list -r"
  read_case "envelope list -m sent -r"
  read_case "envelope list --has-attachment"
  read_case "envelope list --has-attachment --json"
  read_case "envelope list -m Nope"
  read_case "envelope list -m Nope --json"
  read_case "envelope list -m Archive/2024"
  read_case "envelope list -m 'sent items'"
  read_case "envelope list -m sent -s 1 -p 2 --json"
  read_case "envelope list -m 'Sent Items' -r --json"
  read_case "-a st-cmd envelope list -s 2"
  read_case "-a st-header envelope list -s 2 --json"
  read_case "-a st-bad mailbox list"
  read_case "-a st-bad mailbox list --json"
  read_case "-a st-bad envelope list"
  read_case "-a st-bearer mailbox list --json"
  read_case "-a down mailbox list"
  read_case "-a down envelope list --json"
  read_case "-a down message send msgs/local.eml"
  read_case "-a scheme mailbox list"
  read_case "-a scheme message send --json msgs/local.eml"
  read_case "-a failing mailbox list"
  read_case "-a failing envelope list --json"
  read_case "-a failing message send msgs/local.eml"
fi

if [ "${1:-send}" = send ]; then
  send_case "message send msgs/local.eml"
  send_case "message send --json msgs/local.eml"
  send_case "-a st-copy message send msgs/local.eml"
  send_case "-a st-copy message send --json msgs/local.eml"
  send_case "message send --save Archive msgs/local.eml"
  send_case "message send --save Archive --json msgs/local.eml"
  send_case "message send --save sent msgs/local.eml"
  send_case "-a st-copy message send --no-save msgs/local.eml"
  send_case "message send --save Nope msgs/local.eml"
  send_case "message send --save Nope --json msgs/local.eml"
  send_case "message send msgs/refused.eml"
  send_case "message send msgs/norcpt.eml"
  send_case "message send --json msgs/invalid.eml"
  send_case "message send msgs/foreign.eml"
  send_case "-a st-copy message send msgs/half.eml"
  send_case "-a st-bad message send msgs/local.eml"
  reset
fi

rm -f out.ref out.flat err.ref err.flat
