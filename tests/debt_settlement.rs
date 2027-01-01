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
