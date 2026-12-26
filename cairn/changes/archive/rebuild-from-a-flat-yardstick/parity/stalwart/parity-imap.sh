#!/bin/sh
# Compares Himalaya v3 and the io-pim binary on the local Stalwart over IMAP
# and SMTP (accounts of config-imap.toml): every case of parity-stalwart.py,
# stdout, stderr, exit status, downloads and the server state afterwards.
# Arguments are case filters. Outputs land in
# /tmp/claude-1000/s/000664943403/scratchpad/stalwart-parity/out.
# Usage: parity-imap.sh [FILTER...]
DIR="$(cd "$(dirname "$0")" && pwd)"
export DOCKER_HOST="${DOCKER_HOST:-unix:///run/user/1000/docker.sock}"
export PYTHONDONTWRITEBYTECODE=1
mkdir -p /tmp/claude-1000/s/000664943403/scratchpad/stalwart-parity
cd /tmp/claude-1000/s/000664943403/scratchpad/stalwart-parity || exit 1
args=""
for a in "$@"; do args="$args '$a'"; done
exec nix-shell -p python3 --run "python3 -I '$DIR/parity-stalwart.py' imap $args"
