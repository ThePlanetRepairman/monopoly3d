// dev helper: render UI screens (game panel, trade menu, deed popup) to PPM
use monopoly3d_lib::game::{Game, Kind, Language};
use monopoly3d_lib::ui;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or("/tmp/ui.ppm".into());
    let which = args.get(2).cloned().unwrap_or_else(|| "all".into());
    let (w, h) = (1000usize, 666usize);
    let mut g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 7, Language::English);
    // player 0 owns a spread of groups + rails + a utility, with buildings
    // 1,3 = brown (2-card group, full); 6,8,9 = light blue; 11,13,14 = pink
    // (3-card groups, full); 19 = orange LAST only (must tilt RIGHT +25);
    // 23,24 = red slots 2+3 (middle straight + last right); 26 = yellow
    // FIRST only (-25 left); 39 = dark blue LAST only (+18 right)
    for &s in &[1usize, 3, 6, 8, 9, 11, 13, 14, 19, 23, 24, 26, 39] { g.owner[s] = Some(0); }
    g.houses[6] = 2; g.houses[8] = 3; g.mortgaged[14] = true;
    g.owner[5] = Some(0); g.owner[15] = Some(0); g.owner[12] = Some(0);
    // partner 1 owns a little so the trade menu has content
    g.owner[16] = Some(1); g.owner[18] = Some(1);
    g.jail_holders[0] = Some(0);
    g.jail_holders[1] = Some(2);
    g.current = 0;

    let mut fb = vec![0u32; w * h];
    let fill = |fb: &mut Vec<u32>| { for p in fb.iter_mut() { *p = 0x101422; } };
    fill(&mut fb);
    if which == "all" || which == "panel" {
        ui::draw_game_ui(&mut fb, w, h, &g, "YOUR TURN", true, ui::IHit::None, 0.0, false, false, false, None, false);
    }
    if which == "all" || which == "popup" {
        ui::draw_deed_popup(&mut fb, w, h, &g, 1);
    }
    if which == "debt" {
        // the debt banner: player 0 owes rent, is short on cash, and the
        // DECLARE BANKRUPTCY button + M/T hints must show (debt_me = true)
        use monopoly3d_lib::game::Phase;
        g.players[0].cash = 40;
        g.phase = Phase::Debt;
        g.debt = Some(monopoly3d_lib::game::Debt { p: 0, amount: 220, to: Some(1), why: "RENT ON ST. CHARLES PLACE".into() });
        ui::draw_game_ui(&mut fb, w, h, &g, "", true, ui::IHit::None, 0.35, false, false, false, None, true);
    }
    if which == "buyshort" {
        // the buy popup while short on cash: BUY greyed out, raise-money hint
        use monopoly3d_lib::game::Phase;
        g.players[0].cash = 30;
        g.phase = Phase::Buy;
        g.buy_space = Some(39);
        ui::draw_game_ui(&mut fb, w, h, &g, "", true, ui::IHit::None, 0.35, false, true, false, None, false);
    }
    if which == "all" || which == "popuprail" {
        let mut fb2 = vec![0u32; w * h];
        for p in fb2.iter_mut() { *p = 0x101422; }
        ui::draw_game_ui(&mut fb2, w, h, &g, "YOUR TURN", true, ui::IHit::None, 0.0, false, false, false, None, false);
        ui::draw_deed_popup(&mut fb2, w, h, &g, 25);
        fb = fb2;
    }
    if which == "all" || which == "trade" || which == "tradescroll" {
        if which == "tradescroll" {
            // give player 0 more than TRADE_MAX_ROWS properties and scroll
            // the give column down to verify the window + arrows
            for &s in &[17usize, 21, 22, 25, 27, 28, 29, 31, 32, 33, 35, 37] {
                g.owner[s] = Some(0);
            }
            g.owner[16] = Some(1); g.owner[18] = Some(1); g.owner[19] = Some(1);
        }
        let (your, theirs) = (g.player_props(0), g.player_props(1));
        let scroll = if which == "tradescroll" { 9 } else { 0 };
        ui::draw_trade_menu(&mut fb, w, h, &g, &ui::TradeView {
            your_props: &your, their_props: &theirs,
            give: &vec![1usize], get: &vec![16usize],
            cash_out: 100, cash_in: 0,
            give_jail: 1, get_jail: 0,
            your_jail: 1, their_jail: 0,
            your_name: &g.players[0].name, their_name: &g.players[1].name,
            your_color: g.players[0].color, their_color: g.players[1].color,
            await_resp: false, cur: g.language.cur(),
            give_scroll: scroll, get_scroll: 0,
        }, ui::IHit::None, 0.0);
    }
    let hdr = format!("P6\n{} {}\n255\n", w, h);
    let mut buf = hdr.into_bytes();
    for p in fb.iter() {
        buf.push((p >> 16 & 0xff) as u8);
        buf.push((p >> 8 & 0xff) as u8);
        buf.push(*p as u8);
    }
    std::fs::write(&out, buf).unwrap();
    println!("wrote {}", out);
}
