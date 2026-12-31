//! Verify the official rule: 4 houses maximum per lot, 5th build = hotel.

use monopoly3d_lib::game::{Game, Kind};

#[test]
fn four_houses_then_hotel_on_fifth() {
    let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 11);
    g.owner[1] = Some(0);
    g.owner[3] = Some(0); // brown group complete
    g.players[0].cash = 10000;

    // build up to 4 houses on lot 1, keeping the group even
    for _ in 0..4 {
        assert!(g.build_house(0, 1), "should build house");
        if g.houses[3] < g.houses[1] {
            g.build_house(0, 3);
        }
    }
    assert_eq!(g.houses[1], 4, "4 houses standing");

    // the 5th build converts to a hotel (still stored as 4 internally)
    let cash_before = g.players[0].cash;
    assert!(g.build_house(0, 1), "5th build should succeed");
    assert_eq!(g.houses[1], 5, "hotel stored as 5");
    assert!(g.players[0].cash < cash_before, "hotel costs money");

    // no further builds possible
    assert!(!g.can_build(0, 1), "no building beyond hotel");
}
