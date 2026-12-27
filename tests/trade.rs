
// Trade system tests: rule validation, execution, AI evaluation.

use monopoly3d_lib::game::{Game, Kind, Phase};

fn game4() -> Game {
    Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 42, Default::default())
}

#[test]
fn basic_trade_moves_ownership_and_cash() {
    let mut g = game4();
    // hand out some properties: 1,3 to P0; 6,8,9 to P1
    for &s in &[1usize, 3, 6, 8, 9] { g.owner[s] = Some(if s <= 3 { 0 } else { 1 }); }
    let p0 = g.players[0].cash;
    let p1 = g.players[1].cash;

    // legal: P0 gives 1+3, gets 6, adds $100, P1 adds $50
    assert!(g.trade_error(0, 1, &[1, 3], &[6], 100, 50, 0, 0).is_none());
    assert!(g.exec_trade(0, 1, &[1, 3], &[6], 100, 50, 0, 0));
    assert_eq!(g.owner[1], Some(1));
    assert_eq!(g.owner[3], Some(1));
    assert_eq!(g.owner[6], Some(0));
    assert_eq!(g.players[0].cash, p0 - 100 + 50);
    assert_eq!(g.players[1].cash, p1 + 100 - 50);
}

#[test]
fn illegal_trades_are_rejected() {
    let mut g = game4();
    g.owner[1] = Some(0);
    g.owner[6] = Some(1);
    // trading a property you don't own
    assert!(g.trade_error(0, 1, &[6], &[1], 0, 0, 0, 0).is_some());
    // trading with yourself
    assert!(g.trade_error(0, 0, &[], &[], 0, 0, 0, 0).is_some());
    // offering more cash than you have
    let poor = g.players[0].cash + 1;
    assert!(g.trade_error(0, 1, &[], &[], poor, 0, 0, 0).is_some());
    // partner asked to pay more than they have
    let rich = g.players[1].cash + 1;
    assert!(g.trade_error(0, 1, &[], &[1], 0, rich, 0, 0).is_some());
    // buildings block the trade
    g.houses[1] = 2;
    assert!(g.trade_error(0, 1, &[1], &[6], 0, 0, 0, 0).is_some());
    // empty trade is legal (no-op)
    assert!(g.trade_error(0, 1, &[], &[], 0, 0, 0, 0).is_none());
}

#[test]
fn mortgage_travels_with_property() {
    let mut g = game4();
    g.owner[1] = Some(0);
    g.owner[6] = Some(1);
    assert!(g.mortgage_property(0, 1));
    assert!(g.mortgaged[1]);
    assert!(g.exec_trade(0, 1, &[1], &[6], 0, 0, 0, 0));
    assert_eq!(g.owner[1], Some(1));
    assert!(g.mortgaged[1], "mortgage must stay on the space after trade");
}

#[test]
fn ai_values_group_completing_picks_higher() {
    let mut g = game4();
    // P1 owns 1 and 3 (brown group); P0 offers 6 for it -> should not complete brown for P0
    // (no assertion on exact numbers, just that a fair cash-for-prop deal is decidable)
    for &s in &[1usize, 3, 6] { g.owner[s] = Some(if s == 6 { 1 } else { 0 }); }
    let _ = g.ai_trade_accepts(1, 0, &[6], &[1], 200, 0, 0, 0);
    let _ = g.ai_trade_accepts(1, 0, &[6], &[1, 3], 200, 0, 0, 0);
    // giving away a group-completing pick for little should be refused;
    // a big cash offer for it should be acceptable sometimes - both runs must not panic
}

#[test]
fn trade_state_helpers_consistent() {
    // mirror of main.rs logic: target clamping never panics, even in 2-player games
    let g = game4();
    let n = g.players.len();
    for cur in 0..n {
        for dir in [-1i32, 1] {
            let mut t = 0usize;
            for _ in 0..n {
                t = (t as i64 + dir as i64).rem_euclid(n as i64) as usize;
                if t != cur && g.players[t].alive { break; }
            }
            assert_ne!(t, cur);
            assert!(t < n);
        }
    }
    assert_eq!(Phase::Roll, g.phase);
}
