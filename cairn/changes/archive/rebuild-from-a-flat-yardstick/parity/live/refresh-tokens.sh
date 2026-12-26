#!/usr/bin/env bash
# Writes fresh bearer tokens to google.token and graph.token in the
# directory given as first argument (mode 600), never beside this script.
# Prints nothing secret; exits non-zero on failure.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(cd "${1:?usage: refresh-tokens.sh <scratch dir>}" && pwd)
umask 077
nix-shell -p 'python3.withPackages(p: [p.google-auth p.requests])' \
  --run "python3 -I $here/mint-google.py $out/google.token" >/dev/null 2>&1
/home/soywod/code/pimalaya/ortie/target/debug/ortie token show \
  -a microsoft-graph >"$out/graph.token.new" 2>/dev/null
test -s "$out/google.token"
test -s "$out/graph.token.new"
tr -d '\n' <"$out/graph.token.new" >"$out/graph.token"
rm -f "$out/graph.token.new"
echo "tokens refreshed $(date -Is)"
