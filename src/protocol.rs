//! Wire protocol shared by client and server.
//! Every message is a small JSON object tagged with "t".
//! The server is authoritative: clients only ever send *intentions*,
//! and only ever receive full state snapshots to render.

use serde::{Deserialize, Serialize};

use crate::game::Game;

/// Client -> Server. All actions are validated server-side.
#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum C2S {
    /// Create a new room; server replies Welcome + assigns seat 0 as host.
    Host { name: String },
    /// Join an existing room by code (optionally with a token to reclaim a seat).
    Join { room: String, name: String, token: Option<String> },
    /// Host only: begin the game. Empty seats are filled with AI.
    Start,
    /// Host only: clear a finished game back to the lobby.
    Restart,
    /// A game action. `a` is one of: roll | jail | buy | pass | build.
    /// `space` is only used by "build".
    Act { a: String, space: Option<usize> },
    Ping,
}

/// Server -> Client.
#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum S2C {
    Welcome { room: String, seat: usize, token: String, host: bool },
    Lobby { seats: Vec<Option<String>>, started: bool, host: usize },
    State { game: Game },
    Err { m: String },
    Pong,
}
