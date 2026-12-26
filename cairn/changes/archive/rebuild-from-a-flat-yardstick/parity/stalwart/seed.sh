#!/usr/bin/env bash
# Seeds the test account started by start.sh with 19 messages over IMAP
# APPEND (python3 imaplib from nixpkgs). Pass --force to append again on a
# non-empty INBOX.

set -eu

DIR="$(cd "$(dirname "$0")" && pwd)"

nix-shell -p python3 --run \
    "python3 -I '$DIR/seed.py' 127.0.0.1 21143 test@pimalaya.org 'P!malaya-test-2026' $*"
