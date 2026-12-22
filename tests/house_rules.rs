//! Official-rules additions: auctions on decline, the house-rule toggles
//! (extra $200 on landing on GO, unlimited housing vs the bank's 32/12
//! supply) and the AI's behaviour inside an auction.

use monopoly3d_lib::game::{Game, Kind, Phase};

/// A declined lot goes to auction; the highest bidder pays the bank and
/// the interrupted turn resumes with the decliner.
#[test]
fn auction_decline_bid_win() {
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 3, 11);
    g.current = 0;
    g.phase = Phase::Buy;
    g.buy_space = Some(1); // brown lot, $60
    g.pass_buy();
    assert_eq!(g.phase, Phase::Auction);
    let a = g.auction.as_ref().unwrap();
    assert_eq!(a.space, 1);
    assert_eq!(a.turn, 1, "bidding starts left of the decliner");
    // player 1 opens the bidding
    assert!(g.auction_action(1, Some(10)));
    assert_eq!(g.auction.as_ref().unwrap().high_bid, 10);
    // player 2 raises; bidding comes back round to the decliner
    assert!(g.auction_action(2, Some(60)));
    assert_eq!(g.auction.as_ref().unwrap().high_bid, 60);
    // on the decliner's turn: too low and above cash are rejected
    assert!(!g.auction_action(0, Some(65)));
    assert!(!g.auction_action(0, Some(999999)));
    // officially the decliner may bid on his own lot - and he does
    assert!(g.auction_action(0, Some(70)));
    assert_eq!(g.auction.as_ref().unwrap().high_bid, 70);
    // both rivals pass out -> the decliner wins his own lot
    assert!(g.auction_action(1, None));
    assert!(g.auction_action(2, None));
    assert!(g.auction.is_none());
    assert_eq!(g.owner[1], Some(0));
    assert_eq!(g.players[0].cash, 1500 - 70);
    assert_eq!(g.phase, Phase::Roll);
    assert!(g.awaiting_end && g.current == 0, "the interrupted turn resumes");
}

/// With the auction rule switched off, a decline just leaves the lot.
#[test]
fn no_auction_rule_skips_the_auction() {
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 12);
    g.rules.auctions = false;
    g.current = 0;
    g.phase = Phase::Buy;
    g.buy_space = Some(1);
    g.pass_buy();
    assert_eq!(g.phase, Phase::Roll);
    assert!(g.auction.is_none());
    assert_eq!(g.owner[1], None);
}

/// An AI that declines triggers the auction too, and AI seats bid/pass
/// through the same engine call until it resolves.
#[test]
fn ai_decline_runs_an_auction() {
    let mut g = Game::new([Kind::Ai, Kind::Ai, Kind::Ai, Kind::Ai], 2, 5);
    g.current = 0;
    g.phase = Phase::Buy;
    g.buy_space = Some(1);
    g.players[0].cash = 40; // too poor to buy -> decline -> auction
    g.ai_next_action();
    assert_eq!(g.phase, Phase::Auction);
    let mut guard = 0;
    while g.phase == Phase::Auction && guard < 60 {
        g.ai_next_action();
        guard += 1;
    }
    assert_ne!(g.phase, Phase::Auction, "the auction must resolve");
    assert!(g.owner[1].is_some(), "somebody wins the lot");
}

/// Extra $200 for landing exactly on GO, on top of the pass-by salary.
#[test]
fn go_landing_bonus() {
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 3);
    g.rules.go_landing_bonus = true;
    g.players[0].pos = 38;
    g.move_player(0, 2); // wraps onto GO: +200 pass salary
    let after_pass = g.players[0].cash;
    g.resolve_tile(0, 0); // landing on GO: +200 extra with the rule on
    assert_eq!(g.players[0].cash, after_pass + 200);

    let mut g2 = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 3);
    g2.players[0].pos = 38;
    g2.move_player(0, 2);
    let pass_only = g2.players[0].cash;
    g2.resolve_tile(0, 0);
    assert_eq!(g2.players[0].cash, pass_only, "rule off: no landing bonus");
}

/// The bank's building supply (32 houses / 12 hotels) is enforced by
/// default and lifted by the unlimited-housing rule.
#[test]
fn housing_supply_capped_by_default() {
    // six COMPLETE colour groups: brown, light blue, pink, orange, red,
    // yellow - 17 lots in total
    let owned = [1usize, 3, 6, 8, 9, 11, 13, 14, 16, 18, 19, 21, 23, 24, 26, 27, 29];
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 4);
    for &s in &owned {
        g.owner[s] = Some(0);
    }
    // 15 lots at two houses + two at one = exactly the bank's 32 houses
    for &s in &[1usize, 3, 6, 8, 9, 11, 13, 14, 16, 18, 19, 21, 23, 24, 26] {
        g.houses[s] = 2;
    }
    g.houses[27] = 1;
    g.houses[29] = 1;
    g.players[0].cash = 100000;
    // every lot is at 2 with complete groups, so only the supply stops us
    assert!(!g.can_build(0, 1), "bank is out of houses at 32");
    assert!(!g.build_house(0, 1));
    g.rules.unlimited_housing = true;
    assert!(g.can_build(0, 1));
    assert!(g.build_house(0, 1));

    // hotels: 12 in the bank by default
    let mut h = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 4);
    for &s in &owned {
        h.owner[s] = Some(0);
        h.houses[s] = 3;
    }
    h.players[0].cash = 1000000;
    let mut built = 0;
    for &s in &owned {
        if h.build_house(0, s) {
            built += 1;
        }
    }
    assert_eq!(built, 12, "only 12 hotels exist in the bank");
    h.rules.unlimited_housing = true;
    assert!(h.build_house(0, owned[15]));
}


#[test]
fn sell_buildings_even_reverse_half_price() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 11);
    g.owner[1] = Some(0);
    g.owner[3] = Some(0); // brown group complete
    assert!(g.can_build(0, 1));
    g.build_house(0, 1);
    g.build_house(0, 3);
    g.build_house(0, 1); // [2,1]
    assert!(!g.can_sell(0, 3), "even reverse: cannot sell from the lower lot");
    let cash = g.players[0].cash;
    assert!(g.sell_house(0, 1));
    assert_eq!(g.houses[1], 1);
    assert_eq!(g.players[0].cash, cash + 25, "houses sell back at half price");
    g.mortgaged[3] = true;
    assert!(!g.can_build(0, 1), "official: no building in a mortgaged group");
}

#[test]
fn hotel_sell_returns_four_houses_from_bank() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 11);
    g.owner[1] = Some(0);
    g.owner[3] = Some(0);
    g.houses[1] = 4; // hotel standing
    let cash = g.players[0].cash;
    assert!(g.sell_house(0, 1));
    assert_eq!(g.houses[1], 4, "a hotel comes down to four houses");
    assert_eq!(g.players[0].cash, cash + 25);

    // with the bank stock nearly empty the hotel cannot come down
    let mut g2 = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 11);
    g2.owner[1] = Some(0);
    g2.owner[3] = Some(0);
    g2.houses[1] = 4;
    let mut placed = 0;
    for s in 0..40 {
        if placed >= 30 { break; }
        if s == 1 || s == 3 { continue; }
        g2.houses[s] = 2;
        placed += 2;
    }
    assert_eq!(g2.houses_built(), 30);
    assert!(!g2.sell_house(0, 1), "bank has no houses left to return");
}

#[test]
fn even_build_rule_and_uneven_option() {
    let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 11);
    g.owner[1] = Some(0);
    g.owner[3] = Some(0);
    assert!(g.build_house(0, 1));                 // [1,0]
    assert!(!g.build_house(0, 1), "even-build: 2-0 is not allowed");
    assert!(g.build_house(0, 3));                 // [1,1]
    assert!(g.build_house(0, 1));                 // [2,1]
    assert!(g.build_house(0, 3));                 // [2,2]
    assert!(g.build_house(0, 1));                 // [3,2]
    assert!(!g.build_house(0, 1), "even-build: hotel beside a 2 is not allowed");
    assert!(g.build_house(0, 3));                 // [3,3]
    assert!(g.build_house(0, 1));                 // [4,3] hotel + 3 is even
    // a hotel beside empty lots is the classic violation
    let mut g2 = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 11);
    g2.owner[1] = Some(0);
    g2.owner[3] = Some(0);
    g2.houses[1] = 4;
    assert!(!g2.build_house(0, 3), "hotel + empty lot violates even-build");
    // the house rule turns it off
    g2.rules.allow_uneven_build = true;
    assert!(g2.build_house(0, 3), "uneven building house rule allows it");
}
