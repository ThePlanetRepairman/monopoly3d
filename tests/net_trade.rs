//! End-to-end test for NETWORK trading and mortgaging: starts the real
//! server, seats two human players, plays turns until both own property,
//! then exercises the full offer lifecycle (withdraw, accept), the
//! mortgage/unmortgage actions and the server's rejection paths.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMsg};

use monopoly3d_lib::game::{BOARD, Game, Phase};
use monopoly3d_lib::protocol::{C2S, S2C};

fn text(m: &C2S) -> WsMsg {
    WsMsg::Text(serde_json::to_string(m).unwrap().into())
}

/// Kills the test server even when the test panics - no orphans.
struct ServerGuard(std::process::Child);
impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

type Stream = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
>;

async fn read_s2c(stream: &mut Stream) -> Option<S2C> {
    loop {
        match stream.next().await {
            Some(Ok(WsMsg::Text(t))) => {
                if let Ok(m) = serde_json::from_str::<S2C>(&t) {
                    return Some(m);
                }
            }
            Some(Ok(WsMsg::Close(_))) | None => return None,
            _ => {}
        }
    }
}

async fn expect(stream: &mut Stream, what: &str) -> S2C {
    match tokio::time::timeout(Duration::from_secs(30), read_s2c(stream)).await {
        Ok(Some(m)) => m,
        Ok(None) => panic!("stream closed while waiting for {}", what),
        Err(_) => panic!("timeout waiting for {}", what),
    }
}

/// Next State NEWER than `mark`, skipping everything else (capped).
/// Duplicate/stale copies left in the queue by the driver loop would
/// otherwise satisfy the wait with pre-action data.
async fn expect_state(stream: &mut Stream, what: &str, mark: u64) -> Game {
    for _ in 0..60 {
        if let S2C::State { game } = expect(stream, what).await {
            if game.seq > mark {
                return game;
            }
        }
    }
    panic!("no fresh State while waiting for {}", what);
}

/// Next TradeOffer, skipping State broadcasts (capped).
async fn expect_offer(stream: &mut Stream, what: &str) -> S2C {
    for _ in 0..60 {
        let m = expect(stream, what).await;
        if matches!(m, S2C::TradeOffer { .. }) {
            return m;
        }
    }
    panic!("no TradeOffer while waiting for {}", what);
}

/// Next TradeResult, skipping State broadcasts (capped).
async fn expect_result(stream: &mut Stream, what: &str) -> S2C {
    for _ in 0..60 {
        let m = expect(stream, what).await;
        if matches!(m, S2C::TradeResult { .. }) {
            return m;
        }
    }
    panic!("no TradeResult while waiting for {}", what);
}

/// Next Err, skipping State/other traffic (capped).
async fn expect_err(stream: &mut Stream, what: &str) -> String {
    for _ in 0..60 {
        let m = expect(stream, what).await;
        if let S2C::Err { m } = m {
            return m;
        }
    }
    panic!("no Err while waiting for {}", what);
}

fn owns(g: &Game, p: usize) -> bool {
    g.owner.iter().any(|&o| o == Some(p))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn network_trade_and_mortgage() {
    // port range disjoint from tests/e2e.rs so both can run in parallel
    let port = 44000 + (std::process::id() % 16000) as u16;
    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port)])
        .env("MONOPOLY_SEED", "42")
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_net_trade.log").unwrap())
        .spawn()
        .unwrap());

    let url = format!("ws://127.0.0.1:{}", port);
    let (_, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };

    // --- host + joiner, then START (joiner is ready on arrival) ---
    let (mut a, _) = connect_async(&url).await.unwrap();
    a.send(text(&C2S::Host { name: "ALICE".into(), game: "Trade Test".into() })).await.unwrap();
    let room = match read_s2c(&mut a).await {
        Some(S2C::Welcome { room, .. }) => room,
        other => panic!("expected welcome, got {}", serde_json::to_string(&other).unwrap()),
    };
    let (mut b, _) = connect_async(&url).await.unwrap();
    b.send(text(&C2S::Join { room: room.clone(), name: "BOB".into(), token: None })).await.unwrap();
    match read_s2c(&mut b).await {
        Some(S2C::Welcome { seat: 1, .. }) => {}
        other => panic!("joiner welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }
    a.send(text(&C2S::Start)).await.unwrap();
    // let the started state flow to both clients (driver picks it up)

    // --- driver: play turns until both own property and it is seat 0's
    // fresh turn (phase Roll, not awaiting end). No building: houses would
    // block the mortgage tests. ---
    let mut latest: Option<Game> = None;
    let mut last_seq_a: u64 = 0;
    let mut last_seq_b: u64 = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    let mut steps = 0u32;
    let mut done = false;
    while !done && steps < 60000 && tokio::time::Instant::now() < deadline {
        steps += 1;
        tokio::select! {
            m = read_s2c(&mut a) => {
                if let Some(S2C::State { game }) = m {
                    latest = Some(game.clone());
                    if owns(&game, 0) && owns(&game, 1)
                        && game.current == 0 && game.phase == Phase::Roll && !game.awaiting_end
                    { done = true; continue; }
                    // act only from seat 0's own stream: a state delivered on
                    // the wrong connection must never trigger an action - the
                    // server would reject it and the seq guard would eat the
                    // retry, stalling the game
                    if game.current == 0 && game.seq != last_seq_a {
                        last_seq_a = game.seq;
                        if let Some(msg) = driver_action(&game) {
                            a.send(text(&msg)).await.unwrap();
                            tokio::time::sleep(Duration::from_millis(30)).await;
                        }
                    }
                }
            }
            m = read_s2c(&mut b) => {
                if let Some(S2C::State { game }) = m {
                    latest = Some(game.clone());
                    if owns(&game, 0) && owns(&game, 1)
                        && game.current == 0 && game.phase == Phase::Roll && !game.awaiting_end
                    { done = true; continue; }
                    if game.current == 1 && game.seq != last_seq_b {
                        last_seq_b = game.seq;
                        if let Some(msg) = driver_action(&game) {
                            b.send(text(&msg)).await.unwrap();
                            tokio::time::sleep(Duration::from_millis(30)).await;
                        }
                    }
                }
            }
        }
    }
    assert!(done, "game did not reach a tradable state (steps={})", steps);
    let g = latest.unwrap();
    let p0 = g.owner.iter().position(|&o| o == Some(0)).unwrap();
    let cash0_a = g.players[0].cash;
    let cash0_b = g.players[1].cash;
    let half = BOARD[p0].price / 2;
    // States with seq <= this are stale leftovers of the driver loop
    let mut mark = g.seq;

    // --- 1) mortgage: seat 0 mortgages their property on their own turn ---
    a.send(text(&C2S::Act { a: "mortgage".into(), space: Some(p0) })).await.unwrap();
    let g = expect_state(&mut a, "mortgage state", mark).await;
    assert!(g.mortgaged[p0], "property not mortgaged");
    assert_eq!(g.players[0].cash, cash0_a + half, "mortgage payout wrong");
    mark = g.seq;

    // --- 2) unmortgage back (when the cash is there; else expect Err) ---
    let cost = half + (half / 10);
    let cash1 = g.players[0].cash;
    a.send(text(&C2S::Act { a: "unmortgage".into(), space: Some(p0) })).await.unwrap();
    let cash_a_pre_trade = if cash1 >= cost {
        let g = expect_state(&mut a, "unmortgage state", mark).await;
        assert!(!g.mortgaged[p0], "property still mortgaged");
        assert_eq!(g.players[0].cash, cash1 - cost, "unmortgage cost wrong");
        mark = g.seq;
        g.players[0].cash
    } else {
        let m = expect_err(&mut a, "unmortgage rejection").await;
        assert!(m.contains("not enough cash"), "wrong err: {}", m);
        cash1
    };
    let cash_b_pre_trade = cash0_b;

    // --- 3) withdraw: offer goes to the target, proposer pulls it back ---
    a.send(text(&C2S::TradePropose { to: 1, give: vec![p0], get: vec![], cash_out: 0, cash_in: 100, give_jail: 0, get_jail: 0 })).await.unwrap();
    let m = expect_offer(&mut b, "incoming offer").await;
    match m {
        S2C::TradeOffer { from, ref give, cash_in, .. } => {
            assert_eq!(from, 0);
            assert!(give.contains(&p0), "offer missing the property");
            assert_eq!(cash_in, 100);
        }
        other => panic!("expected TradeOffer, got {}", serde_json::to_string(&other).unwrap()),
    }
    a.send(text(&C2S::TradeCancel)).await.unwrap();
    match expect_result(&mut a, "withdraw result").await {
        S2C::TradeResult { ok, m, from } => {
            assert!(!ok && from == 0 && m == "WITHDRAWN", "bad result: {} {}", m, from);
        }
        other => panic!("expected TradeResult, got {}", serde_json::to_string(&other).unwrap()),
    }
    // the target also learns about the withdrawal (popup closes client-side)
    match expect_result(&mut b, "withdraw notice").await {
        S2C::TradeResult { ok, m, .. } => assert!(!ok && m == "WITHDRAWN"),
        other => panic!("expected TradeResult, got {}", serde_json::to_string(&other).unwrap()),
    }

    // --- 4) accept: same offer, target says yes, state must follow ---
    a.send(text(&C2S::TradePropose { to: 1, give: vec![p0], get: vec![], cash_out: 0, cash_in: 100, give_jail: 0, get_jail: 0 })).await.unwrap();
    let m = expect_offer(&mut b, "incoming offer 2").await;
    assert!(matches!(m, S2C::TradeOffer { from: 0, .. }), "wrong offer: {}", serde_json::to_string(&m).unwrap());
    b.send(text(&C2S::TradeResp { ok: true })).await.unwrap();
    // the server broadcasts State first, then tells the proposer the result
    let g = expect_state(&mut a, "post-trade state", mark).await;
    mark = g.seq;
    assert_eq!(g.owner[p0], Some(1), "property did not change hands");
    // cash_in = the partner pays the proposer: A sells p0 to B for $100
    assert_eq!(g.players[0].cash, cash_a_pre_trade + 100, "cash_in not paid to proposer");
    assert_eq!(g.players[1].cash, cash_b_pre_trade - 100, "cash_in not taken from partner");
    match expect_result(&mut a, "accept result").await {
        S2C::TradeResult { ok, m, .. } => assert!(ok && m == "ACCEPTED", "bad result: {}", m),
        other => panic!("expected TradeResult, got {}", serde_json::to_string(&other).unwrap()),
    }

    // --- 5) rejections ---
    // seat 1 is not the current player: cannot propose
    b.send(text(&C2S::TradePropose { to: 0, give: vec![], get: vec![], cash_out: 0, cash_in: 0, give_jail: 0, get_jail: 0 })).await.unwrap();
    let m = expect_err(&mut b, "not-your-turn reject").await;
    assert!(m.contains("not your turn"), "wrong err: {}", m);
    // seat 0 tries to mortgage the property that now belongs to seat 1
    a.send(text(&C2S::Act { a: "mortgage".into(), space: Some(p0) })).await.unwrap();
    let m = expect_err(&mut a, "not-owner reject").await;
    assert!(m.contains("not your property"), "wrong err: {}", m);
    // nobody has a pending offer anymore
    a.send(text(&C2S::TradeResp { ok: true })).await.unwrap();
    let m = expect_err(&mut a, "no-pending reject").await;
    assert!(m.contains("no pending offer"), "wrong err: {}", m);
}

/// What the driver sends for the seat whose turn it is.
fn driver_action(g: &Game) -> Option<C2S> {
    let s = g.current;
    if g.phase == Phase::GameOver {
        panic!("game ended before the tradable state was reached");
    }
    let pl = &g.players[s];
    if pl.in_jail && (pl.cash >= 50 || g.jail_cards(s) > 0) {
        return Some(C2S::Act { a: "jail".into(), space: None });
    }
    match g.phase {
        Phase::Roll if g.awaiting_end => Some(C2S::Act { a: "end".into(), space: None }),
        Phase::Roll => Some(C2S::Act { a: "roll".into(), space: None }),
        Phase::Buy => {
            if let Some(sp) = g.buy_space {
                if g.players[s].cash >= BOARD[sp].price {
                    Some(C2S::Act { a: "buy".into(), space: None })
                } else {
                    Some(C2S::Act { a: "pass".into(), space: None })
                }
            } else {
                Some(C2S::Act { a: "pass".into(), space: None })
            }
        }
        _ => None,
    }
}
