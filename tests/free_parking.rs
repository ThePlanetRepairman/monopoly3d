use monopoly3d_lib::game::{FreeParkingRule, Game, Kind, Rules};

fn two() -> Game {
    Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 42)
}

#[test]
fn default_rule_is_tax_pot() {
    assert_eq!(FreeParkingRule::default(), FreeParkingRule::TaxPot);
    assert_eq!(Rules::default().free_parking, FreeParkingRule::TaxPot);
}

#[test]
fn tax_pot_collects_fees_and_resets_on_landing() {
    let mut g = two();
    assert_eq!(g.pot, 0);
    // give player 0 enough cash to cover the fees without going into debt
    // (a fresh player with no assets and no trade partners is bankrupt on
    // any unpayable fee - that is the new official-rules behaviour)
    g.players[0].cash = 1500;
    // taxes / fines / fees collect in the pot (pay returns true only when
    // the player is out for good; an affordable debt settles immediately)
    assert!(!g.pay(0, None, 200, "income tax"));
    assert_eq!(g.phase, monopoly3d_lib::game::Phase::Roll);
    assert!(!g.pay(0, None, 50, "jail fine"));
    assert_eq!(g.pot, 250);
    // rents go to players, never into the pot
    assert!(!g.pay(0, Some(1), 50, "rent"));
    assert_eq!(g.pot, 250);
    // landing on FREE PARKING takes the whole pot and resets it
    let before = g.players[0].cash;
    g.players[0].pos = 20;
    g.resolve_tile(0, 0);
    assert_eq!(g.players[0].cash, before + 250);
    assert_eq!(g.pot, 0);
    // an empty pot pays nothing but logs
    g.players[0].pos = 20;
    let before = g.players[0].cash;
    g.resolve_tile(0, 0);
    assert_eq!(g.players[0].cash, before);
    assert!(g.log.iter().any(|l| l.contains("POT IS EMPTY")));
}

#[test]
fn bank_bonus_pays_fixed_amount_and_ignores_pot() {
    let mut g = two();
    g.rules.free_parking = FreeParkingRule::BankBonus;
    assert!(!g.pay(0, None, 200, "income tax"));
    assert_eq!(g.pot, 0); // pot not used by this rule
    let before = g.players[0].cash;
    g.players[0].pos = 20;
    g.resolve_tile(0, 0);
    assert_eq!(g.players[0].cash, before + 200);
}

#[test]
fn official_rule_does_nothing() {
    let mut g = two();
    g.rules.free_parking = FreeParkingRule::Official;
    assert!(!g.pay(0, None, 200, "income tax"));
    assert_eq!(g.pot, 0);
    let before = g.players[0].cash;
    g.players[0].pos = 20;
    g.resolve_tile(0, 0);
    assert_eq!(g.players[0].cash, before);
    assert_eq!(g.pot, 0);
}
