//! Shared library: game rules, wire protocol, renderer and UI.
//! Used by the desktop client (monopoly3d), the server
//! (monopoly3d-server) and the browser client (webclient/, wasm32).

pub mod app;
pub mod boardtex;
pub mod font;
pub mod game;
// Desktop networking (tokio + websocket); the browser client uses its own
// WebSocket via web-sys, so this module is desktop-only.
#[cfg(not(target_arch = "wasm32"))]
pub mod netcommon;
pub mod netmap;
#[cfg(target_arch = "wasm32")]
pub mod netws;
pub mod png;
pub mod protocol;
pub mod render;
pub mod scene;
pub mod ui;
