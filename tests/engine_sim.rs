use monopoly3d_lib::game::{BOARD, Game, Kind, Phase};

#[test]
fn sim_two_buy_happy_players() {
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 42);
    let mut guard = 0;
    while g.phase != Phase::GameOver && guard < 100_000 {
        guard += 1;
        match g.phase {
            Phase::Roll => g.roll(),
            Phase::Buy => {
                if g.cur().cash >= BOARD[g.buy_space.unwrap()].price { g.do_buy(g.current); }
                else { g.pass_buy(); }
            }
            _ => break,
        }
    }
    eprintln!("turns={} phase={:?} guard={} cash=[{},{}] log_lines={}",
        g.turn_no, g.phase, guard, g.players[0].cash, g.players[1].cash, g.log.len());
    for l in g.log.iter().take(20) { eprintln!("{}", l); }
    let buys = g.log.iter().filter(|l| l.contains("BUYS")).count();
    eprintln!("BUYS in current log: {} (log trimmed to last 80)", buys);
}
