// build.rs - guarantees the browser-client artefacts exist so the server's
// include_bytes! always compiles. Real artefacts come from ./build_web.sh;
// until then, harmless stubs are written (the page shows "not built").
use std::path::{Path, PathBuf};

fn main() {
    let dir = PathBuf::from("src/www/gen");
    std::fs::create_dir_all(&dir).expect("cannot create src/www/gen");
    // a valid but empty wasm module (magic + version)
    let wasm_stub: [u8; 8] = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    let js_stub = "// placeholder - run ./build_web.sh to build the real browser client\n\
                   export default function init() { throw new Error('browser client not built'); }\n";
    write_if_missing(dir.join("web_bg.wasm"), &wasm_stub);
    write_if_missing(dir.join("web.js"), js_stub.as_bytes());
    // rebuild the server whenever the staged client changes
    println!("cargo:rerun-if-changed=src/www/gen/web.js");
    println!("cargo:rerun-if-changed=src/www/gen/web_bg.wasm");
}

fn write_if_missing(path: impl AsRef<Path>, bytes: &[u8]) {
    let path = path.as_ref();
    if !path.exists() {
        std::fs::write(path, bytes)
            .unwrap_or_else(|e| panic!("cannot write {}: {}", path.display(), e));
    }
}
