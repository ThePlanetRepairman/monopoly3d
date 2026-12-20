//! Wire protocol shared by client and server.
//! Every message is a small JSON object tagged with "t".
//! The server is authoritative: clients only ever send *intentions*,
//! and only ever receive full state snapshots to render.

use serde::{Deserialize, Serialize};

use crate::game::Game;

/// Sanitise a player name. Shared by the client (so junk never reaches the
/// wire) and the server (which re-validates anyway, because clients can be
/// modified). ASCII only: the game font has no other glyphs, and anything
/// outside the allow-list is dropped.
pub fn sanitize_name(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .take(16)
        .collect();
    out = out.trim().to_string();
    if out.is_empty() {
        out.push_str("PLAYER");
    }
    out
}

/// Sanitise a game display name; a touch more permissive than player names.
/// Returns None when nothing usable is left.
pub fn sanitize_game(raw: &str) -> Option<String> {
    let mut out: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        .take(24)
        .collect();
    out = out.trim().to_string();
    if out.is_empty() { None } else { Some(out) }
}

/// Client -> Server. All actions are validated server-side.
#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum C2S {
    /// Host a new game under the given display name; server replies Welcome
    /// and assigns seat 0 as host.
    Host { name: String, game: String },
    /// Join an existing room by code (optionally with a token to reclaim a seat).
    Join { room: String, name: String, token: Option<String> },
    /// Host only: set the total player count (2-4); empty seats become AI.
    Players { n: usize },
    /// Host only: mark the host ready to start. The server starts the game
    /// only when every seat up to max_players is taken by a live, ready
    /// player - until then everyone just waits in the lobby.
    Start,
    /// Any seated player: toggle their own ready state.
    Ready { ok: bool },
    /// Host only: start immediately, filling every not-ready / empty seat
    /// with AI. The old "play against the computer" behaviour, now opt-in.
    StartNow,
    /// Host only: clear a finished game back to the lobby.
    Restart,
    /// A game action. `a` is one of: roll | jail | buy | pass | build.
    /// `space` is only used by "build".
    Act { a: String, space: Option<usize> },
    /// Ask the server for the list of games it currently hosts.
    List,
    /// Shoutbox message. Seated players chat under their seat name (the
    /// client-supplied `name` is ignored for them - no spoofing). Browsers
    /// must supply a name; no name, no chat.
    Say { name: Option<String>, msg: String },
    Ping,
}

/// One hosted game as shown in the client's clickable game list.
#[derive(Serialize, Deserialize, Clone)]
pub struct GameInfo {
    pub name: String,
    pub players: usize,
    pub max_players: usize,
    pub host: Option<String>,
    pub started: bool,
}

/// Server -> Client.
#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum S2C {
    Welcome { room: String, seat: usize, token: String, host: bool },
    Lobby { seats: Vec<Option<String>>, ready: Vec<bool>, started: bool, host: usize, max_players: usize },
    /// Answer to C2S::List: every game currently hosted on this server.
    Rooms { games: Vec<GameInfo> },
    /// A shoutbox message from another player.
    Chat { name: String, msg: String },
    State { game: Game },
    Err { m: String },
    Pong,
}
