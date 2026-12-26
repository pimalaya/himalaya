#!/bin/sh
# Builds the pimdir seeder of the local parity cases in the scratchpad,
# offline, with Himalaya's toolchain and lock file (io-pimdir 1.0.0 from
# crates.io, as both binaries use it).
H=/home/soywod/code/pimalaya/himalaya
D=$H/cairn/changes/archive/rebuild-from-a-flat-yardstick/parity
B=/tmp/claude-1000/s/000664943403/scratchpad/parity/seed
mkdir -p "$B"
cp "$D/seed-pimdir.toml" "$B/Cargo.toml"
cp "$D/seed-pimdir.rs" "$B/seed-pimdir.rs"
cp "$H/Cargo.lock" "$B/Cargo.lock"
cd "$H" || exit 1
CARGO_INCREMENTAL=0 nix develop --command \
  cargo build --offline --manifest-path "$B/Cargo.toml" --target-dir "$B/target"
