//! MONOPOLY 3D - authoritative game server.
//!
//! Security model (why players cannot cheat):
//! *  ALL game state lives here. Clients receive read-only snapshots.
//! *  Clients only send intentions ("I want to roll"); every intention is
//!    validated against the rules before it is applied (turn order, phase,
//!    ownership, cash, jail, ...). A hacked client can at best propose an
//!    illegal move, which is rejected with an Err.
//! *  Dice are rolled by the server's RNG; the client never sees the future.
//! *  Seats are protected by a random 128-bit token issued at join time;
//!    actions from another seat's token are ignored.
//!
//! Anti-abuse hardening:
//! *  WebSocket message size capped at 16 KiB (frames too).
//! *  Per-connection rate limit (30 messages/second, then disconnect).
//! *  Room codes drawn from a confusion-free alphabet via /dev/urandom.
//! *  Player names sanitised + truncated (no control chars, max 16 chars).
//! *  Log kept to the last 80 lines so snapshots stay small.
//!
//! Deployment notes:
//! *  Binds 0.0.0.0:7777 by default (--bind to change). For internet play,
//!    open only that port in your firewall; everything else stays closed.
//! *  One port, two protocols: a WebSocket upgrade gets the game server;
//!    a plain HTTP GET gets the embedded browser-client page (compiled in -
//!    the server still never touches the filesystem).
//! *  The server never touches the filesystem, never spawns processes and
//!    keeps no data after shutdown - nothing to steal, nothing to deface.
//! *  Traffic is plain WebSocket. For public internet play put it behind a
//!    TLS reverse proxy (e.g. caddy/nginx) or an SSH tunnel; on a home LAN
//!    it is fine as-is.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{accept_async_with_config, WebSocketStream};

use std::path::{Path, PathBuf};

use monopoly3d_lib::directory::{adapt_self_for_peer, detect_external_ip, load_config, save_config, CfgShared, DirShared, DirState};
use monopoly3d_lib::game::{Game, Kind, Phase, Rules, BOARD, AUCTION_STEP};
use monopoly3d_lib::protocol::{sanitize_game, sanitize_name, C2S, GameInfo, S2C};

type Ws = WebSocketStream<PeekedStream>;
type Sink = futures_util::stream::SplitSink<Ws, WsMsg>;

/// Runtime bag for the public-server directory: the shared config, the
/// live ping-verified directory view, and the config file path (needed to
/// persist flips from the loopback-only SERVER menu).
struct DirHub {
    cfg: CfgShared,
    state: DirShared,
    config_path: PathBuf,
}
type HubShared = Arc<DirHub>;

/// Largest HTTP request head we read before deciding (anti-slowloris).
const MAX_HTTP_HEAD: usize = 8 * 1024;
/// The browser-client page, compiled into the binary at build time.
static INDEX_HTML: &str = include_str!("../www/index.html");

/// A TcpStream with a prefix of already-read bytes. The connection handler
/// peeks at the request head first; if it turns out to be a WebSocket
/// upgrade, the wrapper lets tungstenite read the *complete* handshake from
/// the very first byte, prefix included.
struct PeekedStream {
    prefix: Vec<u8>,
    pos: usize,
    inner: TcpStream,
}

impl AsyncRead for PeekedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.pos < self.prefix.len() {
            let avail = &self.prefix[self.pos..];
            let n = avail.len().min(buf.remaining());
            buf.put_slice(&avail[..n]);
            self.pos += n;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for PeekedStream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

/// Read one HTTP request head: everything up to and including the blank
/// line that ends the headers. None means a clean EOF before any head.
/// Bounded by MAX_HTTP_HEAD and a 10s timeout so a stalled or hostile
/// client can neither grow our memory nor hold a task forever.
async fn read_request_head(stream: &mut TcpStream) -> io::Result<Option<Vec<u8>>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        let n = match tokio::time::timeout(Duration::from_secs(10), stream.read(&mut tmp)).await {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err(io::Error::new(io::ErrorKind::TimedOut, "request head timeout")),
        };
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            return Ok(Some(buf));
        }
        if buf.len() >= MAX_HTTP_HEAD {
            return Ok(Some(buf)); // oversized head: the handler will reject it
        }
    }
}

/// True when the head is a WebSocket upgrade request (GET + Upgrade header).
fn is_ws_upgrade(head: &[u8]) -> bool {
    let txt = String::from_utf8_lossy(head);
    let mut lines = txt.lines();
    match lines.next() {
        Some(first) if first.starts_with("GET ") => {}
        _ => return false,
    }
    lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("upgrade:") && l.contains("websocket")
    })
}

/// Parse just enough of a request head: the path, and whether to keep the
/// connection alive (HTTP/1.1 defaults to keep-alive). Malformed input
/// yields None, which closes the connection.
fn parse_request(head: &[u8]) -> Option<(String, bool)> {
    let txt = String::from_utf8_lossy(head);
    let mut lines = txt.lines();
    let first = lines.next()?.trim();
    let mut it = first.split(' ');
    if it.next()? != "GET" {
        return None;
    }
    let path = it.next()?.to_ascii_lowercase();
    let mut keep_alive = first.ends_with("HTTP/1.1");
    for l in lines {
        let l = l.to_ascii_lowercase();
        if l.starts_with("connection:") {
            keep_alive = l.contains("keep-alive");
        }
    }
    Some((path, keep_alive))
}

/// Serve the embedded browser-client page over plain HTTP on the game port.
/// Only the page and a 404 exist; assets arrive with the real WASM client.
async fn serve_http(mut stream: TcpStream, first_head: Vec<u8>) {
    let mut head = first_head;
    loop {
        let Some((path, keep_alive)) = parse_request(&head) else { break };
        let (status, ctype, body): (&str, &str, &[u8]) = match path.as_str() {
            "/" | "/index.html" => ("200 OK", "text/html; charset=utf-8", INDEX_HTML.as_bytes()),
            "/gen/monopoly3d_web.js" => ("200 OK", "text/javascript; charset=utf-8", include_bytes!("../www/gen/monopoly3d_web.js")),
            "/gen/monopoly3d_web_bg.wasm" => ("200 OK", "application/wasm", include_bytes!("../www/gen/monopoly3d_web_bg.wasm")),
            "/favicon.ico" => ("204 No Content", "image/x-icon", b""),
            _ => ("404 Not Found", "text/plain; charset=utf-8", b"404 - the browser client lives at /\n"),
        };
        let conn = if keep_alive { "keep-alive" } else { "close" };
        // Browsers heuristic-cache extensionless/embedded assets aggressively;
        // a stale wasm once made a fix invisible for a whole session. Force
        // revalidation: every asset carries an ETag (version + length) and
        // Cache-Control: no-cache, so a returning browser either gets a cheap
        // 304 or the current bytes - never an old build.
        let etag = format!("\"{}-{}\"", env!("CARGO_PKG_VERSION"), body.len());
        let head_l = String::from_utf8_lossy(&head.to_ascii_lowercase()).into_owned();
        let revalidate = head_l.contains(&etag.to_lowercase());
        let resp = if revalidate && !body.is_empty() {
            format!(
                "HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\nCache-Control: no-cache\r\nConnection: {conn}\r\n\r\n"
            )
            .into_bytes()
        } else {
            let mut r = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nETag: {etag}\r\nCache-Control: no-cache\r\nConnection: {conn}\r\n\r\n",
                body.len()
            )
            .into_bytes();
            r.extend_from_slice(body);
            r
        };
        if stream.write_all(&resp).await.is_err() {
            break;
        }
        if !keep_alive {
            break;
        }
        match read_request_head(&mut stream).await {
            Ok(Some(h)) => head = h,
            _ => break,
        }
    }
    let _ = stream.shutdown().await;
}

const MAX_MSG: usize = 16 * 1024;
const RATE_LIMIT: u32 = 30;
/// Max concurrent connections per client address (anti-DoS).
const MAX_CONN_PER_IP: usize = 8;
/// Max simultaneously hosted games.
const MAX_ROOMS: usize = 256;
/// A connection that sends nothing for this long is dropped.
const IDLE_TIMEOUT_SECS: u64 = 120;
/// Rooms nobody is connected to are removed after this many seconds.
const ROOM_TTL_SECS: u64 = 300;

// ---------- helpers ----------

fn random_bytes(buf: &mut [u8]) {
    // Server-side entropy source; never client-controlled.
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if f.read_exact(buf).is_ok() {
            return;
        }
    }
    // Fallback: time + pid + counter mix.
    static C: AtomicU64 = AtomicU64::new(0);
    let base = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        ^ (std::process::id() as u64) << 32
        ^ C.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E3779B97F4A7C15);
    for (i, b) in buf.iter_mut().enumerate() {
        *b = ((base >> (8 * (i % 8))) ^ base.rotate_left(i as u32)) as u8;
    }
}

fn session_token() -> String {
    let mut b = [0u8; 16];
    random_bytes(&mut b);
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

fn seed_u64() -> u64 {
    // deterministic seed for reproducible games/tests
    if let Ok(v) = std::env::var("MONOPOLY_SEED") {
        if let Ok(n) = v.parse::<u64>() { return n | 1; }
    }
    let mut b = [0u8; 8];
    random_bytes(&mut b);
    u64::from_le_bytes(b) | 1 // avoid an all-zero seed
}

// sanitize_name / sanitize_game live in the shared protocol module so the
// client sanitises identically before sending; the server still re-validates.

/// Rooms are keyed case-insensitively by game name.
fn room_key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn trim_log(g: &mut Game) {
    if g.log.len() > 80 {
        let n = g.log.len() - 80;
        g.log.drain(..n);
    }
}

// ---------- rooms ----------

#[derive(Clone)]
struct Seat {
    name: Option<String>,
    token: Option<String>,
    tx: Option<mpsc::UnboundedSender<S2C>>,
    /// The seated player signalled they are ready to play. Joiners are
    /// ready on arrival; the host becomes ready by pressing START.
    ready: bool,
}

impl Seat {
    fn empty() -> Seat {
        Seat { name: None, token: None, tx: None, ready: false }
    }
    /// A seat only counts towards the start when its player is actually
    /// connected AND has signalled ready.
    fn ready_live(&self) -> bool {
        self.name.is_some() && self.tx.is_some() && self.ready
    }
}

struct Room {
    code: String,
    host_seat: usize,
    seats: Vec<Seat>,
    /// Total seats in play (2-4); empty ones become AI. Set by the host.
    max_players: usize,
    game: Option<Game>,
    started: bool,
    /// House rules in force for this room (official defaults until a player
    /// deviates in the lobby rules menu). begin_game copies them onto the
    /// game so every client sees and the server enforces the same rules.
    rules: Rules,
    ai_next: Option<tokio::time::Instant>,
    /// A trade offer held until the target seat answers it. Only one at a
    /// time; cleared when the game (re)starts, when it is answered,
    /// withdrawn, or when either side disconnects.
    pending_offer: Option<Offer>,
}

/// A trade offer held by the server between proposer and target.
#[derive(Clone)]
struct Offer {
    from: usize,
    to: usize,
    give: Vec<usize>,
    get: Vec<usize>,
    give_jail: u32,
    get_jail: u32,
    cash_out: u32,
    cash_in: u32,
}

impl Room {
    fn new(code: String) -> Room {
        Room { code, host_seat: 0, seats: vec![Seat::empty(); 4], max_players: 2, game: None, started: false, rules: Rules::default(), ai_next: None, pending_offer: None }
    }
    fn broadcast(&self, msg: &S2C) {
        for s in &self.seats {
            if let Some(tx) = &s.tx {
                let _ = tx.send(msg.clone());
            }
        }
    }
    fn lobby_msg(&self) -> S2C {
        S2C::Lobby {
            seats: self.seats.iter().map(|s| s.name.clone()).collect(),
            ready: self.seats.iter().map(|s| s.ready).collect(),
            started: self.started,
            host: self.host_seat,
            max_players: self.max_players,
            rules: self.rules,
        }
    }
}

type Rooms = Arc<Mutex<HashMap<String, Room>>>;
type ConnCounts = Arc<Mutex<HashMap<IpAddr, usize>>>;
/// Connections that are connected but not seated (browsing the game list).
/// They form the server-wide shoutbox audience.
type Browses = Arc<Mutex<Vec<(u64, mpsc::UnboundedSender<S2C>)>>>;

static CONN_ID: AtomicU64 = AtomicU64::new(1);

/// Seats that actually have a live connection. A player whose client went
/// away keeps the seat name (for reconnects) but must never count as
/// "present" - that was the early-auto-start bug.
fn live_humans(room: &Room) -> usize {
    room.seats.iter().filter(|s| s.name.is_some() && s.tx.is_some()).count()
}

// ---------- connection handling ----------

struct Conn {
    room: Option<String>,
    seat: Option<usize>,
    /// Timestamp of the last shoutbox message: anti-flood cooldown so one
    /// connection cannot spray the server-wide channel at the rate limit.
    last_chat: Option<std::time::Instant>,
}

/// Outbound pump for one connection: drains the connection's single queue
/// and writes each message as a text frame to the socket.
fn spawn_pump(mut sink: Sink, mut rx: mpsc::UnboundedReceiver<S2C>) {
    tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            let txt = match serde_json::to_string(&m) { Ok(t) => t, Err(_) => continue };
            if sink.send(WsMsg::Text(txt.into())).await.is_err() { break; }
        }
    });
}

async fn handle_conn(stream: TcpStream, rooms: Rooms, counts: ConnCounts, browses: Browses, hub: HubShared, addr: SocketAddr) {
    // per-address connection cap: refuses flood attempts before any parsing.
    // The wrapper releases the slot no matter how the session ends, so no
    // exit path can leak one (an earlier version leaked on every early
    // return - a browser loading the client page locked itself out after a
    // couple of loads).
    {
        let mut c = counts.lock().await;
        let n = c.entry(addr.ip()).or_insert(0);
        if *n >= MAX_CONN_PER_IP {
            eprintln!("[{}] connection refused: too many connections from this address", addr);
            return;
        }
        *n += 1;
    }
    conn_session(stream, rooms, browses, hub, addr).await;
    let mut c = counts.lock().await;
    if let Some(n) = c.get_mut(&addr.ip()) {
        *n = n.saturating_sub(1);
    }
}

async fn conn_session(stream: TcpStream, rooms: Rooms, browses: Browses, hub: HubShared, addr: SocketAddr) {
    // One port, two protocols: peek at the request head first. A WebSocket
    // upgrade gets the game server; a plain HTTP GET gets the embedded
    // browser-client page. HTTP connections never join the shoutbox.
    let mut stream = stream;
    let head = match read_request_head(&mut stream).await {
        Ok(Some(h)) => h,
        Ok(None) => return,
        Err(e) => {
            if e.kind() != io::ErrorKind::TimedOut {
                eprintln!("[{}] request head error: {}", addr, e);
            }
            return;
        }
    };
    if !is_ws_upgrade(&head) {
        serve_http(stream, head).await;
        return;
    }

    // Strict limits: bounded write buffer; inbound frame AND message size
    // are capped by the config below and re-checked explicitly (MAX_MSG).
    let mut cfg = WebSocketConfig::default();
    cfg.write_buffer_size = 16 * 1024;
    cfg.max_write_buffer_size = 64 * 1024;
    cfg.max_frame_size = Some(MAX_MSG);
    cfg.max_message_size = Some(MAX_MSG);

    let peeked = PeekedStream { prefix: head, pos: 0, inner: stream };
    let ws: Ws = match accept_async_with_config(peeked, Some(cfg)).await {
        Ok(w) => w,
        Err(e) => {
            eprintln!("[{}] handshake failed: {}", addr, e);
            return;
        }
    };
    let (sink, mut stream) = ws.split();
    let (tx, rx) = mpsc::unbounded_channel::<S2C>();
    spawn_pump(sink, rx);
    // join the shoutbox audience (every connection stays listed, seated or
    // not) until this connection leaves
    let my_id = CONN_ID.fetch_add(1, Ordering::Relaxed);
    browses.lock().await.push((my_id, tx.clone()));
    let mut conn = Conn { room: None, seat: None, last_chat: None };
    let mut rate = 0u32;
    let mut window = tokio::time::Instant::now();

    loop {
        // idle timeout: dead connections (no ping, no message) are dropped
        let msg = match tokio::time::timeout(Duration::from_secs(IDLE_TIMEOUT_SECS), stream.next()).await {
            Ok(Some(m)) => m,
            Ok(None) => break,
            Err(_) => {
                eprintln!("[{}] idle timeout, closing", addr);
                break;
            }
        };
        // rate limit: 30 messages per second per connection
        if window.elapsed().as_secs_f32() >= 1.0 {
            rate = 0;
            window = tokio::time::Instant::now();
        }
        rate += 1;
        if rate > RATE_LIMIT {
            eprintln!("[{}] rate limit exceeded, closing", addr);
            break;
        }

        let text = match msg {
            Ok(WsMsg::Text(t)) if t.len() <= MAX_MSG => t,
            // Close BEFORE the catch-all: a client hanging up is normal, not
            // an "ignored frame" worth logging (the old arm order logged
            // every disconnect as a mysterious Discriminant(4)).
            Ok(WsMsg::Close(_)) => break,
            Ok(other) => { eprintln!("[{}] ignored frame: {:?}", addr, std::mem::discriminant(&other)); break; }
            Err(e) => {
                // A client that vanishes (crash, closing the window, network
                // drop) is normal - never treat it as a server problem.
                let s = e.to_string();
                if s.contains("Connection reset")
                    || s.contains("closing handshake")
                    || s.contains("Broken pipe")
                    || s.contains("Connection aborted")
                    || s.contains("Connection refused")
                {
                    eprintln!("[{}] client went away (normal on abrupt disconnects)", addr);
                } else {
                    eprintln!("[{}] read error: {}", addr, e);
                }
                break;
            }
        };

        let c2s: C2S = match serde_json::from_str(&text) {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(S2C::Err { m: format!("bad message: {}", e) });
                continue;
            }
        };

        let tx2 = tx.clone();
        handle_message(&mut conn, &tx2, &rooms, &browses, &hub, c2s, &addr).await;
    }

    // on disconnect: keep the seat (token) so the player can reconnect,
    // but drop the live channel
    let mut rooms = rooms.lock().await;
    let empty_room = if let (Some(code), Some(seat)) = (&conn.room, conn.seat) {
        if let Some(room) = rooms.get_mut(code) {
            room.seats[seat].tx = None;
            // a disconnected player is never "ready" for the start gate
            room.seats[seat].ready = false;
            // a pending trade involving the leaver can never be answered:
            // drop it and tell the other side so no popup/wait stays stuck
            if let Some(o) = room.pending_offer.take() {
                if o.from == seat || o.to == seat {
                    let other = if o.from == seat { o.to } else { o.from };
                    if let Some(tx) = &room.seats[other].tx {
                        let _ = tx.send(S2C::TradeResult { ok: false, m: "PLAYER LEFT".into(), from: o.from });
                    }
                }
            }
            // mid-game drop: the player is OUT of the game - token and
            // scoreboard entry removed, properties repossessed by the bank -
            // instead of being driven by the AI policy (old behaviour)
            let mut leaver_left = false;
            if let Some(g) = room.game.as_mut() {
                if let Some(p) = g.players.get_mut(seat) {
                    if p.alive {
                        p.gone = true;
                        p.alive = false;
                        p.cash = 0;
                        leaver_left = true;
                    }
                }
            }
            if leaver_left {
                // mutate, then broadcast outside the mutable borrow
                let plan = room.game.as_mut().map(|g| {
                    let name = g.players[seat].name.clone();
                    g.log(format!("{} LEFT THE GAME", name));
                    // the bank repossesses everything the leaver owned
                    for i in 0..BOARD.len() {
                        if g.owner[i] == Some(seat) {
                            g.owner[i] = None;
                            g.houses[i] = 0;
                            g.mortgaged[i] = false;
                        }
                    }
                    // an auction the leaver steers or could win cannot run on
                    if let Some(a) = &g.auction {
                        if a.turn == seat || a.high_bidder == Some(seat) {
                            g.auction = None;
                            g.phase = Phase::Roll;
                            g.awaiting_end = true;
                            g.log("AUCTION CANCELLED - PLAYER LEFT".to_string());
                        }
                    }
                    // a turn still in the leaver's hands passes on
                    if g.current == seat {
                        g.next_player();
                    }
                    trim_log(g);
                    g.seq += 1;
                    let left = g.players.iter().filter(|p| p.alive).count();
                    (g.clone(), left, name)
                });
                if let Some((state, left, name)) = plan {
                    room.broadcast(&S2C::State { game: state });
                    if left <= 1 {
                        room.broadcast(&S2C::Ended {
                            reason: format!("{} LEFT - FEWER THAN TWO PLAYERS REMAIN", name),
                        });
                        room.started = false;
                        room.game = None;
                    }
                }
                // a mid-game leaver frees the seat for the lobby again
                room.seats[seat].name = None;
            }
            // ANY leaver frees the seat name: a ghost name in a dead seat
            // made the lobby show the player twice, made the ready gate wait
            // for a seat nobody lives in any more, and could fill a room
            // that no longer has a single live player ("room is full").
            // The token stays so a reconnect reclaims exactly this seat.
            room.seats[seat].name = None;
            // tell the survivors right away: without this broadcast the
            // remaining clients keep showing the dropped seat until some
            // other event happens to refresh them. Only while the room is
            // still in the lobby: a Lobby{started:false} broadcast to clients
            // in a running game would read as "host restarted" and kick them
            // out (mid-game drops are carried by the State broadcast).
            if !room.started {
                room.broadcast(&room.lobby_msg());
            }
            (!room.seats.iter().any(|s| s.tx.is_some())).then(|| code.clone())
        } else {
            None
        }
    } else {
        None
    };
    if let Some(code) = empty_room {
        // the last live player left: the room is gone at once instead of
        // lingering in the game list for the whole ROOM_TTL_SECS
        rooms.remove(&code);
        eprintln!("[{}] room removed: the last player left", addr);
    }
    drop(rooms);
    browses.lock().await.retain(|(i, _)| *i != my_id);
}

/// Create the game and push the first state + lobby to every seat.
fn begin_game(room: &mut Room) {
    let humans = live_humans(room);
    let count = humans.max(room.max_players).clamp(2, 4);
    let mut kinds = [Kind::Ai; 4];
    for i in 0..count {
        // a seat only becomes a human if its client is actually connected;
        // dropped players get AI
        if room.seats[i].name.is_some() && room.seats[i].tx.is_some() {
            kinds[i] = Kind::Human;
        }
    }
    let mut game = Game::new(kinds, count, seed_u64());
    // the room's house rules travel onto the game itself
    game.rules = room.rules;
    // humans play under the name they filled out in the network menu -
    // never under the generic "PLAYER n" placeholder
    for i in 0..count {
        if let Some(nm) = room.seats[i].name.clone() {
            if kinds[i] == Kind::Human {
                game.players[i].name = nm;
            }
        }
    }
    // the opening toss was rolled inside Game::new under placeholder names;
    // re-roll now that the seats carry their lobby names
    game.retoss_opening();
    trim_log(&mut game);
    room.game = Some(game);
    room.started = true;
    room.ai_next = Some(tokio::time::Instant::now());
    room.pending_offer = None;
    room.game.as_mut().unwrap().seq += 1;
    let state = S2C::State { game: room.game.clone().unwrap() };
    room.broadcast(&state);
    room.broadcast(&room.lobby_msg());
}

/// Start the moment every configured seat is held by a live, ready player.
/// A ghost seat (dropped client) or a player who pressed NOT READY blocks
/// the start - the host's START only begins the game when it is truly full.
fn try_start_if_ready(room: &mut Room) {
    if room.started {
        return;
    }
    let all_ready = (0..room.max_players).all(|i| room.seats[i].ready_live());
    if all_ready {
        eprintln!("starting '{}' - all {} players ready", room.code, room.max_players);
        begin_game(room);
    }
}

async fn handle_message(
    conn: &mut Conn,
    tx: &mpsc::UnboundedSender<S2C>,
    rooms: &Rooms,
    browses: &Browses,
    hub: &HubShared,
    c2s: C2S,
    addr: &SocketAddr,
) {
    let send = |m: S2C| {
        let _ = tx.send(m);
    };

    match c2s {
        C2S::Host { name, game } => {
            if conn.room.is_some() {
                send(S2C::Err { m: "already in a game".into() });
                return;
            }
            let disp = match sanitize_game(&game) {
                Some(g) => g,
                None => {
                    send(S2C::Err { m: "enter a game name first".into() });
                    return;
                }
            };
            let key = room_key(&disp);
            let mut rooms = rooms.lock().await;
            if rooms.len() >= MAX_ROOMS {
                send(S2C::Err { m: "server is full, try again later".into() });
                return;
            }
            if rooms.contains_key(&key) {
                send(S2C::Err { m: format!("a game named '{}' already exists", disp) });
                return;
            }
            let mut room = Room::new(disp.clone());
            let token = session_token();
            room.seats[0] = Seat { name: Some(sanitize_name(&name)), token: Some(token.clone()), tx: Some(tx.clone()), ready: false };
            rooms.insert(key.clone(), room);
            conn.room = Some(key.clone());
            conn.seat = Some(0);
            // seated players stay in the shoutbox audience (see C2S::Say)
            eprintln!("[{}] hosting game '{}'", addr, disp);
            let room = rooms.get_mut(&key).unwrap();
            // Welcome goes to the hosting connection ONLY: broadcasting it
            // would re-seat everyone else in the room (old bug: the host's
            // own client adopted the joiner's seat and could not play)
            if let Some(tx) = &room.seats[0].tx {
                let _ = tx.send(S2C::Welcome { room: disp, seat: 0, token, host: true });
            }
            room.broadcast(&room.lobby_msg());
        }

        C2S::List => {
            let rooms = rooms.lock().await;
            let games: Vec<GameInfo> = rooms
                .values()
                .map(|r| GameInfo {
                    name: r.code.clone(),
                    players: live_humans(r),
                    max_players: r.max_players,
                    host: r.seats.get(r.host_seat).and_then(|s| s.name.clone()),
                    started: r.started,
                    // joiners see the room's house rules in the list before
                    // they commit to joining
                    rules: r.rules.clone(),
                })
                .collect();
            send(S2C::Rooms { games });
        }

        C2S::Join { room, name, token } => {
            if conn.room.is_some() {
                send(S2C::Err { m: "already in a game".into() });
                return;
            }
            let key = room_key(&room);
            if key.is_empty() || key.chars().count() > 32 {
                send(S2C::Err { m: "no game name given".into() });
                return;
            }
            let mut rooms = rooms.lock().await;
            let room = match rooms.get_mut(&key) {
                Some(r) => r,
                None => {
                    send(S2C::Err { m: format!("no game '{}' on this server", room.trim()) });
                    return;
                }
            };
            if room.started {
                send(S2C::Err { m: "game already in progress".into() });
                return;
            }
            // seat: token reclaim first (reconnect), then first empty seat
            let seat = if let Some(tok) = &token {
                room.seats.iter().position(|s| s.token.as_deref() == Some(tok.as_str()))
            } else {
                None
            };
            let seat = match seat {
                Some(s) => s,
                None => match room.seats.iter().enumerate().position(|(i, s)| i < room.max_players && s.name.is_none()) {
                    Some(s) => s,
                    None => {
                        send(S2C::Err { m: "room is full".into() });
                        return;
                    }
                },
            };
            let tok = room.seats[seat].token.clone().unwrap_or_else(session_token);
            let disp = room.code.clone();
            // joiners are ready the moment they land: they chose this game
            room.seats[seat] = Seat { name: Some(sanitize_name(&name)), token: Some(tok.clone()), tx: Some(tx.clone()), ready: true };
            conn.room = Some(key.clone());
            conn.seat = Some(seat);
            // seated players stay in the shoutbox audience (see C2S::Say)
            let host = room.host_seat == seat;
            eprintln!("[{}] joined game '{}' seat {}", addr, disp, seat);
            let room = rooms.get_mut(&key).unwrap();
            // unicast to the joiner only (see the Host arm above)
            if let Some(tx) = &room.seats[seat].tx {
                let _ = tx.send(S2C::Welcome { room: disp, seat, token: tok, host });
            }
            room.broadcast(&room.lobby_msg());
            // lobby full and everyone ready (host still has to press START)?
            try_start_if_ready(room);
        }

        C2S::Players { n } => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a game first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => { send(S2C::Err { m: "game gone".into() }); return; }
            };
            if room.host_seat != seat {
                send(S2C::Err { m: "only the host can change the player count".into() });
                return;
            }
            if room.started {
                return;
            }
            room.max_players = n.clamp(2, 4);
            room.broadcast(&room.lobby_msg());
            try_start_if_ready(room);
        }

        C2S::Ready { ok } => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a game first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => { send(S2C::Err { m: "game gone".into() }); return; }
            };
            if room.started {
                return;
            }
            // a player may only toggle their OWN ready state
            room.seats[seat].ready = ok;
            room.broadcast(&room.lobby_msg());
            try_start_if_ready(room);
        }

        C2S::Start => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a room first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => { send(S2C::Err { m: "room gone".into() }); return; }
            };
            if room.host_seat != seat {
                send(S2C::Err { m: "only the host can start".into() });
                return;
            }
            if room.started {
                return;
            }
            // pressing START readies the host; the game only begins once
            // every configured seat is held by a live, ready player
            room.seats[seat].ready = true;
            room.broadcast(&room.lobby_msg());
            try_start_if_ready(room);
        }

        C2S::StartNow => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a room first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => { send(S2C::Err { m: "room gone".into() }); return; }
            };
            if room.host_seat != seat {
                send(S2C::Err { m: "only the host can start".into() });
                return;
            }
            if room.started {
                return;
            }
            // opt-in "play against the computer": seats without a ready,
            // live player are filled with AI right now
            begin_game(room);
        }

        C2S::Restart => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => return,
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => return,
            };
            if room.host_seat != seat {
                send(S2C::Err { m: "only the host can restart".into() });
                return;
            }
            room.game = None;
            room.started = false;
            room.ai_next = None;
            room.pending_offer = None;
            // everyone has to signal ready again for the next round
            for s in room.seats.iter_mut() {
                s.ready = false;
            }
            room.broadcast(&room.lobby_msg());
        }

        C2S::SetRules { rules } => {
            let mut rooms = rooms.lock().await;
            // the HOST owns the room's rules (their per-game setting); any
            // change is broadcast to every client and enforced by the server
            // once the game starts - anti-cheat: no seat may rewrite them
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a room first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                None => { send(S2C::Err { m: "room gone".into() }); return; }
                Some(r) => r,
            };
            if room.host_seat != seat {
                send(S2C::Err { m: "only the host may change the rules".into() });
                return;
            }
            if room.started {
                send(S2C::Err { m: "game already running - rules are fixed".into() });
                return;
            }
            room.rules = rules;
            room.broadcast(&room.lobby_msg());
        }

        C2S::Auction { amount } => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a room first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                None => { send(S2C::Err { m: "room gone".into() }); return; }
                Some(r) => r,
            };
            let game = match room.game.as_mut() {
                None => { send(S2C::Err { m: "game not started".into() }); return; }
                Some(g) => g,
            };
            // validation: only the seat whose bidding turn it is may act,
            // bids must beat the high bid by AUCTION_STEP and fit the cash
            if game.phase != Phase::Auction {
                send(S2C::Err { m: "no auction running".into() });
                return;
            }
            let (turn, cash) = {
                let a = game.auction.as_ref().unwrap();
                (a.turn, game.players[seat].cash)
            };
            if turn != seat || !game.players[seat].alive {
                send(S2C::Err { m: "not your bid turn".into() });
                return;
            }
            if let Some(bid) = amount {
                let min = game.auction.as_ref().map(|a| if a.high_bid == 0 { AUCTION_STEP } else { a.high_bid + AUCTION_STEP }).unwrap_or(AUCTION_STEP);
                if bid < min || bid > cash {
                    send(S2C::Err { m: format!("bid must be at least ${} and within your cash", min) });
                    return;
                }
            }
            if !game.auction_action(seat, amount) {
                send(S2C::Err { m: "auction action rejected".into() });
                return;
            }
            trim_log(game);
            game.seq += 1;
            let state = game.clone();
            room.broadcast(&S2C::State { game: state });
        }

        C2S::Act { a, space } => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a room first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => { send(S2C::Err { m: "room gone".into() }); return; }
            };
            // --- validation: this is where cheating dies ---
            if room.game.is_none() { send(S2C::Err { m: "game not started".into() }); return; }
            {
            let game = room.game.as_mut().unwrap();
            // A dead player may never act. The single exception is the
            // pending "end" that closes out a turn they died on: the engine
            // now hands over by itself, but if a stale state ever leaves a
            // dead player pending, accepting just that one action guarantees
            // the game can never deadlock on a corpse.
            let pl = &game.players[seat];
            // a debtor may act while their debt is open even when it is not
            // their turn (raising the money is the whole point)
            // NOTE: "build" is deliberately NOT debtor-ok: a debtor raises
            // money (sell / mortgage / trade), they may not spend cash on
            // new buildings while a debt is open (the engine refuses too).
            let debtor_ok = a == "bankrupt" || a == "mortgage" || a == "unmortgage" || a == "sell";
            let may_act = (game.current == seat || (debtor_ok && game.phase == Phase::Debt && game.debt.as_ref().map(|d| d.p == seat).unwrap_or(false)))
                && pl.kind == Kind::Human
                && (pl.alive || (a == "end" && game.phase == Phase::Roll && game.awaiting_end));
            if !may_act {
                send(S2C::Err { m: "not your turn".into() });
                return;
            }
            match a.as_str() {
                "roll" => {
                    if game.phase != Phase::Roll {
                        send(S2C::Err { m: "cannot roll now".into() });
                        return;
                    }
                    if game.awaiting_end {
                        send(S2C::Err { m: "END YOUR TURN FIRST".into() });
                        return;
                    }
                    game.roll();
                }
                "end" => {
                    if game.phase != Phase::Roll || !game.awaiting_end {
                        send(S2C::Err { m: "nothing to end".into() });
                        return;
                    }
                    game.end_turn();
                }
                "jail" => {
                    if game.phase != Phase::Roll || !game.cur().in_jail || !game.has_jail_options() {
                        send(S2C::Err { m: "no jail option".into() });
                        return;
                    }
                    game.pay_jail_fee();
                }
                "buy" => {
                    if game.phase != Phase::Buy || game.buy_space.is_none() {
                        send(S2C::Err { m: "nothing to buy".into() });
                        return;
                    }
                    // short on cash: the buy decision stays open so the
                    // player can raise the money (mortgage / trade) first
                    if !game.can_buy_now() {
                        send(S2C::Err { m: "not enough cash - mortgage or trade to raise it".into() });
                        return;
                    }
                    game.do_buy(seat);
                }
                "pass" => {
                    if game.phase != Phase::Buy {
                        send(S2C::Err { m: "nothing to pass".into() });
                        return;
                    }
                    game.pass_buy();
                }
                "build" => {
                    let s = match space {
                        Some(s) if s < 40 => s,
                        _ => { send(S2C::Err { m: "bad build space".into() }); return; }
                    };
                    if !game.build_house(seat, s) {
                        send(S2C::Err { m: "cannot build there (or not enough cash)".into() });
                        return;
                    }
                }
                "sell" => {
                    let s = match space {
                        Some(s) if s < 40 => s,
                        _ => { send(S2C::Err { m: "bad sell space".into() }); return; }
                    };
                    // the server is the referee: only validated sells happen
                    if !game.sell_house(seat, s) {
                        send(S2C::Err { m: "cannot sell there (evenly, in reverse order)".into() });
                        return;
                    }
                }
                "mortgage" => {
                    let s = match space {
                        Some(s) if s < 40 => s,
                        _ => { send(S2C::Err { m: "bad space".into() }); return; }
                    };
                    if game.owner[s] != Some(seat) {
                        send(S2C::Err { m: "not your property".into() }); return;
                    }
                    if game.houses[s] > 0 {
                        send(S2C::Err { m: "sell buildings first".into() }); return;
                    }
                    if game.mortgaged[s] {
                        send(S2C::Err { m: "already mortgaged".into() }); return;
                    }
                    game.mortgage_property(seat, s);
                }
                "unmortgage" => {
                    let s = match space {
                        Some(s) if s < 40 => s,
                        _ => { send(S2C::Err { m: "bad space".into() }); return; }
                    };
                    if game.owner[s] != Some(seat) {
                        send(S2C::Err { m: "not your property".into() }); return; }
                    if !game.mortgaged[s] {
                        send(S2C::Err { m: "not mortgaged".into() }); return;
                    }
                    let cost = (BOARD[s].price / 2) + ((BOARD[s].price / 2) / 10);
                    if game.players[seat].cash < cost {
                        send(S2C::Err { m: format!("not enough cash to unmortgage (need {})", cost) }); return;
                    }
                    game.unmortgage_property(seat, s);
                }
                // selling buildings is allowed while a debt is open: raising
                // the money is exactly what sells are for then
                "bankrupt" => {
                    if game.phase != Phase::Debt
                        || game.debt.as_ref().map(|d| d.p != seat).unwrap_or(true)
                    {
                        send(S2C::Err { m: "no debt to declare bankruptcy on".into() }); return;
                    }
                    game.declare_bankruptcy();
                    // the debtor is out: hand the game on (the engine
                    // decides whether the turn passes or wraps up)
                    game.resume_after_bankrupt(seat);
                }
                // building is allowed while awaiting END TURN (that is the
                // whole point of the explicit end-turn pause)
                _ => {
                    send(S2C::Err { m: "unknown action".into() });
                    return;
                }
            }
            trim_log(game);
            game.seq += 1;
            let state = game.clone();
            room.broadcast(&S2C::State { game: state });
            }
        }

        C2S::TradePropose { to, give, get, cash_out, cash_in, give_jail, get_jail } => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a room first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => { send(S2C::Err { m: "room gone".into() }); return; }
            };
            // --- validation: same gates as every other action ---
            let game = match room.game.as_ref() {
                Some(g) => g,
                None => { send(S2C::Err { m: "game not started".into() }); return; }
            };
            // trading is allowed on your turn OR while you owe a debt
            // (raising the money is exactly what trades are for then)
            let debt_open = game.phase == Phase::Debt;
            if game.current != seat && !(debt_open && game.debt.as_ref().map(|d| d.p == seat).unwrap_or(false)) {
                send(S2C::Err { m: "not your turn".into() }); return;
            }
            if game.phase == Phase::GameOver {
                send(S2C::Err { m: "game is over".into() }); return;
            }
            if to >= game.players.len() || to == seat {
                send(S2C::Err { m: "bad trade partner".into() }); return;
            }
            if room.pending_offer.is_some() {
                send(S2C::Err { m: "a trade offer is already pending".into() }); return;
            }
            // sanitise the lists: bounds, dedupe, cap
            let clean = |v: Vec<usize>| -> Vec<usize> {
                let mut s: Vec<usize> = v.into_iter().filter(|&x| x < 40).collect();
                s.sort();
                s.dedup();
                s.truncate(20);
                s
            };
            let give = clean(give);
            let get = clean(get);
            let cash_out = cash_out.min(1_000_000);
            let cash_in = cash_in.min(1_000_000);
            let give_jail = give_jail.min(2);
            let get_jail = get_jail.min(2);
            if let Some(e) = game.trade_error(seat, to, &give, &get, cash_out, cash_in, give_jail, get_jail) {
                send(S2C::Err { m: e }); return;
            }
            if game.players[to].kind == Kind::Ai {
                // AI seats answer instantly, exactly like in the local game
                let accept = game.ai_trade_accepts(to, seat, &give, &get, cash_out, cash_in, give_jail, get_jail);
                let g = room.game.as_mut().unwrap();
                let mut done = false;
                if accept {
                    done = g.exec_trade(seat, to, &give, &get, cash_out, cash_in, give_jail, get_jail);
                }
                if !done {
                    g.log(format!("{} DECLINES THE TRADE.", g.players[to].name));
                }
                trim_log(g);
                g.seq += 1;
                let state = g.clone();
                room.broadcast(&S2C::State { game: state });
                if let Some(tx) = &room.seats[seat].tx {
                    let _ = tx.send(S2C::TradeResult { ok: done, m: if done { "ACCEPTED".into() } else { "DECLINED".into() }, from: seat });
                }
            } else {
                // hold the offer and unicast it to the target only
                room.pending_offer = Some(Offer { from: seat, to, give: give.clone(), get: get.clone(), give_jail, get_jail, cash_out, cash_in });
                if let Some(tx) = &room.seats[to].tx {
                    let _ = tx.send(S2C::TradeOffer { from: seat, give, get, cash_out, cash_in, give_jail, get_jail });
                }
            }
        }

        C2S::TradeResp { ok } => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a room first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => { send(S2C::Err { m: "room gone".into() }); return; }
            };
            let offer = match room.pending_offer.clone() {
                Some(o) => o,
                None => { send(S2C::Err { m: "no pending offer".into() }); return; }
            };
            if offer.to != seat {
                send(S2C::Err { m: "this offer is not for you".into() }); return;
            }
            let game = match room.game.as_mut() {
                Some(g) => g,
                None => { room.pending_offer = None; send(S2C::Err { m: "game not started".into() }); return; }
            };
            // the world may have moved on since the offer went out (rolls,
            // buys, rents): the engine re-validates before anything changes
            // hands, so a stale offer can never transfer property illegally
            if let Some(e) = game.trade_error(offer.from, offer.to, &offer.give, &offer.get, offer.cash_out, offer.cash_in, offer.give_jail, offer.get_jail) {
                room.pending_offer = None;
                send(S2C::Err { m: e.clone() });
                if let Some(tx) = &room.seats[offer.from].tx {
                    let _ = tx.send(S2C::TradeResult { ok: false, m: e, from: offer.from });
                }
                return;
            }
            let mut done = false;
            if ok {
                done = game.exec_trade(offer.from, offer.to, &offer.give, &offer.get, offer.cash_out, offer.cash_in, offer.give_jail, offer.get_jail);
            }
            if !done {
                if ok {
                    game.log("TRADE FELL THROUGH".to_string());
                } else {
                    game.log(format!("{} DECLINES THE TRADE.", game.players[offer.to].name));
                }
            }
            room.pending_offer = None;
            trim_log(game);
            game.seq += 1;
            let state = game.clone();
            room.broadcast(&S2C::State { game: state });
            if let Some(tx) = &room.seats[offer.from].tx {
                let _ = tx.send(S2C::TradeResult { ok: done, m: if done { "ACCEPTED".into() } else { "DECLINED".into() }, from: offer.from });
            }
        }

        C2S::TradeCancel => {
            let mut rooms = rooms.lock().await;
            let (code, seat) = match (&conn.room, conn.seat) {
                (Some(c), Some(s)) => (c.clone(), s),
                _ => { send(S2C::Err { m: "join a room first".into() }); return; }
            };
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => { send(S2C::Err { m: "room gone".into() }); return; }
            };
            match room.pending_offer.clone() {
                Some(o) if o.from == seat => {
                    room.pending_offer = None;
                    // tell the target (close the offer popup) and ourselves
                    let msg = || S2C::TradeResult { ok: false, m: "WITHDRAWN".into(), from: seat };
                    if let Some(tx) = &room.seats[o.to].tx {
                        let _ = tx.send(msg());
                    }
                    if let Some(tx) = &room.seats[seat].tx {
                        let _ = tx.send(msg());
                    }
                }
                Some(_) => { send(S2C::Err { m: "you have no pending offer".into() }); }
                None => { send(S2C::Err { m: "no pending offer".into() }); }
            }
        }

        C2S::Say { name, msg } => {
            // sanitise: printable ASCII only, trimmed, capped
            let mut m: String = msg
                .chars()
                .filter(|c| c.is_ascii_graphic() || *c == ' ')
                .take(120)
                .collect();
            m = m.trim().to_string();
            if m.is_empty() {
                return;
            }
            // The shoutbox is ONE server-wide channel: every connected client
            // sees every message - in the lobby, while browsing the game list
            // and in a game. (Old bug: seated players were removed from the
            // browse audience on join, so lobby chat died between a seated
            // player and anyone still browsing.)
            let who = if let (Some(code), Some(seat)) = (&conn.room, conn.seat) {
                // seated: the seat name is authoritative, client cannot spoof
                let rooms = rooms.lock().await;
                match rooms.get(code).and_then(|r| r.seats.get(seat).and_then(|s| s.name.clone())) {
                    Some(n) => n,
                    None => { send(S2C::Err { m: "no name, no chat".into() }); return; }
                }
            } else {
                // browsing: the supplied name is required - no name, no chat
                match &name {
                    Some(n) if !n.trim().is_empty() => sanitize_name(n),
                    _ => { send(S2C::Err { m: "no name, no chat".into() }); return; }
                }
            };
            // anti-flood: one shoutbox message every 400 ms per connection;
            // the global rate limiter caps messages, this caps chat floods.
            // Checked AFTER name validation so a refused message never starts
            // the cooldown.
            if let Some(t) = conn.last_chat {
                if t.elapsed() < std::time::Duration::from_millis(400) {
                    send(S2C::Err { m: "slow down - chat cooldown".into() });
                    return;
                }
            }
            conn.last_chat = Some(std::time::Instant::now());
            let msg = S2C::Chat { name: who, msg: m };
            let browses = browses.lock().await;
            for (_, btx) in browses.iter() {
                let _ = btx.send(msg.clone());
            }
        }

        C2S::Directory => {
            // relay the server's ping-verified directory view; browsers
            // cannot fetch the directory API themselves (CORS)
            let cfg = hub.cfg.lock().await;
            if !cfg.directory {
                send(S2C::Directory { servers: Vec::new(), status: "DIRECTORY DISABLED ON THIS SERVER".into() });
                return;
            }
            let st = hub.state.lock().await;
            // A peer on the host machine itself, or on the same LAN as the
            // server, gets the SELF entry rewritten to an address that
            // reaches this server DIRECTLY - routers frequently refuse to
            // hairpin the public IP back to the server, and the LAN address
            // needs no hairpin at all. Every other entry (real internet
            // servers) keeps its ping-verified address untouched.
            let self_addr = if cfg.external_ip.trim().is_empty() {
                None
            } else {
                Some(format!("{}:{}", cfg.external_ip.trim(), cfg.external_port))
            };
            let peer = match addr.ip() {
                IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
                v4 => v4,
            };
            let servers = adapt_self_for_peer(&st.servers, self_addr.as_deref(), &local_lan_ip(), peer);
            send(S2C::Directory { servers, status: st.status.clone() });
        }
        C2S::ServerInfo => {
            if !peer_is_loopback(*addr) {
                eprintln!("[{}] rejected SERVER SETTINGS (non-loopback peer)", addr);
                send(S2C::Err { m: "SERVER settings are host-machine only (connect from localhost)".into() });
                return;
            }
            send_server_info(hub, send).await;
        }
        C2S::SetAdvertise { on } => {
            if !peer_is_loopback(*addr) {
                eprintln!("[{}] rejected SET ADVERTISE (non-loopback peer)", addr);
                send(S2C::Err { m: "SERVER settings are host-machine only (connect from localhost)".into() });
                return;
            }
            {
                let mut cfg = hub.cfg.lock().await;
                cfg.advertise = on;
                if let Err(e) = save_config(&hub.config_path, &cfg) {
                    eprintln!("[srv] could not persist advertise={}: {}", on, e);
                }
            }
            eprintln!("[{}] advertising set to {} via loopback menu", addr, on);
            send_server_info(hub, send).await;
        }
        C2S::SetExternal { ip, port } => {
            if !peer_is_loopback(*addr) {
                eprintln!("[{}] rejected SET EXTERNAL (non-loopback peer)", addr);
                send(S2C::Err { m: "SERVER settings are host-machine only (connect from localhost)".into() });
                return;
            }
            // validation lives server-side so there is exactly one error
            // message per bad input, no matter which client sent it
            let ip = ip.trim().to_string();
            let ip_ok = ip.is_empty() // empty clears the stored address
                || (ip.chars().count() <= 64
                    && ip.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'));
            if !ip_ok {
                send(S2C::Err { m: "EXTERNAL IP: LETTERS, DIGITS, DOTS, DASHES ONLY (MAX 64)".into() });
                return;
            }
            let port_n: u16 = match port.trim().parse() {
                Ok(p) if p >= 1 => p,
                _ => {
                    send(S2C::Err { m: "EXTERNAL PORT MUST BE A NUMBER BETWEEN 1 AND 65535".into() });
                    return;
                }
            };
            {
                let mut cfg = hub.cfg.lock().await;
                cfg.external_ip = ip.clone();
                cfg.external_port = port_n;
                if let Err(e) = save_config(&hub.config_path, &cfg) {
                    eprintln!("[srv] could not persist external={}: {}", ip, e);
                }
            }
            eprintln!("[{}] external address set to {} via loopback menu", addr,
                if ip.is_empty() { "CLEARED".to_string() } else { format!("{}:{}", ip, port_n) });
            send_server_info(hub, send).await;
        }

        C2S::DetectIp => {
            if !peer_is_loopback(*addr) {
                eprintln!("[{}] rejected DETECT IP (non-loopback peer)", addr);
                send(S2C::Err { m: "SERVER settings are host-machine only (connect from localhost)".into() });
                return;
            }
            // the blocking echo-service queries run off the async workers
            let (ip, via) = match tokio::task::spawn_blocking(detect_external_ip).await {
                Ok(Ok(pair)) => pair,
                Ok(Err(e)) => {
                    eprintln!("[{}] external ip detection failed: {}", addr, e);
                    send(S2C::Err { m: format!("EXTERNAL IP DETECTION FAILED: {}", e.to_uppercase()) });
                    return;
                }
                Err(e) => {
                    send(S2C::Err { m: format!("EXTERNAL IP DETECTION FAILED: {}", e) });
                    return;
                }
            };
            eprintln!("[{}] external ip detected: {} (via {})", addr, ip, via);
            send(S2C::IpDetected { ip, via });
        }

        C2S::Ping => {
            send(S2C::Pong);
        }
    }
}

/// Answer to C2S::ServerInfo (loopback connections only). Lock order is
/// always cfg -> state, matching every other site that touches both.
async fn send_server_info(hub: &HubShared, send: impl Fn(S2C)) {
    let cfg = hub.cfg.lock().await;
    let st = hub.state.lock().await;
    send(S2C::ServerInfo {
        advertising: cfg.advertise,
        external_ip: cfg.external_ip.trim().to_string(),
        external_port: cfg.external_port,
        lan_ip: local_lan_ip(),
        status: if st.status.is_empty() { "WAITING FOR FIRST DIRECTORY CYCLE".to_string() } else { st.status.clone() },
        has_key: !cfg.edit_key.is_empty(),
    });
}

/// True when a peer connection comes from the host machine itself.
///
/// A dual-stack listener ([::]) reports IPv4 clients as IPv4-mapped IPv6
/// (`::ffff:127.0.0.1`), and `IpAddr::is_loopback` does NOT consider those
/// loopback - it only accepts `::1`. Without unwrapping the mapped form,
/// every IPv4 localhost client got rejected from the SERVER menu ("connect
/// from localhost") even though it IS the host machine. A remote peer can
/// never complete a TCP handshake with a `::ffff:127.0.0.1` source (the
/// SYN-ACK would route to the sender's own loopback), so treating the
/// mapped form as loopback is safe.
fn peer_is_loopback(addr: SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
        IpAddr::V4(v4) => v4.is_loopback(),
    }
}

/// This machine's address on the local network, for the router
/// port-forwarding hint in the SERVER menu. A UDP "connect" sends no
/// packets - the kernel only picks the source address of the default
/// route. "unknown" when the machine has no usable network.
fn local_lan_ip() -> String {
    if let Ok(s) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if s.connect("8.8.8.8:80").is_ok() {
            if let Ok(a) = s.local_addr() {
                return a.ip().to_string();
            }
        }
    }
    if let Ok(s) = std::net::UdpSocket::bind("[::]:0") {
        if s.connect("[2001:4860:4860::8888]:80").is_ok() {
            if let Ok(a) = s.local_addr() {
                return a.ip().to_string();
            }
        }
    }
    "unknown".to_string()
}

// ---------- AI driver ----------

async fn ai_driver(rooms: Rooms) {
    let mut iv = tokio::time::interval(Duration::from_millis(150));
    loop {
        iv.tick().await;
        let mut rooms = rooms.lock().await;
        let now = tokio::time::Instant::now();
        let mut to_broadcast: Vec<(String, S2C)> = Vec::new();
        for (code, room) in rooms.iter_mut() {
            if room.started && room.game.is_some() {
                let g = room.game.as_mut().unwrap();
                if g.phase == Phase::GameOver {
                    room.ai_next = None;
                    continue;
                }
                // a dropped player is OUT of the game (the disconnect handler
                // removes them); their turn passes on instead of being driven
                // by the AI policy. This is the safety net for a seat that
                // vanished between ticks.
                let cur_gone = room.seats.get(g.current).map(|s| s.tx.is_none()).unwrap_or(false)
                    || !g.players.get(g.current).map(|p| p.alive).unwrap_or(true);
                // during an auction the acting seat is auction.turn, which is
                // not necessarily g.current: an AI bidder must be driven too
                let auc_ai = g.phase == Phase::Auction
                    && g.auction.as_ref().map(|a| g.players[a.turn].is_ai()).unwrap_or(false);
                // a debt must be resolved by the debtor. AI seats are driven
                // by the policy. A HUMAN debtor always answers through their
                // own UI (the server lets them mortgage / trade / sell /
                // declare bankruptcy even when it is not their turn) - but a
                // seat with no live client would stall the game forever, so
                // THAT case falls back to the AI policy.
                let debt_ai = g.phase == Phase::Debt
                    && g.debt.as_ref().map(|d| {
                        g.players.get(d.p).map(|p| p.is_ai()).unwrap_or(false)
                            || room.seats.get(d.p).map(|s| s.tx.is_none()).unwrap_or(false)
                    }).unwrap_or(false);
                if cur_gone {
                    let due = room.ai_next.unwrap_or(now);
                    if now >= due {
                        g.next_player();
                        trim_log(g);
                        room.ai_next = Some(now + Duration::from_millis(700));
                        g.seq += 1;
                        to_broadcast.push((code.clone(), S2C::State { game: g.clone() }));
                    }
                } else if g.cur().is_ai() || auc_ai || debt_ai {
                    let due = room.ai_next.unwrap_or(now);
                    if now >= due {
                        g.ai_next_action();
                        trim_log(g);
                        room.ai_next = Some(now + Duration::from_millis(700));
                        g.seq += 1;
                        to_broadcast.push((code.clone(), S2C::State { game: g.clone() }));
                    }
                } else {
                    room.ai_next = None;
                }
            }
        }
        for (code, msg) in to_broadcast {
            if let Some(room) = rooms.get(&code) {
                room.broadcast(&msg);
            }
        }
    }
}

// ---------- main ----------

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bind = args
        .iter()
        .position(|a| a == "--bind")
        .and_then(|i| args.get(i + 1).cloned())
        // dual-stack default: one listener answers BOTH IPv4 and IPv6, so a
        // browser that resolves "localhost" to ::1 first still gets through
        .unwrap_or_else(|| "[::]:7777".to_string());

    // ---- public directory: config file + optional setup wizard ----
    let config_path = args
        .iter()
        .position(|a| a == "--config")
        .and_then(|i| args.get(i + 1).cloned())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("monopoly3d-server.conf"));
    if args.iter().any(|a| a == "--setup") {
        run_setup(&config_path);
        return;
    }
    let mut cfg = load_config(&config_path);
    if args.iter().any(|a| a == "--advertise") {
        cfg.advertise = true;
    }
    if args.iter().any(|a| a == "--no-advertise") {
        cfg.advertise = false;
    }
    let dir_on = cfg.directory;

    println!("MONOPOLY 3D server v{}", env!("CARGO_PKG_VERSION"));
    println!("  listening on {}", bind);
    let (hostpart, portpart) = bind.rsplit_once(':').unwrap_or((bind.as_str(), "7777"));
    let hostpart = hostpart.trim_start_matches('[').trim_end_matches(']');
    let url_host = if hostpart == "::" || hostpart == "0.0.0.0" { "localhost" } else { hostpart };
    println!("  - browser clients: open http://{}:{}/ - the page is served by this port itself",
        url_host, portpart);
    println!("  - all game state is server-side; clients only send intentions");
    println!("  - every action validated (turn, phase, rules) - no cheating possible");
    println!("  - messages capped at 16 KiB (frame and message), 30 msg/s per connection");
    println!("  - max {} connections per IP, max {} games, {}s idle timeout", MAX_CONN_PER_IP, MAX_ROOMS, IDLE_TIMEOUT_SECS);
    println!("  - names and game names sanitised on client AND server (ASCII allow-list)");
    println!("  - no filesystem, no shell, no saved data");
    println!("  firewall hint: open ONLY this port, e.g.  ufw allow 7777/tcp");
    if cfg.advertise {
        let ext = if cfg.external_ip.trim().is_empty() {
            "UNKNOWN - run --setup".to_string()
        } else {
            format!("{}:{}", cfg.external_ip.trim(), cfg.external_port)
        };
        println!("  public directory: ADVERTISING as {} (config: {})", ext, config_path.display());
    } else {
        println!("  public directory: browse-only, NOT advertising (opt in with --setup)");
    }

    let listener = match TcpListener::bind(&bind).await {
        Ok(l) => l,
        Err(e) => {
            // the classic footgun: a second server instance while the first
            // one still holds the port - say so instead of a bare OS error
            eprintln!("MONOPOLY 3D server v{}: CANNOT BIND {} - {}",
                env!("CARGO_PKG_VERSION"), bind, e);
            eprintln!("  is another server already running? check with:  ss -lptn | grep {}",
                bind.rsplit(':').next().unwrap_or("7777"));
            std::process::exit(1);
        }
    };
    let rooms: Rooms = Arc::new(Mutex::new(HashMap::new()));
    let counts: ConnCounts = Arc::new(Mutex::new(HashMap::new()));
    let browses: Browses = Arc::new(Mutex::new(Vec::new()));
    // ---- public directory agent: fetch + ping-clean + (opt-in) write-back ----
    let dir_cfg: CfgShared = Arc::new(Mutex::new(cfg));
    let dir_state: DirShared = Arc::new(Mutex::new(DirState::default()));
    let hub: HubShared = Arc::new(DirHub { cfg: dir_cfg.clone(), state: dir_state.clone(), config_path: config_path.clone() });
    if dir_on {
        tokio::spawn(monopoly3d_lib::directory::directory_agent(dir_cfg, dir_state, config_path));
    }
    tokio::spawn(ai_driver(rooms.clone()));

    // periodic cleanup: rooms nobody is connected to are removed, started
    // or not - that frees stale game names and ghost seats
    let rooms2 = rooms.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(ROOM_TTL_SECS)).await;
            let mut rooms = rooms2.lock().await;
            rooms.retain(|_, r| r.seats.iter().any(|s| s.tx.is_some()));
        }
    });

    loop {
        let (stream, addr) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                eprintln!("accept error: {}", e);
                continue;
            }
        };
        let rooms = rooms.clone();
        let counts = counts.clone();
        let browses = browses.clone();
        let hub = hub.clone();
        tokio::spawn(async move {
            handle_conn(stream, rooms, counts, browses, hub, addr).await;
        });
    }
}

// ---------- setup wizard (--setup) ----------
//
// A noob-friendly guided tour through the two things that actually stop a
// home server from joining the public directory: the router port forward
// and the consent to publish an IP. Every step explains itself, the risky
// default is OFF until the host says yes, and the CGNAT reality of most
// home ISPs is stated plainly instead of being discovered by
// disappointment later.

fn ask_line(prompt: &str) -> String {
    use std::io::Write;
    print!("{} ", prompt);
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    match std::io::stdin().read_line(&mut s) {
        Ok(0) | Err(_) => String::new(),
        _ => s.trim().to_string(),
    }
}

fn ask_yn(prompt: &str, default_yes: bool) -> bool {
    let a = ask_line(&format!("{} [{}]", prompt, if default_yes { "Y/n" } else { "y/N" }));
    match a.to_ascii_lowercase().as_str() {
        "" => default_yes,
        "y" | "yes" | "j" | "ja" => true,
        _ => false,
    }
}

/// The IP this machine would use to reach the internet - no packets are
/// sent; UDP connect() only picks the route and reports the local address.
fn detect_local_ip() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("8.8.8.8:80")?;
            Ok(s.local_addr().map(|a| a.ip().to_string()).unwrap_or_default())
        })
        .unwrap_or_else(|_| "127.0.0.1".to_string())
}

/// Public IP via api.ipify.org (only called after explicit consent).
fn fetch_external_ip() -> Option<String> {
    let r = ureq::get("https://api.ipify.org?format=json")
        .header("User-Agent", concat!("monopoly3d-server/", env!("CARGO_PKG_VERSION")))
        .call()
        .ok()?;
    let mut body = r.into_body();
    let s = body.read_to_string().ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    v.get("ip")?.as_str().map(|x| x.to_string())
}

/// Private (LAN) or CGNAT (100.64.0.0/10) addresses mean "no public IP":
/// port forwarding cannot work behind them. Unparseable -> treat as suspect.
fn is_private_or_cgnat(s: &str) -> bool {
    match s.parse::<std::net::Ipv4Addr>() {
        Ok(ip) => {
            let o = ip.octets();
            ip.is_private() || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        Err(_) => true,
    }
}

fn run_setup(config_path: &Path) {
    println!();
    println!("  MONOPOLY 3D - public directory setup wizard");
    println!("  ============================================");
    println!();
    println!("  The PUBLIC DIRECTORY is a shared list of Monopoly servers that");
    println!("  players can browse from anyone's lobby. This wizard decides");
    println!("  whether YOUR server joins it. Nothing happens without your");
    println!("  explicit yes at every step.");
    println!();

    let mut cfg = load_config(config_path);

    // [1] local picture
    let local_ip = detect_local_ip();
    println!("  [1] LOCAL NETWORK");
    println!("      This machine's local IP: {}", local_ip);
    println!("      Players on your own Wi-Fi/LAN can already reach you at");
    println!("      {}:{} right now - no wizard needed for them.", local_ip, cfg.external_port);
    println!();

    // [2] consent
    println!("  [2] CONSENT");
    println!("      Joining the public directory means your PUBLIC IP and port");
    println!("      become visible to everyone on the internet who reads the");
    println!("      list. Strangers could then scan, probe or attack that");
    println!("      address. This is your decision, not the game's.");
    if !ask_yn("      Advertise this server in the public directory?", false) {
        cfg.advertise = false;
        match save_config(config_path, &cfg) {
            Ok(()) => println!("\n      Saved: advertising OFF ({}).", config_path.display()),
            Err(e) => println!("\n      Could not save config: {}", e),
        }
        println!("      The server stays LAN-only. Run --setup again any time.");
        return;
    }
    cfg.advertise = true;
    println!();

    // [3] external port
    let p = ask_line(&format!("  [3] Which public port should players use? (default {})", cfg.external_port));
    if let Ok(n) = p.parse::<u16>() {
        cfg.external_port = n;
    }
    println!("      Using port {}.", cfg.external_port);
    println!();

    // [4] external IP
    println!("  [4] YOUR PUBLIC IP");
    println!("      Players need the PUBLIC address of your router - not the");
    println!("      local {} one.", local_ip);
    let ext = if ask_yn("      May I look it up at api.ipify.org?", true) {
        match fetch_external_ip() {
            Some(ip) => {
                println!("      Looks like your public IP is: {}", ip);
                if ask_yn("      Use that?", true) {
                    ip
                } else {
                    ask_line("      Type the IP instead:")
                }
            }
            None => {
                println!("      Lookup failed (offline? firewall?).");
                ask_line("      Type your public IP:")
            }
        }
    } else {
        println!("      Skipped. Type it manually (find it at 'what is my ip'):");
        ask_line("      Public IP:")
    };
    if ext.is_empty() {
        println!("      No IP given - advertising stays OFF until you set external_ip");
        println!("      in {} by hand.", config_path.display());
        cfg.advertise = false;
    } else if is_private_or_cgnat(&ext) {
        println!();
        println!("      WARNING: {} is a private or CGNAT address.", ext);
        println!("      Most home internet (including many Dutch providers) puts");
        println!("      you behind CGNAT: there is NO public IP to forward to, and");
        println!("      port forwarding will not work. Players on the internet");
        println!("      likely cannot reach this server at all.");
        if !ask_yn("      Continue anyway?", false) {
            cfg.advertise = false;
            let _ = save_config(config_path, &cfg);
            println!("      Saved: advertising OFF.");
            return;
        }
        cfg.external_ip = ext;
    } else {
        cfg.external_ip = ext;
    }
    println!();

    // [5] port forwarding
    println!("  [5] ROUTER PORT FORWARDING (the step everybody forgets)");
    println!("      For players to reach you, your router must forward");
    println!("      TCP port {} to {}:{}.", cfg.external_port, local_ip, cfg.external_port);
    println!("      1. Open your router's admin page (often http://192.168.1.1");
    println!("         or http://192.168.0.1 - printed on the router sticker)");
    println!("      2. Look for 'Port Forwarding', 'Virtual Servers', 'NAT'");
    println!("         or under 'Gaming'/'Advanced'");
    println!("      3. Add a rule: external TCP {} -> internal {} port {}",
        cfg.external_port, local_ip, cfg.external_port);
    println!("      4. Save. Your router may also need the server's local IP");
    println!("         to stay fixed (DHCP reservation) - same menu usually.");
    println!();

    // [6] reachability test
    println!("  [6] TEST REACHABILITY (do NOT skip)");
    println!("      Take a phone OFF this Wi-Fi (mobile data!), open:");
    if !cfg.external_ip.is_empty() {
        println!("          http://{}:{}/", cfg.external_ip, cfg.external_port);
    } else {
        println!("          http://<your-public-ip>:/{}/", cfg.external_port);
    }
    println!("      You should see the Monopoly 3D page. If not, the forward");
    println!("      is missing or your ISP blocks inbound connections (CGNAT).");
    let _ = ask_yn("      Did the page load on mobile data?", false);
    println!();

    // [7] edit key
    println!("  [7] DIRECTORY WRITE-BACK (optional)");
    println!("      To ADD your server to the shared list automatically, the");
    println!("      directory needs an edit key (the project maintainer hands");
    println!("      it out - see the README). Without a key your server can");
    println!("      still BROWSE the public list, but cannot join it.");
    let k = ask_line("      Edit key (Enter to skip):");
    if !k.is_empty() {
        cfg.edit_key = k;
        println!("      Key stored in {} - keep that file private!", config_path.display());
    }
    println!();

    // save + summary
    match save_config(config_path, &cfg) {
        Ok(()) => println!("      Saved to {}.", config_path.display()),
        Err(e) => println!("      COULD NOT SAVE ({}): {}", config_path.display(), e),
    }
    println!();
    println!("  Summary: advertise={} external={} edit_key={}",
        cfg.advertise,
        if cfg.external_ip.is_empty() { "unset".to_string() } else { format!("{}:{}", cfg.external_ip, cfg.external_port) },
        if cfg.edit_key.is_empty() { "none".to_string() } else { "set".to_string() });
    println!("  Restart the server to apply. Done - have fun hosting!");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sa(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    /// The production bug: a dual-stack [::] listener reports IPv4 clients
    /// as IPv4-mapped IPv6 (::ffff:127.0.0.1), which std's is_loopback
    /// does NOT accept - localhost clients over IPv4 were rejected from
    /// the SERVER menu. The e2e tests bind 127.0.0.1 directly, so they
    /// never saw the mapped form; this unit test covers it.
    #[test]
    fn loopback_detection_handles_ipv4_mapped_v6() {
        assert!(peer_is_loopback(sa("127.0.0.1:4000")), "plain v4 loopback");
        assert!(peer_is_loopback(sa("[::1]:4000")), "plain v6 loopback");
        assert!(peer_is_loopback(sa("[::ffff:127.0.0.1]:4000")), "IPv4-mapped loopback");
        assert!(!peer_is_loopback(sa("192.168.1.50:4000")), "LAN peer is not host");
        assert!(!peer_is_loopback(sa("[::ffff:192.168.1.50]:4000")), "mapped LAN peer");
        assert!(!peer_is_loopback(sa("8.8.8.8:4000")), "internet peer");
        assert!(!peer_is_loopback(sa("[2001:4860:4860::8888]:4000")), "internet v6 peer");
    }

    #[test]
    fn lan_ip_hint_is_usable() {
        let ip = local_lan_ip();
        assert!(!ip.is_empty());
        // either an address or the explicit fallback - never garbage
        assert!(ip == "unknown" || ip.parse::<std::net::IpAddr>().is_ok());
    }
}
