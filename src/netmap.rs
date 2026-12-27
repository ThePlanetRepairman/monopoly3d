//! Platform-neutral networking types: the command/event enums, the address
//! parser and the PURE protocol mappings (NetCmd/FirstCmd -> C2S,
//! S2C -> NetEvent). Both the desktop backend (tokio + tungstenite in
//! netcommon) and the browser backend (web-sys WebSocket in netws) reuse
//! these, so wire semantics can never drift between the two shells.

use crate::game::{Game, Rules};
use crate::protocol::{sanitize_game, sanitize_name, C2S, DirServer, GameInfo, S2C};

/// Parse what the user typed into the address field. Accepts
/// "1.2.3.4", "example.com", "ws://example.com", "http://host:8080/path",
/// "[::1]:7777". The Option<u16> is a port written into the address itself;
/// it overrides the separate port field when present.
pub fn parse_server_addr(raw: &str) -> Option<(String, Option<u16>)> {
    let mut s = raw.trim().to_string();
    for scheme in ["ws://", "wss://", "http://", "https://"] {
        if let Some(rest) = s.strip_prefix(scheme) {
            s = rest.to_string();
            break;
        }
    }
    // strip any path
    if let Some(i) = s.find('/') {
        s = s[..i].to_string();
    }
    if s.is_empty() {
        return None;
    }
    // IPv6 literal: [::1] or [::1]:port
    if s.starts_with('[') {
        let end = s.find(']')?;
        let host = s[..=end].to_string();
        let rest = &s[end + 1..];
        if rest.is_empty() {
            return Some((host, None));
        }
        if let Some(p) = rest.strip_prefix(':') {
            let port = p.parse::<u16>().ok()?;
            return Some((host, Some(port)));
        }
        return None;
    }
    // host:port
    if let Some(i) = s.rfind(':') {
        let (host, port) = (&s[..i], &s[i + 1..]);
        if host.is_empty() {
            return None;
        }
        let port = port.parse::<u16>().ok()?;
        return Some((host.to_string(), Some(port)));
    }
    Some((s, None))
}

/// The first thing to do once the socket is up.
#[derive(Clone)]
pub enum FirstCmd {
    /// Just connect and browse: ask the server for its game list.
    Browse,
    Host { name: String, game: String },
    Join { room: String, name: String },
}

/// Runtime commands from the render thread.
#[derive(Clone)]
pub enum NetCmd {
    Act { a: String, space: Option<usize> },
    List,
    HostGame { name: String, game: String },
    JoinGame { game: String, name: String },
    Players(usize),
    Start,
    Ready(bool),
    StartNow,
    Restart,
    /// Trade proposal to another seat; the server validates and forwards it.
    TradePropose { to: usize, give: Vec<usize>, get: Vec<usize>, cash_out: u32, cash_in: u32,
        give_jail: u32, get_jail: u32 },
    /// Answer to a pending incoming offer.
    TradeResp { ok: bool },
    /// Withdraw our pending offer.
    TradeCancel,
    /// House rules for the room (lobby only; the server broadcasts the
    /// updated lobby back to everybody).
    SetRules(Rules),
    /// Auction action for the seat whose turn it is to bid.
    Auction { amount: Option<u32> },
    /// Shoutbox message; `name` is only used while browsing (seated players
    /// chat under their authoritative seat name).
    Say { msg: String, name: String },
    /// Ask the connected server for the PUBLIC SERVERS directory.
    Directory,
    /// Loopback-only: ask the server for its directory/host status.
    ServerInfo,
    /// Loopback-only: turn public-directory advertising on/off.
    SetAdvertise(bool),
    /// Loopback-only: set the advertised external address (ip, port as text -
    /// the server validates and answers with ServerInfo or Err).
    SetExternal { ip: String, port: String },
    /// Loopback-only: ask the server to detect the external IP via public
    /// echo services (answers with IpDetected, or Err when none replied).
    DetectIp,
    Ping,
    Disconnect,
}

/// Events from the network thread to the render thread.
pub enum NetEvent {
    /// WebSocket handshake done; the first command is being sent.
    Connected,
    ConnectFailed(String),
    Welcome { room: String, seat: usize, token: String, host: bool },
    Lobby { seats: Vec<Option<String>>, ready: Vec<bool>, started: bool, host: usize, max_players: usize, rules: Rules },
    Rooms(Vec<GameInfo>),
    /// The PUBLIC SERVERS directory: live servers + status line.
    Directory(Vec<DirServer>, String),
    /// This server's directory/host status (loopback connections only).
    ServerInfo { advertising: bool, external_ip: String, external_port: u16, lan_ip: String, status: String, has_key: bool },
    /// The detected external IP (loopback DetectIp reply): the address as
    /// the internet sees us + the echo service that reported it.
    IpDetected { ip: String, via: String },
    /// A shoutbox message from the server.
    Chat(String, String),
    /// An incoming trade offer addressed to this seat.
    TradeOffer { from: usize, give: Vec<usize>, get: Vec<usize>, cash_out: u32, cash_in: u32,
        give_jail: u32, get_jail: u32 },
    /// Outcome of our pending offer, or a withdrawal notice for a target.
    TradeResult { ok: bool, m: String, from: usize },
    State(Box<Game>),
    /// The room's game ended early: too few players remained after a drop.
    Ended(String),
    Err(String),
    /// Socket closed (either side, or we asked to disconnect).
    Disconnected,
}

/// The one thing every network backend must provide: fire commands,
/// drain events. The desktop NetClient and the browser WsClient both
/// implement it; app.rs only ever sees this trait.
pub trait NetBackend {
    fn send(&self, cmd: NetCmd);
    /// Drain every event that arrived since the last call.
    fn recv_all(&self) -> Vec<NetEvent>;
}

impl FirstCmd {
    /// The command a fresh client queues before the handshake completes.
    pub fn to_cmd(self) -> NetCmd {
        match self {
            FirstCmd::Browse => NetCmd::List,
            FirstCmd::Host { name, game } => NetCmd::HostGame { name, game },
            FirstCmd::Join { room, name } => NetCmd::JoinGame { game: room, name },
        }
    }
}

/// First command mapped to the wire (sanitised here, re-checked server-side).
pub fn first_to_c2s(first: FirstCmd) -> C2S {
    match first {
        FirstCmd::Browse => C2S::List,
        FirstCmd::Host { name, game } => C2S::Host {
            name: sanitize_name(&name),
            game: sanitize_game(&game).unwrap_or_else(|| "GAME".into()),
        },
        FirstCmd::Join { room, name } => C2S::Join {
            room: sanitize_game(&room).unwrap_or_default(),
            name: sanitize_name(&name),
            token: None,
        },
    }
}

/// Pure mapping NetCmd -> C2S. None only for Disconnect, whose closing
/// handshake the backend performs itself.
pub fn cmd_to_c2s(cmd: NetCmd) -> Option<C2S> {
    Some(match cmd {
        NetCmd::Act { a, space } => C2S::Act { a, space },
        NetCmd::SetRules(r) => C2S::SetRules { rules: r },
        NetCmd::Auction { amount } => C2S::Auction { amount },
        NetCmd::List => C2S::List,
        NetCmd::HostGame { name, game } => C2S::Host {
            name: sanitize_name(&name),
            game: sanitize_game(&game).unwrap_or_else(|| "GAME".into()),
        },
        NetCmd::JoinGame { game, name } => C2S::Join {
            room: sanitize_game(&game).unwrap_or_default(),
            name: sanitize_name(&name),
            token: None,
        },
        NetCmd::Players(n) => C2S::Players { n },
        NetCmd::Start => C2S::Start,
        NetCmd::Ready(ok) => C2S::Ready { ok },
        NetCmd::StartNow => C2S::StartNow,
        NetCmd::Restart => C2S::Restart,
        NetCmd::TradePropose { to, give, get, cash_out, cash_in, give_jail, get_jail } => C2S::TradePropose {
            to, give, get, cash_out, cash_in, give_jail, get_jail,
        },
        NetCmd::TradeResp { ok } => C2S::TradeResp { ok },
        NetCmd::TradeCancel => C2S::TradeCancel,
        NetCmd::Say { msg, name } => C2S::Say {
            name: if name.trim().is_empty() { None } else { Some(name) },
            msg,
        },
        NetCmd::Directory => C2S::Directory,
        NetCmd::ServerInfo => C2S::ServerInfo,
        NetCmd::SetAdvertise(on) => C2S::SetAdvertise { on },
        NetCmd::SetExternal { ip, port } => C2S::SetExternal { ip, port },
        NetCmd::DetectIp => C2S::DetectIp,
        NetCmd::Ping => C2S::Ping,
        NetCmd::Disconnect => return None,
    })
}

/// Pure mapping S2C -> NetEvent. None for Pong (nothing to deliver).
pub fn s2c_to_event(s2c: S2C) -> Option<NetEvent> {
    Some(match s2c {
        S2C::Welcome { room, seat, token, host } => NetEvent::Welcome { room, seat, token, host },
        S2C::Lobby { seats, ready, started, host, max_players, rules } => NetEvent::Lobby { seats, ready, started, host, max_players, rules },
        S2C::Rooms { games } => NetEvent::Rooms(games),
        S2C::Directory { servers, status } => NetEvent::Directory(servers, status),
        S2C::ServerInfo { advertising, external_ip, external_port, lan_ip, status, has_key } => NetEvent::ServerInfo { advertising, external_ip, external_port, lan_ip, status, has_key },
        S2C::IpDetected { ip, via } => NetEvent::IpDetected { ip, via },
        S2C::Chat { name, msg } => NetEvent::Chat(name, msg),
        S2C::TradeOffer { from, give, get, cash_out, cash_in, give_jail, get_jail } => NetEvent::TradeOffer { from, give, get, cash_out, cash_in, give_jail, get_jail },
        S2C::TradeResult { ok, m, from } => NetEvent::TradeResult { ok, m, from },
        S2C::State { game } => NetEvent::State(Box::new(game)),
        S2C::Ended { reason } => NetEvent::Ended(reason),
        S2C::Err { m } => NetEvent::Err(m),
        S2C::Pong => return None,
    })
}

/// Platform factory: the desktop backend owns a thread + tokio runtime,
/// the browser backend owns a web-sys WebSocket. Same signature, same
/// events out; app.rs never knows which one it got.
pub fn net_spawn(host: &str, port: u16, first: FirstCmd) -> std::io::Result<Box<dyn NetBackend>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(Box::new(crate::netcommon::NetClient::spawn(host, port, first)?))
    }
    #[cfg(target_arch = "wasm32")]
    {
        Ok(Box::new(crate::netws::WsClient::new(host, port, first)?))
    }
}
