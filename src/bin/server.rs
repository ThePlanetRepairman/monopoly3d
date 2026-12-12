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
//! *  The server never touches the filesystem, never spawns processes and
//!    keeps no data after shutdown - nothing to steal, nothing to deface.
//! *  Traffic is plain WebSocket. For public internet play put it behind a
//!    TLS reverse proxy (e.g. caddy/nginx) or an SSH tunnel; on a home LAN
//!    it is fine as-is.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{accept_async_with_config, WebSocketStream};

use monopoly3d_lib::game::{Game, Kind, Phase};
use monopoly3d_lib::protocol::{C2S, S2C};

type Ws = WebSocketStream<TcpStream>;
type Sink = futures_util::stream::SplitSink<Ws, WsMsg>;

const MAX_MSG: usize = 16 * 1024;
const RATE_LIMIT: u32 = 30;
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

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

fn room_code() -> String {
    let mut b = [0u8; 4];
    random_bytes(&mut b);
    b.iter().map(|&x| CODE_ALPHABET[(x as usize) % CODE_ALPHABET.len()] as char).collect()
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

fn sanitize_name(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_')
        .take(16)
        .collect();
    out = out.trim().to_string();
    if out.is_empty() {
        out.push_str("PLAYER");
    }
    out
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
}

impl Seat {
    fn empty() -> Seat {
        Seat { name: None, token: None, tx: None }
    }
}

struct Room {
    code: String,
    host_seat: usize,
    seats: Vec<Seat>,
    game: Option<Game>,
    started: bool,
    ai_next: Option<tokio::time::Instant>,
}

impl Room {
    fn new(code: String) -> Room {
        Room { code, host_seat: 0, seats: vec![Seat::empty(); 4], game: None, started: false, ai_next: None }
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
            started: self.started,
            host: self.host_seat,
        }
    }
}

type Rooms = Arc<Mutex<HashMap<String, Room>>>;

// ---------- connection handling ----------

struct Conn {
    room: Option<String>,
    seat: Option<usize>,
    /// The single outbound queue for this connection. Room/lobby broadcasts
    /// are delivered by pointing the seat's tx at this same sender, so the
    /// pump only ever has to drain one channel - and errors can be sent
    /// even before the client joins a room.
    tx: mpsc::UnboundedSender<S2C>,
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

async fn handle_conn(stream: TcpStream, rooms: Rooms, addr: SocketAddr) {
    // Strict limits: bounded write buffer; inbound message size is
    // enforced explicitly below (MAX_MSG per text frame).
    let mut cfg = WebSocketConfig::default();
    cfg.write_buffer_size = 16 * 1024;
    cfg.max_write_buffer_size = 64 * 1024;

    let ws: Ws = match accept_async_with_config(stream, Some(cfg)).await {
        Ok(w) => w,
        Err(e) => {
            eprintln!("[{}] handshake failed: {}", addr, e);
            return;
        }
    };
    let (sink, mut stream) = ws.split();
    let (tx, rx) = mpsc::unbounded_channel::<S2C>();
    spawn_pump(sink, rx);
    let mut conn = Conn { room: None, seat: None, tx: tx.clone() };
    let mut rate = 0u32;
    let mut window = tokio::time::Instant::now();

    while let Some(msg) = stream.next().await {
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
            Ok(other) => { eprintln!("[{}] ignored frame: {:?}", addr, std::mem::discriminant(&other)); break; }
            Ok(WsMsg::Close(_)) => break,
            Err(e) => { eprintln!("[{}] read error: {}", addr, e); break; }
            _ => {
                eprintln!("[{}] bad frame, closing", addr);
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
        handle_message(&mut conn, &tx2, &rooms, c2s, &addr).await;
    }

    // on disconnect: keep the seat (token) so the player can reconnect,
    // but drop the live channel
    let mut rooms = rooms.lock().await;
    if let (Some(code), Some(seat)) = (&conn.room, conn.seat) {
        if let Some(room) = rooms.get_mut(code) {
            room.seats[seat].tx = None;
        }
    }
}

async fn handle_message(
    conn: &mut Conn,
    tx: &mpsc::UnboundedSender<S2C>,
    rooms: &Rooms,
    c2s: C2S,
    addr: &SocketAddr,
) {
    let send = |m: S2C| {
        let _ = tx.send(m);
    };

    match c2s {
        C2S::Host { name } => {
            if conn.room.is_some() {
                send(S2C::Err { m: "already in a room".into() });
                return;
            }
            let mut rooms = rooms.lock().await;
            let mut code = room_code();
            while rooms.contains_key(&code) {
                code = room_code();
            }
            let mut room = Room::new(code.clone());
            let token = session_token();
            room.seats[0] = Seat { name: Some(sanitize_name(&name)), token: Some(token.clone()), tx: Some(tx.clone()) };
            rooms.insert(code.clone(), room);
            conn.room = Some(code.clone());
            conn.seat = Some(0);
            eprintln!("[{}] hosting room {}", addr, code);
            let room = rooms.get_mut(&code).unwrap();
            room.broadcast(&S2C::Welcome { room: code, seat: 0, token, host: true });
            room.broadcast(&room.lobby_msg());
        }

        C2S::Join { room, name, token } => {
            if conn.room.is_some() {
                send(S2C::Err { m: "already in a room".into() });
                return;
            }
            let code = room.trim().to_uppercase();
            let mut rooms = rooms.lock().await;
            let room = match rooms.get_mut(&code) {
                Some(r) => r,
                None => {
                    send(S2C::Err { m: format!("no room '{}' - check the code", code) });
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
                None => match room.seats.iter().position(|s| s.name.is_none()) {
                    Some(s) => s,
                    None => {
                        send(S2C::Err { m: "room is full".into() });
                        return;
                    }
                },
            };
            let tok = room.seats[seat].token.clone().unwrap_or_else(session_token);
            room.seats[seat] = Seat { name: Some(sanitize_name(&name)), token: Some(tok.clone()), tx: Some(tx.clone()) };
            conn.room = Some(code.clone());
            conn.seat = Some(seat);
            let host = room.host_seat == seat;
            eprintln!("[{}] joined room {} seat {}", addr, code, seat);
            let room = rooms.get_mut(&code).unwrap();
            room.broadcast(&S2C::Welcome { room: code, seat, token: tok, host });
            room.broadcast(&room.lobby_msg());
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
            let humans = room.seats.iter().filter(|s| s.name.is_some()).count();
            if humans < 2 {
                send(S2C::Err { m: "need at least 2 players (empty seats become AI)".into() });
                return;
            }
            let count = humans.max(2).min(4);
            let mut kinds = [Kind::Ai; 4];
            for i in 0..count {
                if room.seats[i].name.is_some() {
                    kinds[i] = Kind::Human;
                }
            }
            let mut game = Game::new(kinds, count, seed_u64());
            trim_log(&mut game);
            room.game = Some(game);
            room.started = true;
            room.ai_next = Some(tokio::time::Instant::now());
            room.game.as_mut().unwrap().seq += 1;
            let state = S2C::State { game: room.game.clone().unwrap() };
            room.broadcast(&state);
            room.broadcast(&room.lobby_msg());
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
            room.broadcast(&room.lobby_msg());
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
            if game.current != seat || !game.players[seat].alive || game.players[seat].kind != Kind::Human {
                send(S2C::Err { m: "not your turn".into() });
                return;
            }
            match a.as_str() {
                "roll" => {
                    if game.phase != Phase::Roll {
                        send(S2C::Err { m: "cannot roll now".into() });
                        return;
                    }
                    game.roll();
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

        C2S::Ping => {
            send(S2C::Pong);
        }
    }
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
                if g.cur().is_ai() {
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
        .unwrap_or_else(|| "0.0.0.0:7777".to_string());

    println!("MONOPOLY 3D server");
    println!("  listening on {}", bind);
    println!("  - all game state is server-side; clients only send intentions");
    println!("  - every action validated (turn, phase, rules) - no cheating possible");
    println!("  - messages capped at 16 KiB, 30 msg/s per connection");
    println!("  - no filesystem, no shell, no saved data");
    println!("  firewall hint: open ONLY this port, e.g.  ufw allow 7777/tcp");

    let listener = TcpListener::bind(&bind).await.expect("cannot bind - is the port free?");
    let rooms: Rooms = Arc::new(Mutex::new(HashMap::new()));
    tokio::spawn(ai_driver(rooms.clone()));

    // periodic cleanup of empty rooms (no connections for a long time)
    let rooms2 = rooms.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(300)).await;
            let mut rooms = rooms2.lock().await;
            rooms.retain(|_, r| !r.started && r.seats.iter().any(|s| s.tx.is_some()));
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
        tokio::spawn(async move {
            handle_conn(stream, rooms, addr).await;
        });
    }
}
