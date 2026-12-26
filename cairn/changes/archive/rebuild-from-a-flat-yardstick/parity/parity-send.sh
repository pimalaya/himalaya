#!/bin/sh
# Compares, per case, what Himalaya v3 (7f046588) and the io-pim binary
# do for message send on the same configuration and stores: stdout,
# stderr, exit status, what
# the SMTP sink received (envelope then message), every file of the
# Maildir stores after the run, and how often the secret command ran.
# Each binary runs on stores built afresh. The Maildir unique names
# (time, counter, pid, host) are the one value normalized: they differ per
# run. Both run through a link named himalaya, so that clap's usage lines
# name the same binary. Needs the sink: sink.py on 127.0.0.1:25871.
# Usage: parity.sh [ref]  (ref: print the reference alone)
S=/tmp/claude-1000/s/000664943403/scratchpad/step5b
H=/tmp/claude-1000/s/000664943403/scratchpad/parity/v3/himalaya
F=/tmp/claude-1000/s/000664943403/scratchpad/parity/new/himalaya
cd "$S" || exit 1

run() {
  sh store.sh
  eval "$1 -c config.toml $2" <"$3" >out.$4 2>err.$4
  echo "exit $?" >>out.$4
  {
    echo "-- sink"
    for f in $(ls sink | sort -n); do cat "sink/$f"; done
    echo "-- store"
    find mail -type f | sort | while read -r f; do echo "$f"; cat "$f"; done
    echo "-- count"
    cat count 2>/dev/null
  } >>out.$4
  sed 's/[0-9]\{10\}\.#[0-9a-f]*M[0-9]*P[0-9]*\.[A-Za-z0-9_-]*/UNIQUE/g' out.$4 >norm.$4
  mv norm.$4 out.$4
}

check() {
  run "$H" "$1" "${2:-/dev/null}" ref
  if [ "$MODE" = ref ]; then
    echo "== $1"; cat out.ref err.ref; return
  fi
  run "$F" "$1" "${2:-/dev/null}" flat
  if cmp -s out.ref out.flat && cmp -s err.ref err.flat; then
    echo "identical: $1 ($(grep '^exit' out.ref))"
  else
    echo "DIFFERENT: $1"
    diff out.ref out.flat
    diff err.ref err.flat
  fi
}

MODE=$1
check "message send msgs/m1.eml"
check "message send --json msgs/m1.eml"
check "-a aliased message send msgs/m1.eml"
check "-a aliased message send --json msgs/m1.eml"
check "-a named message send msgs/m1.eml"
check "-a pp message send msgs/m8.eml"
check "-a nocopy message send msgs/m1.eml"
check "-a nocopy message send --json msgs/m1.eml"
check "-a off message send msgs/m1.eml"
check "message send --no-save msgs/m1.eml"
check "message send --save Archive msgs/m1.eml"
check "message send --save Nope msgs/m1.eml"
check "message send --save Nope --json msgs/m1.eml"
check "message send --save inbox msgs/m8.eml"
check "-a nosent message send msgs/m1.eml"
check "-a missing message send msgs/m1.eml"
check "-a missing message send --json msgs/m1.eml"
check "-a nosmtp message send msgs/m1.eml"
check "-a nosmtp message send --no-save --json msgs/m1.eml"
check "-a smtponly message send msgs/m1.eml"
check "-a smtponly message send --save Sent msgs/m1.eml"
check "-a smtponlycopy message send --json msgs/m1.eml"
check "-a smtponly mailbox list"
check "-a smtponly envelope list --json"
check "-a auth message send msgs/m1.eml"
check "-a wrong message send msgs/m1.eml"
check "-a wrong message send --json msgs/m1.eml"
check "-a unix message send msgs/m1.eml"
check "-a unix message send --json msgs/m1.eml"
check "-a refusedport message send msgs/m1.eml"
check "-a badscheme message send msgs/m1.eml"
check "-a secret message send msgs/m1.eml"
check "-a secret message send --json msgs/m1.eml"
check "-a imapunix message send msgs/m1.eml"
check "-a imapunix message send --no-save msgs/m1.eml"
check "-a empty message send msgs/m1.eml"
check "message send 'From: a@x.org\nTo: b@x.org\n\nhi'"
check "message send From: a@x.org\\\\nBcc: hidden@x.org\\\\n\\\\nhi"
check "message send 'From: a@x.org\nTo: refused@x.org, b@x.org\n\nhi'"
check "message send --json 'From: a@x.org\nTo: refused@x.org\n\nhi'"
check "message send --json 'From: a@x.org\nTo: ctrl@x.org\n\nhi'"
check "message send 'From: a@x.org\nTo: ctrl@x.org\n\nhi'"
check "message send --json 'From: a@x.org\nTo: bidi@x.org\n\nhi'"
check "message send 'From: a@x.org\nTo: bidi@x.org\n\nhi'"
check "message send 'From: a@x.org\nTo: closing@x.org\n\nhi'"
check "message send 'From: a@x.org\nTo: b@x.org\nX-Refuse: data\n\nhi'"
check "message send --json 'From: a@x.org\nTo: b@x.org\nX-Refuse: data\n\nhi'"
check "message send 'To: b@x.org\n\nhi'"
check "message send 'From: a@x.org\n\nhi'"
check "message send --json 'From: a@x.org\nSubject: x\n\nhi'"
check "message send 'From: alice\nTo: b@x.org\n\nhi'"
check "message send 'From: a@x.org\nTo: \"b c\"@x.org\n\nhi'"
check "message send msgs/bel.eml"
check "message send ' '"
check "message send /nonexistent.eml"
check "message send msgs/blank.eml"
check "message send" msgs/piped.eml
check "message send --json"
check "message send --save X --no-save msgs/m1.eml"

rm -f out.ref out.flat err.ref err.flat
