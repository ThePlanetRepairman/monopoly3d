//! Wire protocol shared by client and server.
//! Every message is a small JSON object tagged with "t".
//! The server is authoritative: clients only ever send *intentions*,
//! and only ever receive full state snapshots to render.

use serde::{Deserialize, Serialize};

use crate::game::{Game, Rules};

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
    /// Any seated player, before the start: set the house rules in force
    /// for this game. The server stores them per room and broadcasts the
    /// updated lobby, so every client sees the same rules.
    SetRules { rules: Rules },
    /// A game action during an auction: `Some(amount)` raises/opens the
    /// bid, `None` passes out. Validated server-side (turn, bounds, cash).
    Auction { amount: Option<u32> },
    /// A game action. `a` is one of: roll | jail | buy | pass | build |
    /// mortgage | unmortgage. `space` is used by build / mortgage /
    /// unmortgage.
    Act { a: String, space: Option<usize> },
    /// A trade proposal to another seat. The server validates the offer with
    /// the same rules as the local game, holds it until the target answers
    /// (AI seats answer instantly) and then applies or drops it.
    TradePropose { to: usize, give: Vec<usize>, get: Vec<usize>, cash_out: u32, cash_in: u32,
        #[serde(default)] give_jail: u32, #[serde(default)] get_jail: u32 },
    /// The seated target of a pending offer answers it.
    TradeResp { ok: bool },
    /// The proposer withdraws their pending offer before it is answered.
    TradeCancel,
    /// Ask the server for the list of games it currently hosts.
    List,
    /// Ask the server for the PUBLIC SERVERS directory: the list of other
    /// Monopoly servers on the internet that answered a liveness ping. The
    /// server answers from its directory view (fetched + ping-cleaned by a
    /// background task); browsers get it relayed because they cannot reach
    /// the directory API directly (CORS).
    Directory,
    /// Loopback-only admin: ask for this server's directory/host status.
    /// Rejected for remote addresses.
    ServerInfo,
    /// Loopback-only admin: turn public-directory advertising on/off. The
    /// server persists the choice. Rejected for remote addresses.
    SetAdvertise { on: bool },
    /// Loopback-only admin: set the external (internet-facing) address that
    /// gets advertised. `port` travels as text so the server produces the
    /// single validation error message; an empty `ip` clears the stored
    /// address. Rejected for remote addresses.
    SetExternal { ip: String, port: String },
    /// Loopback-only admin: fetch this machine's external (internet-facing)
    /// IP from public echo services, so the SERVER menu can prefill the
    /// field instead of the host having to look it up by hand. Rejected
    /// for remote addresses.
    DetectIp,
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
    /// House rules in force for the room, so joiners can see them in the
    /// game list BEFORE joining (the lobby panel repeats them). #[serde
    /// (default)] keeps the field optional on the wire for old clients.
    #[serde(default)]
    pub rules: Rules,
}

/// One live public server as shown in the client's PUBLIC SERVERS list.
/// The directory is untrusted input: entries are only ever *displayed* and
/// pinged, never auto-connected to without an explicit click.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct DirServer {
    /// "host:port" of a server that answered our liveness ping.
    pub addr: String,
}

/// Server -> Client.
#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum S2C {
    Welcome { room: String, seat: usize, token: String, host: bool },
    Lobby { seats: Vec<Option<String>>, ready: Vec<bool>, started: bool, host: usize, max_players: usize, rules: Rules },
    /// Answer to C2S::List: every game currently hosted on this server.
    Rooms { games: Vec<GameInfo> },
    /// Answer to C2S::Directory: live public servers + a human-readable
    /// status line ("LIVE", "STALE - using cache", "DIRECTORY UNREACHABLE",
    /// ...). `servers` is ping-verified; `status` explains the state.
    Directory { servers: Vec<DirServer>, status: String },
    /// Answer to C2S::ServerInfo (loopback connections only). The external
    /// address is split into ip/port so the SERVER menu can edit both; `lan_ip`
    /// is this machine's address on the local network, shown as the hint for
    /// the router port-forwarding instructions. #[serde(default)] keeps the
    /// fields optional on the wire so mixed versions degrade gracefully.
    ServerInfo {
        advertising: bool,
        #[serde(default)]
        external_ip: String,
        #[serde(default)]
        external_port: u16,
        #[serde(default)]
        lan_ip: String,
        status: String,
        has_key: bool,
    },
    /// Answer to C2S::DetectIp (loopback connections only): the external
    /// IP as the internet sees this machine, and the echo service that
    /// reported it (shown in the SERVER menu as "DETECTED VIA ...").
    IpDetected { ip: String, via: String },
    /// A shoutbox message from another player.
    Chat { name: String, msg: String },
    /// An incoming trade offer, unicast to the target seat only.
    TradeOffer { from: usize, give: Vec<usize>, get: Vec<usize>, cash_out: u32, cash_in: u32,
        #[serde(default)] give_jail: u32, #[serde(default)] get_jail: u32 },
    /// How a pending offer ended, or a withdrawal notice. Sent to the
    /// proposer when the offer is answered, and to both sides when the
    /// proposer withdraws (`m` = "WITHDRAWN") or leaves (`m` = "PLAYER
    /// LEFT") so the target's offer popup can close.
    TradeResult { ok: bool, m: String, from: usize },
    State { game: Game },
    /// The room's network game ended early because too few players remained
    /// after a drop. Passes the reason to the clients.
    Ended { reason: String },
    Err { m: String },
    Pong,
}
