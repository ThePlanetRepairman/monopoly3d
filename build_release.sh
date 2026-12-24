#!/bin/sh
# Anonymised release build: the public binaries must not carry the build
# machine's paths (Rust bakes panic-location strings from every crate and
# from the embedded wasm client). The remap prefixes rewrite them to
# neutral roots before anything is linked.
#
# Usage: ./build_release.sh            -> dist/ holds the two binaries
set -e
cd "$(dirname "$0")"
export RUSTFLAGS="--remap-path-prefix=/home/giel=/build \
--remap-path-prefix=/media/nvmedisk/AI_Downloads/.cargo=/cargo \
--remap-path-prefix=/media/nvmedisk/AI_Downloads/monopoly3d=/monopoly3d"
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$HOME/.local/bin:$PATH"

./build_web.sh                      # wasm client, staged into src/www/gen
cargo build --release               # native client + server (embeds the wasm)
mkdir -p dist
cp target/release/monopoly3d        dist/monopoly3d-x86_64-linux-"v0.7.2"
cp target/release/monopoly3d-server dist/monopoly3d-server-x86_64-linux-"v0.7.2"
chmod +x dist/*
echo "built dist/ - verify with:"
echo "  strings -n 4 dist/* | grep -iE 'gieI|nvmedisk|/home/|Titan'   # must be empty"
