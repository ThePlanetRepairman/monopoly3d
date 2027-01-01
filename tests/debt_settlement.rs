use monopoly3d_lib::game::{BOARD, Game, Kind, Phase};

/// First space with the given price (only cheap colour lots cost 60/120).
fn space_priced(p: u32) -> usize {
    (1..40).find(|&i| BOARD[i].price == p).expect("no space with that price")
}

#[test]
fn debt_raised_by_mortgage_actually_reaches_the_creditor() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 7);
    // P1 owes P0 $160 rent but holds only $100 cash; one $120 lot
    // (mortgage value $60) covers the gap exactly.
    g.players[1].cash = 100;
    let lot = space_priced(120);
    g.owner[lot] = Some(1);

    // the rent debt opens Phase::Debt; no money moves yet
    assert!(!g.pay(1, Some(0), 160, "RENT ON TEST"));
    assert_eq!(g.phase, Phase::Debt);
    let creditor_before = g.players[0].cash;

    // P1 mortgages the lot -> cash 160 >= 160 -> the debt settles
    assert!(g.mortgage_property(1, lot));
    assert_eq!(g.phase, Phase::Roll);
    assert!(g.debt.is_none());

    // THE MONEY MUST ACTUALLY MOVE. (This is the regression: settle_debt
    // used to clear the debt without ever paying the creditor - every
    // debt-resolved-by-raising-money was silently forgiven.)
    assert_eq!(g.players[0].cash, creditor_before + 160,
        "creditor never received the rent - debt was silently forgiven");
    assert_eq!(g.players[1].cash, 0);
}

#[test]
fn bank_debt_goes_to_the_tax_pot_under_taxpot_rule() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 7);
    // default rules: FreeParkingRule::TaxPot - bank debts feed the pot
    g.players[1].cash = 10;
    let lot = space_priced(60);
    g.owner[lot] = Some(1);

    // $40 tax: cash 10 + mortgage 30 = 40 covers it exactly
    assert!(!g.pay(1, None, 40, "INCOME TAX"));
    assert_eq!(g.phase, Phase::Debt);
    assert_eq!(g.pot, 0);

    assert!(g.mortgage_property(1, lot));
    assert_eq!(g.phase, Phase::Roll);
    assert_eq!(g.pot, 40, "tax-pot debt never reached the pot");
    assert_eq!(g.players[1].cash, 0);
}

#[test]
fn bankruptcy_still_transfers_remaining_cash_and_property() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 7);
    g.players[1].cash = 10;
    let lot = space_priced(60);
    g.owner[lot] = Some(1);

    // a debt far beyond anything P1 can raise
    assert!(!g.pay(1, Some(0), 1000, "RENT ON TEST"));
    assert_eq!(g.phase, Phase::Debt);

    g.declare_bankruptcy();
    assert!(!g.players[1].alive);
    assert_eq!(g.players[1].cash, 0);
    assert_eq!(g.players[0].cash, 1510, "creditor must receive the remaining cash");
    assert_eq!(g.owner[lot], Some(0), "property must pass to the creditor");
}

// ---------------------------------------------------------------------------
// Regression tests for the "automatic building / liquidation" bug report:
// the engine must NEVER sell, mortgage, trade or build on a player's behalf.
// ---------------------------------------------------------------------------

#[test]
fn pay_never_auto_sells_buildings() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 7);
    // P1 completes the brown group and puts a HOTEL on Mediterranean Ave
    g.owner[1] = Some(1);
    g.owner[3] = Some(1);
    g.players[1].cash = 1000;
    for _ in 0..4 { assert!(g.build_house(1, 1)); assert!(g.build_house(1, 3)); }
    assert!(g.build_house(1, 1)); // hotel
    assert_eq!(g.houses[1], 5);
    // now P1 is short: a $60 debt with only $10 cash
    g.players[1].cash = 10;
    assert!(!g.pay(1, None, 60, "INCOME TAX"));
    assert_eq!(g.phase, Phase::Debt);
    // THE REGRESSION: the old engine auto-sold the biggest stack first -
    // the hotel silently came down to 4 houses and the cash just appeared
    // ("my hotel turned into 4 houses without my intervention").
    assert_eq!(g.houses[1], 5, "the engine must NOT auto-sell the hotel");
    assert_eq!(g.players[1].cash, 10, "no cash may appear without the player selling");
    // the player can still raise the money by selling it themselves
    assert!(g.sell_house(1, 1));
    assert_eq!(g.houses[1], 4);
    assert_eq!(g.players[1].cash, 35); // 10 + 50/2
}

#[test]
fn building_is_refused_while_a_debt_is_open() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 7);
    g.owner[1] = Some(0);
    g.owner[3] = Some(0);
    g.players[0].cash = 1000;
    assert!(g.build_house(0, 1));
    g.players[0].cash = 10;
    assert!(!g.pay(0, None, 60, "INCOME TAX"));
    assert_eq!(g.phase, Phase::Debt);
    // a debtor raises money (sell / mortgage / trade) - it may not spend
    // cash on new buildings while the debt is open
    assert!(!g.can_build(0, 1), "can_build must grey the + button out during a debt");
    assert!(!g.build_house(0, 1), "a debtor must not build while the debt is open");
    // selling still works (that IS how the money gets raised)
    assert!(g.sell_house(0, 1));
}

#[test]
fn ai_debt_never_forces_a_trade_on_a_human() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 7);
    // P1 (AI) owes the HUMAN $500 and holds only the brown group
    // (mortgage value $60 total). The old AI policy force-sold deeds to
    // the human for cash here - silently draining the human's wallet
    // ("I bought a deed from a bot" that it never agreed to).
    g.owner[1] = Some(1);
    g.owner[3] = Some(1);
    g.players[1].cash = 0;
    g.players[0].cash = 200;
    assert!(!g.pay(1, Some(0), 500, "RENT ON TEST"));
    assert_eq!(g.phase, Phase::Debt);
    for _ in 0..6 {
        if g.debt.is_none() || !g.players[1].alive { break; }
        g.ai_next_action();
    }
    assert!(!g.players[1].alive, "the AI debtor must go bankrupt, not force a trade");
    // the human never PAYS: 260 = 200 + the AI's own $60 mortgage money,
    // which the bankruptcy settlement hands to the creditor (the old bug
    // force-SOLD deeds to the human, draining the wallet instead)
    assert_eq!(g.players[0].cash, 260, "the human must never be force-charged for a deed");
    assert_eq!(g.owner[1], Some(0), "the deeds pass to the creditor");
}
