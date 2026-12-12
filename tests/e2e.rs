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
    let port = 28907;
    let mut server = std::process::Command::new(env!("CARGO_BIN_EXE_monopoly3d-server"))
        .args(["--bind", &format!("127.0.0.1:{}", port)])
        .env("MONOPOLY_SEED", std::env::var("MONOPOLY_SEED").unwrap_or_else(|_| "42".into()))
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/srv_e2e.log").unwrap())
        .spawn()
        .unwrap();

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
    a.send(text(&C2S::Host { name: "GUEST".into() })).await.unwrap();
    let room = match read_s2c(&mut a).await {
        Some(S2C::Welcome { room, .. }) => room,
        other => panic!("expected welcome, got {}", serde_json::to_string(&other).unwrap()),
    };

    // --- joiner ---
    let (mut b, _) = connect_async(&url).await.unwrap();
    b.send(text(&C2S::Join { room: room.clone(), name: "Kees".into(), token: None }))
        .await.unwrap();
    match read_s2c(&mut b).await {
        Some(S2C::Welcome { seat: 1, .. }) => {}
        other => panic!("joiner welcome failed: {}", serde_json::to_string(&other).unwrap()),
    }

    // --- cheat attempt 1: unseated connection tries to act ---
    let (mut c, _) = connect_async(&url).await.unwrap();
    c.send(text(&C2S::Act { a: "roll".into(), space: None })).await.unwrap();
    match read_s2c(&mut c).await {
        Some(S2C::Err { m }) => assert!(m.contains("join"), "wrong err: {}", m),
        other => panic!("expected Err, got {}", serde_json::to_string(&other).unwrap()),
    }

    // --- start ---
    a.send(text(&C2S::Start)).await.unwrap();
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
                    None => panic!("client A disconnected"),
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
                                } else if pl.in_jail && (pl.cash >= 50 || pl.jail_cards > 0) {
                                    C2S::Act { a: "jail".into(), space: None }
                                } else {
                                    C2S::Act { a: "roll".into(), space: None }
                                };
                                a.send(text(&msg)).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            Phase::Buy if game.current == 0 && game.seq != last_seq_a => {
                                last_seq_a = game.seq;
                                a.send(text(&C2S::Act { a: "buy".into(), space: None })).await.unwrap();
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
                    None => panic!("client B disconnected"),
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
                                } else if pl.in_jail && (pl.cash >= 50 || pl.jail_cards > 0) {
                                    C2S::Act { a: "jail".into(), space: None }
                                } else {
                                    C2S::Act { a: "roll".into(), space: None }
                                };
                                b.send(text(&msg)).await.unwrap();
                                tokio::time::sleep(Duration::from_millis(40)).await;
                            }
                            Phase::Buy if game.current == 1 && game.seq != last_seq_b => {
                                last_seq_b = game.seq;
                                b.send(text(&C2S::Act { a: "buy".into(), space: None })).await.unwrap();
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

    server.kill().unwrap();
    assert!(over, "game did not finish within step/time budget (steps={}, last={:?})\n--- log tail ---\n{}", steps, last_dbg, last_tail.join("\n"));
}
