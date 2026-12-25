// build.rs - guarantees the browser-client artefacts exist so the server's
// include_bytes! always compiles. The real artefacts are COMMITTED
// (src/www/gen/monopoly3d_web.js + _bg.wasm, built by ./build_web.sh), so a
// fresh clone builds with plain `cargo build --release` and no extra tools.
// If they are ever missing (tarball, manual delete), harmless stubs are
// written so the server still compiles - the served page then shows
// "not built - run ./build_web.sh".
use std::path::{Path, PathBuf};

fn main() {
    let dir = PathBuf::from("src/www/gen");
    std::fs::create_dir_all(&dir).expect("cannot create src/www/gen");
    // a valid but empty wasm module (magic + version)
    let wasm_stub: [u8; 8] = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    let js_stub = "// placeholder - run ./build_web.sh to build the real browser client\n\
                   export default function init() { throw new Error('browser client not built'); }\n";
    let js = dir.join("monopoly3d_web.js");
    let wasm = dir.join("monopoly3d_web_bg.wasm");
    if write_if_missing(&js, js_stub.as_bytes()) {
        println!(
            "cargo:warning=browser client not built - placeholders written; \
             run ./build_web.sh for the real client"
        );
    }
    if write_if_missing(&wasm, &wasm_stub) {
        println!(
            "cargo:warning=browser client wasm missing - placeholders written; \
             run ./build_web.sh for the real client"
        );
    }
    // rebuild the server whenever the staged client or the page changes
    // (include_bytes!/include_str! do not track these files on their own)
    println!("cargo:rerun-if-changed=src/www/gen/monopoly3d_web.js");
    println!("cargo:rerun-if-changed=src/www/gen/monopoly3d_web_bg.wasm");
    println!("cargo:rerun-if-changed=src/www/index.html");
}

/// Write `bytes` only if the file is absent; returns true when a stub was written.
fn write_if_missing(path: impl AsRef<Path>, bytes: &[u8]) -> bool {
    let path = path.as_ref();
    if path.exists() {
        return false;
    }
    std::fs::write(path, bytes)
        .unwrap_or_else(|e| panic!("cannot write {}: {}", path.display(), e));
    true
}
