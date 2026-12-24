#!/bin/sh
# Anonymised release build: the public binaries must not carry the build
# machine's paths (Rust bakes panic-location strings from every crate and
# from the embedded wasm client). The remap prefixes rewrite them to
# neutral roots before anything is linked.
#
# The remap flags are machine-specific and live in build_release.local.sh,
# which is NOT committed (it contains your home path). On the build
# machine create it like this:
#
#   export RUSTFLAGS="--remap-path-prefix=/home/YOU=/build \
#     --remap-path-prefix=/media/YOURDISK/your-cargo=/cargo \
#     --remap-path-prefix=/media/YOURDISK/this-repo=/monopoly3d"
#
# Usage: ./build_release.sh            -> dist/ holds the two binaries
set -e
cd "$(dirname "$0")"
if [ -f build_release.local.sh ]; then
    . ./build_release.local.sh
else
    echo "WARNING: build_release.local.sh missing - generic remap only." >&2
    echo "Binaries may leak build paths; create the local file (see header)." >&2
    export RUSTFLAGS="--remap-path-prefix=$PWD=/build"
fi
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$HOME/.local/bin:$PATH"

# version straight from Cargo.toml - no more stale hardcoded tags
VER="v$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"

echo "building $VER ..."
./build_web.sh                      # wasm client, staged into src/www/gen
cargo build --release               # native client + server (embeds the wasm)
mkdir -p dist
# fresh build: drop old-version binaries so dist/ never piles up
rm -f dist/monopoly3d-x86_64-linux-v* dist/monopoly3d-server-x86_64-linux-v*
cp target/release/monopoly3d        dist/monopoly3d-x86_64-linux-"$VER"
cp target/release/monopoly3d-server dist/monopoly3d-server-x86_64-linux-"$VER"
chmod +x dist/*
echo "built dist/ - verify with:"
echo "  strings -n 4 dist/* | grep -iE '/home/|/media/|<your-username>'   # must be empty"
