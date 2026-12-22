//! Client-side networking: a background thread that owns a tokio runtime,
//! holds the WebSocket connection to the game server and bridges messages to
//! the render thread through plain channels.
//!
//! The render thread never blocks: `recv_all()` drains whatever arrived.
//! Commands go out through an unbounded tokio channel; events come back
//! through an unbounded std channel (send never blocks).

use std::sync::mpsc::{Receiver, Sender};

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use crate::game::{Game, Rules};
use crate::protocol::{sanitize_game, sanitize_name, C2S, GameInfo, S2C};

type WsSink = futures_util::stream::SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, WsMsg>;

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
    TradePropose { to: usize, give: Vec<usize>, get: Vec<usize>, cash_out: u32, cash_in: u32 },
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
    /// A shoutbox message from the server.
    Chat(String, String),
    /// An incoming trade offer addressed to this seat.
    TradeOffer { from: usize, give: Vec<usize>, get: Vec<usize>, cash_out: u32, cash_in: u32 },
    /// Outcome of our pending offer, or a withdrawal notice for a target.
    TradeResult { ok: bool, m: String, from: usize },
    State(Box<Game>),
    /// The room's game ended early: too few players remained after a drop.
    Ended(String),
    Err(String),
    /// Socket closed (either side, or we asked to disconnect).
    Disconnected,
}

pub struct NetClient {
    cmd_tx: tokio::sync::mpsc::UnboundedSender<NetCmd>,
    evt_rx: Receiver<NetEvent>,
}

impl NetClient {
    /// Spawn the network thread and connect. Errors here are only about the
    /// thread/runtime itself; socket errors arrive as ConnectFailed events.
    pub fn spawn(host: &str, port: u16, first: FirstCmd) -> std::io::Result<NetClient> {
        let (evt_tx, evt_rx) = std::sync::mpsc::channel::<NetEvent>();
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<NetCmd>();
        let host = host.to_string();
        std::thread::Builder::new()
            .name("monopoly-net".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build();
                let rt = match rt {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = evt_tx.send(NetEvent::ConnectFailed(format!("runtime: {}", e)));
                        return;
                    }
                };
                rt.block_on(run(host, port, first, evt_tx, &mut cmd_rx));
            })
            .map(|_| NetClient { cmd_tx, evt_rx })
    }

    pub fn send(&self, cmd: NetCmd) {
        let _ = self.cmd_tx.send(cmd);
    }

    /// Drain every event that arrived since the last call.
    pub fn recv_all(&self) -> Vec<NetEvent> {
        let mut out = Vec::new();
        loop {
            match self.evt_rx.try_recv() {
                Ok(e) => out.push(e),
                Err(_) => break,
            }
        }
        out
    }
}

async fn send_json(sink: &mut WsSink, m: &C2S) -> Result<(), ()> {
    let txt = serde_json::to_string(m).map_err(|_| ())?;
    sink.send(WsMsg::Text(txt.into())).await.map_err(|_| ())
}

async fn run(
    host: String,
    port: u16,
    first: FirstCmd,
    evt_tx: Sender<NetEvent>,
    cmd_rx: &mut tokio::sync::mpsc::UnboundedReceiver<NetCmd>,
) {
    let url = format!("ws://{}:{}", host, port);
    let ws = match connect_async(&url).await {
        Ok((ws, _)) => ws,
        Err(e) => {
            let _ = evt_tx.send(NetEvent::ConnectFailed(e.to_string()));
            return;
        }
    };
    let _ = evt_tx.send(NetEvent::Connected);

    let (mut sink, mut stream) = ws.split();
    // every string is sanitised before it goes on the wire; the server
    // re-validates, but a modified client should still meet clean inputs
    let c2s = match first {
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
    };
    if send_json(&mut sink, &c2s).await.is_err() {
        let _ = evt_tx.send(NetEvent::Disconnected);
        return;
    }

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                let out = match cmd {
                    None => break,
                    Some(NetCmd::Act { a, space }) => C2S::Act { a, space },
                    Some(NetCmd::SetRules(r)) => C2S::SetRules { rules: r },
                    Some(NetCmd::Auction { amount }) => C2S::Auction { amount },
                    Some(NetCmd::List) => C2S::List,
                    Some(NetCmd::HostGame { name, game }) => C2S::Host {
                        name: sanitize_name(&name),
                        game: sanitize_game(&game).unwrap_or_else(|| "GAME".into()),
                    },
                    Some(NetCmd::JoinGame { game, name }) => C2S::Join {
                        room: sanitize_game(&game).unwrap_or_default(),
                        name: sanitize_name(&name),
                        token: None,
                    },
                    Some(NetCmd::Players(n)) => C2S::Players { n },
                    Some(NetCmd::Start) => C2S::Start,
                    Some(NetCmd::Ready(ok)) => C2S::Ready { ok },
                    Some(NetCmd::StartNow) => C2S::StartNow,
                    Some(NetCmd::Restart) => C2S::Restart,
                    Some(NetCmd::TradePropose { to, give, get, cash_out, cash_in }) => C2S::TradePropose { to, give, get, cash_out, cash_in },
                    Some(NetCmd::TradeResp { ok }) => C2S::TradeResp { ok },
                    Some(NetCmd::TradeCancel) => C2S::TradeCancel,
                    Some(NetCmd::Say { msg, name }) => C2S::Say {
                        name: if name.trim().is_empty() { None } else { Some(name) },
                        msg,
                    },
                    Some(NetCmd::Ping) => C2S::Ping,
                    Some(NetCmd::Disconnect) => {
                        // proper closing handshake so the server never sees
                        // a "connection reset without closing handshake"
                        let _ = sink.send(WsMsg::Close(None)).await;
                        break;
                    }
                };
                if send_json(&mut sink, &out).await.is_err() { break; }
            }
            msg = stream.next() => {
                match msg {
                    None => break,
                    Some(Err(_)) => break,
                    Some(Ok(WsMsg::Text(t))) => {
                        if let Ok(s2c) = serde_json::from_str::<S2C>(&t) {
                            let evt = match s2c {
                                S2C::Welcome { room, seat, token, host } => NetEvent::Welcome { room, seat, token, host },
                                S2C::Lobby { seats, ready, started, host, max_players, rules } => NetEvent::Lobby { seats, ready, started, host, max_players, rules },
                                S2C::Rooms { games } => NetEvent::Rooms(games),
                                S2C::Chat { name, msg } => NetEvent::Chat(name, msg),
                                S2C::TradeOffer { from, give, get, cash_out, cash_in } => NetEvent::TradeOffer { from, give, get, cash_out, cash_in },
                                S2C::TradeResult { ok, m, from } => NetEvent::TradeResult { ok, m, from },
                                S2C::State { game } => NetEvent::State(Box::new(game)),
                                S2C::Ended { reason } => NetEvent::Ended(reason),
                                S2C::Err { m } => NetEvent::Err(m),
                                S2C::Pong => continue,
                            };
                            let _ = evt_tx.send(evt);
                        }
                    }
                    Some(Ok(_)) => {}
                }
            }
        }
    }
    let _ = evt_tx.send(NetEvent::Disconnected);
}
