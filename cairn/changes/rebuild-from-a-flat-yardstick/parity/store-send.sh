#!/bin/sh
# Builds the Maildir stores of the step 5b parity cases afresh, empties the
# SMTP sink's directory and the secret command's run count.
S=/tmp/claude-1000/s/000664943403/scratchpad/step5b
M=$S/mail
rm -rf $M $S/sink $S/count
mkdir -p $S/sink
for d in md md/Sent md/Archive pp pp/.Sent nosent; do
  mkdir -p $M/$d/cur $M/$d/new $M/$d/tmp
done
