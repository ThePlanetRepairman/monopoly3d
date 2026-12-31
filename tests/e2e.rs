//! End-to-end test: starts the real server binary, hosts a room, joins a
//! second player, starts the game, plays until game over, and verifies that
//! cheating attempts are rejected.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMsg};

use monopoly3d_lib::game::{BOARD, Phase};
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

async fn read_s2c<S>(stream: &mut S) -> Option<S2C>
where
    S: StreamExt<Item = Result<WsMsg, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn full_game_over_websocket() {
    // pid-derived port: a server orphaned by an earlier failed run can
    // never squat on the port of a later run
    let port = 20000 + (std::process::id() % 20000);
    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port)])
        .env("MONOPOLY_SEED", std::env::var("MONOPOLY_SEED").unwrap_or_else(|_| "42".into()))
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_e2e.log").unwrap())
        .spawn()
        .unwrap());

    let url = format!("ws://127.0.0.1:{}", port);
    // wait for the server to come up
    let (_, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };

    // --- host ---
    let (mut a, _) = connect_async(&url).await.unwrap();
    a.send(text(&C2S::Host { name: "Host-1".into(), game: "Test Arena".into() })).await.unwrap();
    let room = match read_s2c(&mut a).await {
        Some(S2C::Welcome { room, .. }) => room,
        other => panic!("expected welcome, got {}", serde_json::to_string(&other).unwrap()),
    };
    assert_eq!(room, "Test Arena");

    // --- joiner (joins by name, case-insensitive) ---
    let (mut b, _) = connect_async(&url).await.unwrap();
    b.send(text(&C2S::Join { room: "test arena".into(), name: "Guest".into(), token: None }))
        .await.unwrap();
    match read_s2c(&mut b).await {
        Some(S2C::Welcome { seat: 1, .. }) => {}
        other => panic!("joiner welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }

    // --- game list: a third connection sees the hosted game ---
    // the joiner is ready, but the HOST has not pressed START yet: the game
    // must NOT begin on its own any more
    let (mut l, _) = connect_async(&url).await.unwrap();
    l.send(text(&C2S::List)).await.unwrap();
    match read_s2c(&mut l).await {
        Some(S2C::Rooms { games }) => {
            let g = games.iter().find(|g| g.name == "Test Arena")
                .expect("hosted game missing from list");
            assert_eq!(g.players, 2);
            assert_eq!(g.host.as_deref(), Some("Host-1"));
            assert!(!g.started, "game started before the host pressed START");
        }
        other => panic!("expected Rooms, got {}", serde_json::to_string(&other).unwrap()),
    }

    // --- host presses START: both seats are live + ready -> the game runs ---
    a.send(text(&C2S::Start)).await.unwrap();
    let mut auto = false;
    for _ in 0..6 {
        match read_s2c(&mut b).await {
            Some(S2C::State { .. }) => { auto = true; break; }
            Some(S2C::Lobby { started, .. }) => assert!(!started, "lobby says started before state"),
            _ => {}
        }
    }
    assert!(auto, "joiner never received the started game state");

    // --- duplicate game name is rejected ---
    let (mut d, _) = connect_async(&url).await.unwrap();
    d.send(text(&C2S::Host { name: "Someone".into(), game: "TEST ARENA".into() })).await.unwrap();
    match read_s2c(&mut d).await {
        Some(S2C::Err { m }) => assert!(m.contains("already exists"), "wrong err: {}", m),
        other => panic!("expected Err, got {}", serde_json::to_string(&other).unwrap()),
    }

    // --- cheat attempt 1: unseated connection tries to act ---
    let (mut c, _) = connect_async(&url).await.unwrap();
    c.send(text(&C2S::Act { a: "roll".into(), space: None })).await.unwrap();
    match read_s2c(&mut c).await {
        Some(S2C::Err { m }) => assert!(m.contains("join"), "wrong err: {}", m),
        other => panic!("expected Err, got {}", serde_json::to_string(&other).unwrap()),
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(150);
    let mut over = false;
    let mut steps = 0u32;
    let mut last_dbg: Option<(u32, String, usize, usize)> = None;
    let mut last_tail: Vec<String> = Vec::new();

    let mut last_seq_a = 0u64;
    let mut last_seq_b = 0u64;
    while !over && steps < 60000 && tokio::time::Instant::now() < deadline {
        steps += 1;
        tokio::select! {
            m = read_s2c(&mut a) => {
                match m {
                    None => panic!("client A disconnected (steps={}, last={:?})\n--- log tail ---\n{}", steps, last_dbg, last_tail.join("\n")),
                    Some(S2C::State { game }) => {
                        last_dbg = Some((game.turn_no, format!("{:?}", game.phase), game.current, 0));
                        let n = game.log.len(); last_tail = game.log[n.saturating_sub(12)..].to_vec();
                        match game.phase {
                            Phase::GameOver => { over = true; break; }
                            Phase::Roll if game.current == 0 && game.seq != last_seq_a => {
                                last_seq_a = game.seq;
                                let pl = &game.players[0];
                                // build when possible: keeps the game decisive
                                let build_space = (0..40usize).find(|&s| game.can_build(0, s) && game.players[0].cash >= BOARD[s].house_cost);
                                let msg = if let Some(s) = build_space {
                                    C2S::Act { a: "build".into(), space: Some(s) }
                                } else if pl.in_jail && (pl.cash >= 50 || game.jail_cards(0) > 0) {
                                    C2S::Act { a: "jail".into(), space: None }
                                } else if game.awaiting_end {
                                    C2S::Act { a: "end".into(), space: None }
                                } else {
                                    C2S::Act { a: "roll".into(), space: None }
                                };
                                a.send(text(&msg)).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            Phase::Buy if game.current == 0 && game.seq != last_seq_a => {
                                last_seq_a = game.seq;
                                // buy only when the cash is there: a short-on-cash
                                // buy is rejected by the server (the decision
                                // stays open for mortgaging/trading), and the
                                // test policy simply passes instead
                                let msg = if game.can_buy_now() {
                                    C2S::Act { a: "buy".into(), space: None }
                                } else {
                                    C2S::Act { a: "pass".into(), space: None }
                                };
                                a.send(text(&msg)).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            // auctions: pass out (deterministic test policy);
                            // without this the game would stall whenever a
                            // buy decision opens one
                            Phase::Auction if game.auction.as_ref().map(|x| x.turn == 0).unwrap_or(false)
                                && game.seq != last_seq_a => {
                                last_seq_a = game.seq;
                                a.send(text(&C2S::Auction { amount: None })).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            // a debt on seat 0: raise the money by mortgaging,
                            // or declare bankruptcy when there is nothing left
                            Phase::Debt if game.debt.as_ref().map(|d| d.p == 0).unwrap_or(false)
                                && game.seq != last_seq_a => {
                                last_seq_a = game.seq;
                                let msg = if game.raisable(0) as u32 >= game.debt.as_ref().unwrap().amount {
                                    // mortgage the cheapest unmortgaged property
                                    let s = (0..40usize).filter(|&i| game.can_mortgage(0, i))
                                        .min_by_key(|&i| BOARD[i].price);
                                    match s {
                                        Some(s) => C2S::Act { a: "mortgage".into(), space: Some(s) },
                                        None => C2S::Act { a: "bankrupt".into(), space: None },
                                    }
                                } else {
                                    C2S::Act { a: "bankrupt".into(), space: None }
                                };
                                a.send(text(&msg)).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            _ => {}
                        }
                    }
                    Some(_) => {}
                }
            }
            m = read_s2c(&mut b) => {
                match m {
                    None => panic!("client B disconnected (steps={}, last={:?})\n--- log tail ---\n{}", steps, last_dbg, last_tail.join("\n")),
                    Some(S2C::State { game }) => {
                        last_dbg = Some((game.turn_no, format!("{:?}", game.phase), game.current, 0));
                        let n = game.log.len(); last_tail = game.log[n.saturating_sub(12)..].to_vec();
                        match game.phase {
                            Phase::GameOver => { over = true; break; }
                            Phase::Roll if game.current == 1 && game.seq != last_seq_b => {
                                last_seq_b = game.seq;
                                let pl = &game.players[1];
                                let build_space = (0..40usize).find(|&s| game.can_build(1, s) && game.players[1].cash >= BOARD[s].house_cost);
                                let msg = if let Some(s) = build_space {
                                    C2S::Act { a: "build".into(), space: Some(s) }
                                } else if pl.in_jail && (pl.cash >= 50 || game.jail_cards(0) > 0) {
                                    C2S::Act { a: "jail".into(), space: None }
                                } else if game.awaiting_end {
                                    C2S::Act { a: "end".into(), space: None }
                                } else {
                                    C2S::Act { a: "roll".into(), space: None }
                                };
                                b.send(text(&msg)).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            Phase::Buy if game.current == 1 && game.seq != last_seq_b => {
                                last_seq_b = game.seq;
                                let msg = if game.can_buy_now() {
                                    C2S::Act { a: "buy".into(), space: None }
                                } else {
                                    C2S::Act { a: "pass".into(), space: None }
                                };
                                b.send(text(&msg)).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            // auctions: pass out (deterministic test policy)
                            Phase::Auction if game.auction.as_ref().map(|x| x.turn == 1).unwrap_or(false)
                                && game.seq != last_seq_b => {
                                last_seq_b = game.seq;
                                b.send(text(&C2S::Auction { amount: None })).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            // a debt on seat 1: same policy as seat 0
                            Phase::Debt if game.debt.as_ref().map(|d| d.p == 1).unwrap_or(false)
                                && game.seq != last_seq_b => {
                                last_seq_b = game.seq;
                                let msg = if game.raisable(1) as u32 >= game.debt.as_ref().unwrap().amount {
                                    let s = (0..40usize).filter(|&i| game.can_mortgage(1, i))
                                        .min_by_key(|&i| BOARD[i].price);
                                    match s {
                                        Some(s) => C2S::Act { a: "mortgage".into(), space: Some(s) },
                                        None => C2S::Act { a: "bankrupt".into(), space: None },
                                    }
                                } else {
                                    C2S::Act { a: "bankrupt".into(), space: None }
                                };
                                b.send(text(&msg)).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            _ => {}
                        }
                    }
                    Some(_) => {}
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }

    assert!(over, "game did not finish within step/time budget (steps={}, last={:?})\n--- log tail ---\n{}", steps, last_dbg, last_tail.join("\n"));
}

/// True when a game State arrives on this stream within the budget.
/// Lobby/Welcome traffic in between is ignored.
async fn state_within<S>(stream: &mut S, ms: u64) -> bool
where
    S: StreamExt<Item = Result<WsMsg, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        match tokio::time::timeout(left, read_s2c(stream)).await {
            Ok(Some(S2C::State { .. })) => return true,
            Ok(Some(_)) | Ok(None) => {}
            Err(_) => return false,
        }
    }
}

/// The host's START must wait for every configured seat to be held by a
/// live, ready player - and START NOW must still work as the opt-in
/// "play against the computer" button.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ready_gate_blocks_start_and_start_now_bypasses_it() {
    // a distinct port per test so parallel runs never collide
    let port = 20000 + ((std::process::id() + 7777) % 20000);
    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port)])
        .env("MONOPOLY_SEED", "7")
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_e2e2.log").unwrap())
        .spawn()
        .unwrap());

    let url = format!("ws://127.0.0.1:{}", port);
    let (_, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };

    // host configures a 3-player game
    let (mut a, _) = connect_async(&url).await.unwrap();
    a.send(text(&C2S::Host { name: "Host".into(), game: "Gate Room".into() })).await.unwrap();
    match read_s2c(&mut a).await {
        Some(S2C::Welcome { .. }) => {}
        other => panic!("expected welcome, got {}", serde_json::to_string(&other).unwrap()),
    }
    a.send(text(&C2S::Players { n: 3 })).await.unwrap();

    // one joiner lands (auto-ready); seat 2 stays empty
    let (mut b, _) = connect_async(&url).await.unwrap();
    b.send(text(&C2S::Join { room: "gate room".into(), name: "Guest".into(), token: None })).await.unwrap();
    match read_s2c(&mut b).await {
        Some(S2C::Welcome { seat: 1, .. }) => {}
        other => panic!("joiner welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }

    // the host must NOT adopt the joiner's welcome (welcome is unicast):
    // the old broadcast bug re-seated the host and froze both clients
    match tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut a)).await {
        Ok(Some(S2C::Welcome { seat, .. })) => panic!("host got a second welcome (seat {})", seat),
        _ => {} // lobby broadcast or silence: fine
    }

    // host presses START: only 2 of 3 seats are taken -> must NOT start
    a.send(text(&C2S::Start)).await.unwrap();
    assert!(!state_within(&mut a, 600).await,
        "game started although a seat was still empty");

    // joiner stands down, so the pending start intent can never fire while
    // the last seat is still missing
    b.send(text(&C2S::Ready { ok: false })).await.unwrap();

    // third player joins: lobby is now full, but the joiner in seat 1 is
    // NOT READY -> still must not start
    let (mut c, _) = connect_async(&url).await.unwrap();
    c.send(text(&C2S::Join { room: "gate room".into(), name: "Third".into(), token: None })).await.unwrap();
    match read_s2c(&mut c).await {
        Some(S2C::Welcome { seat: 2, .. }) => {}
        other => panic!("third welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }
    assert!(!state_within(&mut a, 600).await,
        "game started although a player was NOT READY");

    // the joiner becomes ready again: every seat is live + ready and the
    // host has a pending START -> the game starts on its own
    b.send(text(&C2S::Ready { ok: true })).await.unwrap();
    assert!(state_within(&mut a, 1500).await,
        "game did not start although all players were ready");

    // the started game uses the REAL seat names, not PLAYER 1/2/3
    let mut started_game = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while started_game.is_none() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut c)).await {
            Ok(Some(S2C::State { game })) => started_game = Some(game),
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    let sg = started_game.expect("seat 2 never received the game state");
    assert_eq!(sg.players[0].name, "Host", "host seat must keep its network-menu name");
    assert_eq!(sg.players[1].name, "Guest", "joiner seat must keep its network-menu name");
    assert_eq!(sg.players[2].name, "Third", "third seat must keep its network-menu name");

    // shoutbox: a seated player's chat carries the AUTHORITATIVE seat name,
    // even if the client tries to send another one (no spoofing)
    b.send(text(&C2S::Say { name: Some("SPOOF".into()), msg: "hello room".into() })).await.unwrap();
    let mut chat = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while chat.is_none() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut a)).await {
            Ok(Some(S2C::Chat { name, msg })) => chat = Some((name, msg)),
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    let (cname, cmsg) = chat.expect("host never received the shoutbox message");
    assert_eq!(cname, "Guest", "chat must use the sender's seat name, not the sent name");
    assert_eq!(cmsg, "hello room");

    // START NOW: a fresh, half-empty room starts immediately against AI
    let (mut h2, _) = connect_async(&url).await.unwrap();
    h2.send(text(&C2S::Host { name: "Solo".into(), game: "AI Room".into() })).await.unwrap();
    match read_s2c(&mut h2).await {
        Some(S2C::Welcome { .. }) => {}
        other => panic!("expected welcome, got {}", serde_json::to_string(&other).unwrap()),
    }
    h2.send(text(&C2S::StartNow)).await.unwrap();
    let mut started = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !started && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut h2)).await {
            Ok(Some(S2C::State { game })) => {
                assert_eq!(game.players.len(), 2, "expected 2 players (1 human + AI)");
                started = true;
            }
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    assert!(started, "START NOW did not start the game");

    // browsing shoutbox: nameless chat is refused (no name, no chat),
    // named chat is relayed to every other browser
    let (mut e, _) = connect_async(&url).await.unwrap();
    let (mut d, _) = connect_async(&url).await.unwrap();
    d.send(text(&C2S::Say { name: None, msg: "anonymous".into() })).await.unwrap();
    match tokio::time::timeout(Duration::from_millis(800), read_s2c(&mut d)).await {
        Ok(Some(S2C::Err { m })) => assert!(m.to_lowercase().contains("name"),
            "unexpected error for nameless chat: {}", m),
        other => panic!("nameless chat must be refused, got {:?}",
            other.map(|x| serde_json::to_string(&x).unwrap())),
    }
    d.send(text(&C2S::Say { name: Some("Dana".into()), msg: "hey everyone".into() })).await.unwrap();
    let mut d_got = None;
    let mut e_got = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while (d_got.is_none() || e_got.is_none()) && tokio::time::Instant::now() < deadline {
        if d_got.is_none() {
            if let Ok(Some(S2C::Chat { name, msg })) = tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut d)).await {
                d_got = Some((name, msg));
            }
        }
        if e_got.is_none() {
            if let Ok(Some(S2C::Chat { name, msg })) = tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut e)).await {
                e_got = Some((name, msg));
            }
        }
    }
    assert_eq!(d_got, Some(("Dana".to_string(), "hey everyone".to_string())),
        "sender must receive its own browse chat");
    assert_eq!(e_got, Some(("Dana".to_string(), "hey everyone".to_string())),
        "other browsers must receive browse chat");
}

/// Regression for the reported network-game bugs:
/// 1. the buy decision belongs to the player whose turn it is - the other
///    player must be rejected when trying to decide (server-side proof of
///    the popup gating fix), and
/// 2. after the first player bought and pressed END TURN, the second
///    player's roll MUST be accepted by the server.
#[tokio::test]
async fn buy_decision_stays_with_owner_and_end_turn_passes_the_turn() {
    let port = 21000 + ((std::process::id() * 7 + 31337) % 9000);
    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port)])
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_e2e3.log").unwrap())
        .spawn()
        .unwrap());

    let url = format!("ws://127.0.0.1:{}", port);
    let (_, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };

    let (mut a, _) = connect_async(&url).await.unwrap();
    a.send(text(&C2S::Host { name: "Host".into(), game: "Turn Room".into() })).await.unwrap();
    match read_s2c(&mut a).await {
        Some(S2C::Welcome { .. }) => {}
        other => panic!("host welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }
    let (mut b, _) = connect_async(&url).await.unwrap();
    b.send(text(&C2S::Join { room: "turn room".into(), name: "Guest".into(), token: None })).await.unwrap();
    match read_s2c(&mut b).await {
        Some(S2C::Welcome { seat: 1, .. }) => {}
        other => panic!("joiner welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }
    // two players, joiner auto-ready; the host presses START -> game begins.
    // Do NOT pre-consume the first state on either stream: with the opening
    // toss the first player can be seat 1, and each stream's driver must see
    // that first state - to act on it, or to correctly wait it out.
    a.send(text(&C2S::Start)).await.unwrap();

    let mut started = false;
    let mut saw_buy = false;
    let mut joiner_rejected = false;
    // the host stream can see the same Buy state twice (a broadcast per
    // phase step); without this guard it would send the joiner's rejection
    // buy twice, and the second "not your turn" error would trip the
    // joiner's panic arm below
    let mut last_buy_sent: u64 = 0;
    let mut p1_roll_accepted = false;
    let mut p1_floor = u64::MAX;
    let mut host_seq = 0u64;
    let mut b_seq = 0u64;
    let mut last_a: Option<String> = None;
    let mut last_b: Option<String> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);

    // each stream drives its OWN seat only - no cross-stream races
    while !(saw_buy && joiner_rejected && p1_roll_accepted)
        && tokio::time::Instant::now() < deadline
    {
        tokio::select! {
            m = read_s2c(&mut a) => {
                let game = match m {
                    Some(S2C::State { game }) => { started = true; game },
                    Some(_) => continue,
                    None => panic!("host disconnected"),
                };
                if game.seq == host_seq { continue; }
                host_seq = game.seq;
                last_a = Some(format!("seq={} turn={} cur={} phase={:?} await={} p0(${},pos{},alive={},jail={}) p1(${},pos{},alive={},jail={})",
                    game.seq, game.turn_no, game.current, game.phase, game.awaiting_end,
                    game.players[0].cash, game.players[0].pos, game.players[0].alive, game.players[0].in_jail,
                    game.players[1].cash, game.players[1].pos, game.players[1].alive, game.players[1].in_jail));
                match game.phase {
                    Phase::GameOver => panic!("game ended unexpectedly"),
                    Phase::Buy if game.current == 0 => {
                        saw_buy = true;
                        if last_buy_sent != game.seq {
                            last_buy_sent = game.seq;
                            // the joiner tries to decide for the host: must be refused
                            b.send(text(&C2S::Act { a: "buy".into(), space: None })).await.unwrap();
                            a.send(text(&C2S::Act { a: "buy".into(), space: None })).await.unwrap();
                        }
                    }
                    Phase::Roll if game.current == 0 => {
                        if game.awaiting_end {
                            a.send(text(&C2S::Act { a: "end".into(), space: None })).await.unwrap();
                        } else if game.players[0].in_jail && game.has_jail_options() {
                            a.send(text(&C2S::Act { a: "jail".into(), space: None })).await.unwrap();
                        } else {
                            a.send(text(&C2S::Act { a: "roll".into(), space: None })).await.unwrap();
                        }
                    }
                    _ => {}
                }
            }
            m = read_s2c(&mut b) => {
                match m {
                    Some(S2C::Err { .. }) if saw_buy && !joiner_rejected => {
                        // expected: the joiner cannot buy on the host's turn
                        joiner_rejected = true;
                    }
                    Some(S2C::State { game }) => {
                        if game.seq == b_seq { continue; }
                        b_seq = game.seq;
                        last_b = Some(format!("seq={} turn={} cur={} phase={:?} await={} p0(${},pos{},alive={},jail={}) p1(${},pos{},alive={},jail={})",
                            game.seq, game.turn_no, game.current, game.phase, game.awaiting_end,
                            game.players[0].cash, game.players[0].pos, game.players[0].alive, game.players[0].in_jail,
                            game.players[1].cash, game.players[1].pos, game.players[1].alive, game.players[1].in_jail));
                        // the joiner's first accepted roll: any state newer
                        // than the one that started the roll proves acceptance
                        if p1_floor != u64::MAX && game.seq > p1_floor {
                            p1_roll_accepted = true;
                        }
                        match game.phase {
                            Phase::GameOver => panic!("game ended unexpectedly"),
                            Phase::Buy if game.current == 1 => {
                                b.send(text(&C2S::Act { a: "buy".into(), space: None })).await.unwrap();
                            }
                            Phase::Roll if game.current == 1 => {
                                if !game.awaiting_end && !game.players[1].in_jail {
                                    // starting my roll: remember the seq floor
                                    p1_floor = game.seq;
                                }
                                if game.awaiting_end {
                                    b.send(text(&C2S::Act { a: "end".into(), space: None })).await.unwrap();
                                } else if game.players[1].in_jail && game.has_jail_options() {
                                    b.send(text(&C2S::Act { a: "jail".into(), space: None })).await.unwrap();
                                } else {
                                    b.send(text(&C2S::Act { a: "roll".into(), space: None })).await.unwrap();
                                }
                            }
                            _ => {}
                        }
                    }
                    Some(S2C::Err { m }) if m.contains("not your turn") && joiner_rejected => {
                        // duplicate rejection from a doubled host send: harmless
                    }
                    Some(S2C::Err { m }) => panic!("unexpected server error: {}", m),
                    Some(_) => {} // lobby broadcasts etc.
                    None => panic!("joiner disconnected"),
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
        }
    }
    assert!(started, "the game never started");
    assert!(saw_buy, "host never landed on a buyable property in 30s (last_a={:?} last_b={:?})", last_a, last_b);
    assert!(joiner_rejected, "joiner was allowed to buy on the host's turn (last_a={:?} last_b={:?})", last_a, last_b);
    assert!(p1_roll_accepted, "joiner's roll was not accepted (the old freeze bug) (last_a={:?} last_b={:?})", last_a, last_b);
}

/// The opening ritual in a NETWORK game: the server rolls one die for every
/// player at game start, the highest roller takes the first turn (ties toss
/// again). The result must travel in the state every client receives.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_toss_decides_first_turn_in_network_game() {
    let port = 30000 + (std::process::id() % 9000);
    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port)])
        .env("MONOPOLY_SEED", "11")
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_e2e4.log").unwrap())
        .spawn()
        .unwrap());

    let url = format!("ws://127.0.0.1:{}", port);
    let (_, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };
    let (mut a, _) = connect_async(&url).await.unwrap();
    a.send(text(&C2S::Host { name: "Host".into(), game: "Toss Room".into() })).await.unwrap();
    match read_s2c(&mut a).await {
        Some(S2C::Welcome { .. }) => {}
        other => panic!("host welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }
    let (mut b, _) = connect_async(&url).await.unwrap();
    b.send(text(&C2S::Join { room: "toss room".into(), name: "Guest".into(), token: None })).await.unwrap();
    match read_s2c(&mut b).await {
        Some(S2C::Welcome { seat: 1, .. }) => {}
        other => panic!("joiner welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }
    a.send(text(&C2S::Start)).await.unwrap();

    // first State on both streams must carry the toss
    let mut first_a: Option<monopoly3d_lib::game::Game> = None;
    let mut first_b: Option<monopoly3d_lib::game::Game> = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while (first_a.is_none() || first_b.is_none())
        && tokio::time::Instant::now() < deadline
    {
        tokio::select! {
            m = read_s2c(&mut a) => {
                if let Some(S2C::State { game }) = m { if first_a.is_none() { first_a = Some(game); } }
            }
            m = read_s2c(&mut b) => {
                if let Some(S2C::State { game }) = m { if first_b.is_none() { first_b = Some(game); } }
            }
        }
    }
    let g = first_a.expect("host never received a state");
    let gb = first_b.expect("joiner never received a state");
    for gg in [&g, &gb] {
        assert!(gg.log.iter().any(|l| l.starts_with("FIRST TOSS:")),
            "no opening toss in the state log: {:?}", gg.log);
        assert!(gg.log.iter().any(|l| l.ends_with("TAKES THE FIRST TURN!")),
            "no toss winner announced: {:?}", gg.log);
    }
    // the winner line must match the highest die of the last (decisive) toss
    let toss = g.log.iter().rev().find(|l| l.starts_with("FIRST TOSS:") && !l.ends_with("TIE")).unwrap();
    let mut best = 0u32;
    let mut winner = String::new();
    for part in toss.trim_start_matches("FIRST TOSS: ").split(" - ") {
        let mut it = part.rsplitn(2, ' ');
        let roll: u32 = it.next().unwrap().parse().unwrap();
        let name = it.next().unwrap().to_string();
        if roll > best { best = roll; winner = name; }
    }
    let idx = g.players.iter().position(|p| p.name == winner).expect("winner name in players");
    assert_eq!(g.current, idx, "first turn went to {} but the toss winner was {}",
        g.players[g.current].name, winner);
    assert!(g.log.iter().any(|l| l == &format!("{} TAKES THE FIRST TURN!", winner)),
        "toss winner not announced");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropped_player_is_removed_and_solo_game_ends() {
    // a distinct port per test so parallel runs never collide
    let port = 20000 + ((std::process::id() + 12343) % 20000);
    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port)])
        .env("MONOPOLY_SEED", "9")
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_e2e_drop.log").unwrap())
        .spawn()
        .unwrap());

    let url = format!("ws://127.0.0.1:{}", port);
    let (_, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };

    let (mut a, _) = connect_async(&url).await.unwrap();
    a.send(text(&C2S::Host { name: "Host".into(), game: "Drop Room".into() })).await.unwrap();
    match read_s2c(&mut a).await {
        Some(S2C::Welcome { .. }) => {}
        other => panic!("expected welcome, got {}", serde_json::to_string(&other).unwrap()),
    }
    a.send(text(&C2S::Players { n: 3 })).await.unwrap();
    let (mut b, _) = connect_async(&url).await.unwrap();
    b.send(text(&C2S::Join { room: "drop room".into(), name: "Guest".into(), token: None })).await.unwrap();
    match read_s2c(&mut b).await {
        Some(S2C::Welcome { seat: 1, .. }) => {}
        other => panic!("joiner welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }
    let (mut c, _) = connect_async(&url).await.unwrap();
    c.send(text(&C2S::Join { room: "drop room".into(), name: "Third".into(), token: None })).await.unwrap();
    match read_s2c(&mut c).await {
        Some(S2C::Welcome { seat: 2, .. }) => {}
        other => panic!("third welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }
    // lobby full + everyone ready -> the game starts on the host's intent
    a.send(text(&C2S::Start)).await.unwrap();
    let mut started = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while started.is_none() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut a)).await {
            Ok(Some(S2C::State { game })) if game.players.len() == 3 => started = Some(game),
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    let started = started.expect("game never started");
    assert!(started.players.iter().all(|p| p.alive), "game must start with everyone in play");

    // Guest drops mid-game: he is REMOVED (gone + out of play) and the game
    // must NOT end while two players remain
    drop(b);
    let mut gone_state = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while gone_state.is_none() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut a)).await {
            Ok(Some(S2C::State { game })) if game.players[1].gone => gone_state = Some(game),
            Ok(Some(S2C::Ended { .. })) => panic!("game ended with two players still in it"),
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    let gs = gone_state.expect("no state with a removed player arrived");
    assert!(!gs.players[1].alive, "the removed player must also be out of play");
    assert!(gs.players[0].alive && gs.players[2].alive, "the others stay in play");

    // Third drops as well: with a single player left the game ENDS
    drop(c);
    let mut ended = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while ended.is_none() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut a)).await {
            Ok(Some(S2C::Ended { reason })) => ended = Some(reason),
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    let reason = ended.expect("no Ended message after the last drop");
    assert!(reason.contains("Third"), "reason should name the last leaver: {}", reason);
}

/// Read messages from a client until a Lobby event satisfies `want`;
/// panics (and fails the test) when the deadline passes.
async fn lobby_until<S, F>(s: &mut S, want: F) -> Vec<Option<String>>
where
    S: StreamExt<Item = Result<WsMsg, tokio_tungstenite::tungstenite::Error>> + Unpin,
    F: Fn(&[Option<String>]) -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), read_s2c(s)).await {
            Ok(Some(S2C::Lobby { seats, .. })) if want(&seats) => return seats,
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    panic!("no matching lobby broadcast arrived");
}

fn named_count(seats: &[Option<String>], name: &str) -> usize {
    seats.iter().filter(|s| s.as_deref() == Some(name)).count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ghost_seats_freed_and_empty_room_removed() {
    let port = 20000 + ((std::process::id() + 15551) % 20000);
    let _server = ServerGuard(std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port)])
        .env("MONOPOLY_SEED", "11")
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_e2e_ghost.log").unwrap())
        .spawn()
        .unwrap());
    let url = format!("ws://127.0.0.1:{}", port);
    let (_, _) = loop {
        match connect_async(&url).await {
            Ok(x) => break x,
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };

    let (mut a, _) = connect_async(&url).await.unwrap();
    a.send(text(&C2S::Host { name: "Ghost Host".into(), game: "Ghost Room".into() })).await.unwrap();
    a.send(text(&C2S::Players { n: 3 })).await.unwrap();
    let (mut b, _) = connect_async(&url).await.unwrap();
    b.send(text(&C2S::Join { room: "ghost room".into(), name: "playertwee".into(), token: None })).await.unwrap();
    let (mut c, _) = connect_async(&url).await.unwrap();
    c.send(text(&C2S::Join { room: "ghost room".into(), name: "playerdrie".into(), token: None })).await.unwrap();
    let seats = lobby_until(&mut a, |s| named_count(s, "playerdrie") == 1).await;
    assert_eq!(seats[2].as_deref(), Some("playerdrie"), "third joiner must sit in seat 2");

    // drei drops in the LOBBY: the freed seat must show as empty, not keep a
    // ghost name (a ghost name made the ready gate wait forever and let the
    // same player occupy two seats after a token-less rejoin)
    drop(c);
    let seats = lobby_until(&mut a, |s| named_count(s, "playerdrie") == 0).await;
    assert!(seats[2].is_none(), "the dropped player's seat must be freed");

    // rejoin WITHOUT a token: exactly one drei seat again, in seat 2
    let (mut c2, _) = connect_async(&url).await.unwrap();
    c2.send(text(&C2S::Join { room: "ghost room".into(), name: "playerdrie".into(), token: None })).await.unwrap();
    let seats = lobby_until(&mut a, |s| s[2].is_some() && named_count(s, "playerdrie") == 1).await;
    assert_eq!(seats[2].as_deref(), Some("playerdrie"));
    assert!(seats[3].is_none(), "a rejoin must not add a second seat for the same player");

    // everyone leaves: the room must vanish from the game list AT ONCE and
    // free its name for a new hosting
    drop(a);
    drop(b);
    drop(c2);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (mut d, _) = connect_async(&url).await.unwrap();
    d.send(text(&C2S::List)).await.unwrap();
    let mut rooms = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while rooms.is_none() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), read_s2c(&mut d)).await {
            Ok(Some(S2C::Rooms { games })) => rooms = Some(games),
            Ok(Some(_)) => {}
            _ => {}
        }
    }
    let games = rooms.expect("no room list answer");
    assert!(games.is_empty(), "an empty room must not stay listed: {} rooms", games.len());
    d.send(text(&C2S::Host { name: "Ghost Host".into(), game: "Ghost Room".into() })).await.unwrap();
    match read_s2c(&mut d).await {
        Some(S2C::Welcome { .. }) => {}
        other => panic!("the freed name must allow a new hosting: {}", serde_json::to_string(&other).unwrap()),
    }
}
