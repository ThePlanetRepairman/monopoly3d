//! Dev-only visual check: render the board with a forced mid-game state to a
//! PPM file, no window and no menu clicking. Usage:
//!   cargo run --release --bin shot_dev [out.ppm]
//! Then: convert out.ppm out.png
use monopoly3d_lib::{game::{Game, Kind, Language}, render::{render, Camera, Scene}, scene};

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "shot.ppm".to_string());
    let (w, h) = (1121usize, 666usize);
    // MONO_LANG=nl|uk|de picks the board print, same as the main binary's
    // screenshot mode, so every language board can be eyeballed headless.
    let lang = std::env::var("MONO_LANG").ok()
        .and_then(|s| match s.as_str() {
            "nl" => Some(Language::Dutch),
            "uk" => Some(Language::British),
            "de" => Some(Language::German),
            _ => Some(Language::English),
        })
        .unwrap_or_default();
    let mut g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 42, lang);
    scene::set_lang(lang);
    // forced mid-game state: ownership across groups, a house stack, a hotel,
    // a mortgage, and one contest (player 1 standing on player 0's property)
    g.owner[1] = Some(0);
    g.owner[3] = Some(0);
    g.owner[6] = Some(1);
    g.owner[8] = Some(1);
    g.owner[9] = Some(1);
    g.owner[11] = Some(2);
    g.owner[13] = Some(2);
    g.owner[16] = Some(0);
    g.owner[18] = Some(2);
    g.owner[19] = Some(3);
    g.owner[21] = Some(3);
    g.owner[23] = Some(3);
    g.owner[24] = Some(1);
    g.owner[26] = Some(2);
    g.owner[27] = Some(2);
    g.owner[29] = Some(0);
    g.owner[31] = Some(1);
    g.owner[32] = Some(1);
    g.owner[34] = Some(2);
    g.owner[37] = Some(3);
    g.jail_holders[0] = Some(1); // violet keeps one card ...
    g.jail_holders[1] = Some(2); // ... teal the other
    g.houses[8] = 2;
    g.houses[9] = 5; // hotel
    g.houses[11] = 4; // four houses (new max before hotel)
    g.houses[16] = 1;
    g.mortgaged[1] = true;
    g.players[0].pos = 39;
    g.players[1].pos = 1; // contest: intruder on player 0's owned tile
    g.players[2].pos = 5;
    g.players[3].pos = 25;
    g.current = 1;

    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &g);
    let mut fb = vec![0u32; w * h];
    let mut zbuf = vec![f32::MAX; w * h];
    let cam = Camera::orbit([0.0, 0.0, 0.0], 15.0, 42.0, 20.0); // game defaults
    render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), w, h);
    monopoly3d_lib::render::post_aa(&mut fb, w, h);
    // overlay the in-game UI so the deed panel can be checked offline too
    monopoly3d_lib::ui::draw_game_ui(&mut fb, w, h, &g, "YOUR TURN", true,
        monopoly3d_lib::ui::IHit::None, 1.0, false, false, false, None, false);
    // MONO_SHOT=inspect also draws the left-side deed inspect popup with its
    // MORTGAGE/CLOSE buttons (space from MONO_INSPECT, default 1 = Mediterranean)
    if std::env::var("MONO_SHOT").as_deref() == Ok("inspect") {
        let space: usize = std::env::var("MONO_INSPECT").ok()
            .and_then(|s| s.parse().ok()).unwrap_or(1);
        monopoly3d_lib::ui::draw_deed_popup_at(&mut fb, w, h, &g, space,
            monopoly3d_lib::ui::deed_inspect_rect(w, h), true,
            monopoly3d_lib::ui::IHit::None);
    }

    let mut buf = Vec::with_capacity(w * h * 3 + 64);
    buf.extend_from_slice(format!("P6\n{} {}\n255\n", w, h).as_bytes());
    for &p in fb.iter() {
        buf.push((p >> 16) as u8);
        buf.push((p >> 8) as u8);
        buf.push(p as u8);
    }
    std::fs::write(&out, buf).expect("write ppm");
    println!("wrote {}", out);
}
