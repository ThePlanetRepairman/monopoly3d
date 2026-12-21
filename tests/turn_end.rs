//! END TURN flow: after a move is resolved the turn waits for an explicit
//! end, so players get time to trade / mortgage / build before handing over.

use monopoly3d_lib::game::{Game, Kind, Phase};

#[test]
fn buy_holds_the_turn_until_end_turn() {
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 42);
    // the opening toss may hand the first turn to either player; this test
    // is about the END TURN flow, so pin the turn to player 0
    g.current = 0;
    // force a buy decision for player 0 (non-doubles roll)
    g.phase = Phase::Buy;
    g.buy_space = Some(1);
    g.dice = [3, 4];
    g.do_buy(0);
    assert!(g.awaiting_end, "turn must wait for END TURN after buying");
    assert_eq!(g.current, 0, "turn must not pass automatically");
    // a second roll while END TURN is pending is a no-op
    let pos = g.players[0].pos;
    g.roll();
    assert_eq!(g.players[0].pos, pos, "rolling while awaiting END TURN must do nothing");
    g.end_turn();
    assert_eq!(g.current, 1, "END TURN must pass the turn");
    assert!(!g.awaiting_end);
    // the second player can now act
    let pos1 = g.players[1].pos;
    g.roll();
    assert_ne!(g.players[1].pos, pos1, "second player must be able to roll");
}

#[test]
fn pass_and_doubles_behaviour() {
    // passing holds the turn - with auctions switched off
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 7);
    g.rules.auctions = false;
    g.current = 0; // pin: the toss may have picked player 1
    g.phase = Phase::Buy;
    g.buy_space = Some(3);
    g.dice = [2, 5];
    g.pass_buy();
    assert!(g.awaiting_end && g.current == 0);
    g.end_turn();
    assert_eq!(g.current, 1);

    // with the official auction rule on, a decline goes to auction and an
    // unsold lot hands the interrupted turn back to the decliner
    let mut g3 = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 7);
    g3.current = 0;
    g3.phase = Phase::Buy;
    g3.buy_space = Some(3);
    g3.dice = [2, 5];
    g3.pass_buy();
    assert_eq!(g3.phase, Phase::Auction);
    assert_eq!(g3.auction.as_ref().unwrap().space, 3);
    let t = g3.auction.as_ref().unwrap().turn;
    g3.auction_action(t, None); // the only other bidder passes out
    assert!(g3.auction.is_none(), "unsold lot ends the auction");
    assert_eq!(g3.phase, Phase::Roll);
    assert!(g3.awaiting_end && g3.current == 0, "the interrupted turn resumes");

    // doubles: the player rolls again, no END TURN in between
    let mut g2 = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 9);
    g2.current = 0;
    g2.phase = Phase::Buy;
    g2.buy_space = Some(1);
    g2.dice = [3, 3]; // doubles
    g2.do_buy(0);
    assert!(!g2.awaiting_end, "doubles: no END TURN, the player rolls again");
    assert_eq!(g2.current, 0, "doubles: the turn stays with the player");
}

#[test]
fn ai_ends_its_turn_and_hands_over() {
    let mut g = Game::new([Kind::Ai, Kind::Human, Kind::Ai, Kind::Ai], 2, 5);
    g.current = 0; // pin: the AI must be the one starting
    let mut guard = 0;
    while g.current == 0 && g.phase != Phase::GameOver && guard < 50 {
        guard += 1;
        g.ai_next_action();
    }
    assert_eq!(g.current, 1, "AI must end its turn and hand over to the human");
    assert!(!g.awaiting_end);
}

#[test]
fn opening_toss_decides_the_first_player() {
    // every new game opens with a die toss: deterministic per seed, the
    // winner is always one of the players, and the log says who
    for seed in [1u64, 5, 7, 42, 99, 12345, 987654] {
        let g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, seed);
        assert!(g.log.iter().any(|l| l.contains("FIRST TOSS")), "seed {}: no toss log", seed);
        assert!(g.log.iter().any(|l| l.contains("FIRST TURN")), "seed {}: no winner log", seed);
        assert!(g.current < 2, "seed {}: current {} out of range", seed, g.current);
        let g2 = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, seed);
        assert_eq!(g.current, g2.current, "toss must be deterministic for the same seed");
    }
    // four players: same guarantees
    let g = Game::new([Kind::Human; 4], 4, 777);
    assert!(g.current < 4);
    assert!(g.log.iter().any(|l| l.contains("FIRST TOSS")));
    assert!(g.log.iter().any(|l| l.contains("FIRST TURN")));
}
