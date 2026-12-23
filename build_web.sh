#!/bin/sh
# Build the browser client (wasm32) and stage it for embedding in the server.
# Usage: ./build_web.sh && cargo build --release --bin monopoly3d-server
set -e
cd "$(dirname "$0")"
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$HOME/.local/bin:$PATH"
cargo build --release --target wasm32-unknown-unknown --manifest-path webclient/Cargo.toml
wasm-bindgen --target web --out-dir src/www/gen \
    webclient/target/wasm32-unknown-unknown/release/monopoly3d_web.wasm
# rename to the filenames the server embeds and the page imports
mv src/www/gen/monopoly3d_web.js      src/www/gen/web.js
mv src/www/gen/monopoly3d_web_bg.wasm src/www/gen/web_bg.wasm
# shrink when wasm-opt (binaryen) is available; skip quietly when not
if command -v wasm-opt > /dev/null 2>&1; then
    wasm-opt -Oz -o src/www/gen/web_bg.wasm src/www/gen/web_bg.wasm
fi
rm -f src/www/gen/monopoly3d_web.d.ts src/www/gen/monopoly3d_web_bg.wasm.d.ts
ls -la src/www/gen/
echo "staged - now rebuild the server to embed it:"
echo "  cargo build --release --bin monopoly3d-server"
