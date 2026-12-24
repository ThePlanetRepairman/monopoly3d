//! Shared library: game rules, wire protocol, renderer and UI.
//! Used by the desktop client (monopoly3d), the server
//! (monopoly3d-server) and the browser client (webclient/, wasm32).

pub mod app;
pub mod boardtex;

/// Wall-clock / entropy seed for a fresh game.
///
/// std's `SystemTime::now()` is NOT implemented on wasm32-unknown-unknown:
/// it panics with "time not implemented on this platform". That panic used
/// to trap mid-frame whenever a game was started in the browser (the seed
/// line in the start-menu handler), and with the old RefCell shell the
/// stuck borrow flag froze the whole client. The wasm shell feeds wall-clock
/// milliseconds in via `feed_wall_ms`; native targets keep the OS clock.
#[cfg(target_arch = "wasm32")]
std::thread_local! {
    static WALL_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Shell hook: feed the current wall-clock milliseconds (wasm targets only).
#[cfg(target_arch = "wasm32")]
pub fn feed_wall_ms(ms: f64) {
    WALL_MS.with(|c| c.set(ms as u64));
}

/// Non-cryptographic entropy for seeding a fresh game, on every target.
pub fn seed_now() -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut h = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        h ^= std::process::id() as u64;
        h
    }
    #[cfg(target_arch = "wasm32")]
    {
        let mut h = WALL_MS.with(|c| c.get());
        if h == 0 {
            h = 0x2545_F491_4F6C_DD1D;
        }
        // splitmix64 finalizer for decent avalanche
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^ (h >> 31)
    }
}
pub mod font;
/// Public server directory (fetch/parse/ping/write-back). Server-side
/// only: it speaks plain HTTP + WebSocket to the outside world, which the
/// browser client never does itself (the game server relays for it).
#[cfg(not(target_arch = "wasm32"))]
pub mod directory;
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
