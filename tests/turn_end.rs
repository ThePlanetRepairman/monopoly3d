//! END TURN flow: after a move is resolved the turn waits for an explicit
//! end, so players get time to trade / mortgage / build before handing over.

use monopoly3d_lib::game::{Game, Kind, Phase};

#[test]
fn buy_holds_the_turn_until_end_turn() {
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 42);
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
    // passing also holds the turn
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 7);
    g.phase = Phase::Buy;
    g.buy_space = Some(3);
    g.dice = [2, 5];
    g.pass_buy();
    assert!(g.awaiting_end && g.current == 0);
    g.end_turn();
    assert_eq!(g.current, 1);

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
    let mut guard = 0;
    while g.current == 0 && g.phase != Phase::GameOver && guard < 50 {
        guard += 1;
        g.ai_next_action();
    }
    assert_eq!(g.current, 1, "AI must end its turn and hand over to the human");
    assert!(!g.awaiting_end);
}
