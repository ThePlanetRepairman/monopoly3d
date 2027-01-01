// The engine, renderer and UI live in the shared library so the browser
// client (webclient/) can reuse the exact same code compiled to wasm32.
use monopoly3d_lib::{boardtex, game, png, protocol, render, scene, ui};

use game::{Auction, FreeParkingRule, Game, Kind, Language, Phase, Rules};
use minifb::{Key, KeyRepeat, MouseButton, MouseMode, Window, WindowOptions};
use render::{Camera, Scene};
use ui::IHit;
use protocol::GameInfo;

use monopoly3d_lib::app::*;
use monopoly3d_lib::app::Key as AKey;

/// minifb key -> platform-neutral key
fn map_key(k: minifb::Key) -> Option<AKey> {
    use minifb::Key as M;
    Some(match k {
        M::Left => AKey::Left, M::Right => AKey::Right, M::Up => AKey::Up, M::Down => AKey::Down,
        M::Enter => AKey::Enter, M::Escape => AKey::Escape, M::Backspace => AKey::Backspace,
        M::Tab => AKey::Tab, M::Space => AKey::Space, M::Equal => AKey::Equal, M::Minus => AKey::Minus,
        M::LeftCtrl | M::RightCtrl => AKey::Ctrl,
        M::A => AKey::A, M::B => AKey::B, M::C => AKey::C, M::E => AKey::E, M::H => AKey::H,
        M::J => AKey::J, M::K => AKey::K, M::M => AKey::M, M::N => AKey::N, M::P => AKey::P,
        M::T => AKey::T, M::U => AKey::U, M::V => AKey::V, M::X => AKey::X, M::Y => AKey::Y,
        M::Key1 => AKey::Key1, M::Key2 => AKey::Key2, M::Key3 => AKey::Key3, M::Key4 => AKey::Key4,
        _ => return None,
    })
}

/// is a neutral key physically held right now?
fn held_key(window: &Window, k: AKey) -> bool {
    use minifb::Key as M;
    match k {
        AKey::Left => window.is_key_down(M::Left),
        AKey::Right => window.is_key_down(M::Right),
        AKey::Up => window.is_key_down(M::Up),
        AKey::Down => window.is_key_down(M::Down),
        AKey::Equal => window.is_key_down(M::Equal),
        AKey::Minus => window.is_key_down(M::Minus),
        AKey::Ctrl => window.is_key_down(M::LeftCtrl) || window.is_key_down(M::RightCtrl),
        _ => false,
    }
}

#[derive(Clone)]
struct DeskKeys(KeyChars);
impl minifb::InputCallback for DeskKeys {
    fn add_char(&mut self, c: u32) {
        if let Some(ch) = char::from_u32(c) { self.0.push(ch); }
    }
}

fn clipboard_read() -> Option<String> {
    let attempts: [&[&str]; 3] = [
        &["wl-paste", "--no-newline"],
        &["xclip", "-selection", "clipboard", "-o"],
        &["xsel", "--clipboard", "--output"],
    ];
    for args in attempts {
        if let Ok(out) = std::process::Command::new(args[0]).args(&args[1..]).output() {
            if out.status.success() {
                let t: String = String::from_utf8_lossy(&out.stdout)
                    .chars().filter(|c| !c.is_control())
                    .collect();
                let t = t.trim().to_string();
                if !t.is_empty() { return Some(t); }
            }
        }
    }
    None
}


fn to_rgb(fb: &[u32]) -> Vec<u8> {
    let mut rgbv = vec![0u8; fb.len() * 3];
    for (i, &px) in fb.iter().enumerate() {
        rgbv[i * 3] = (px >> 16) as u8;
        rgbv[i * 3 + 1] = (px >> 8) as u8;
        rgbv[i * 3 + 2] = px as u8;
    }
    rgbv
}

/// Render the three network screens (menu / lobby panel / join popup) to PNGs
/// so the UI can be checked without a live server.
fn net_shots(prefix: &str) {
    let preview = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 97531);
    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &preview);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 16.0, 48.0, 30.0);
    let kinds = [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai];
    let mut names: Vec<String> = Vec::new();

    // 1) network menu over the setup screen
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 4, &kinds, 0, Language::default(), ui::Hit::None, 0.35, false);
        let games = [
            GameInfo { name: "Friday Night".into(), players: 2, max_players: 4, host: Some("ANNA".into()), started: false, rules: Rules::default() },
            GameInfo { name: "Office Rivalry".into(), players: 1, max_players: 2, host: Some("KO".into()), started: true, rules: Rules::default() },
        ];
        let view = ui::NetMenuView {
            addr: "192.168.1.50",
            port: "7777",
            name: "Player-name",
            game: "",
            focus: Some(0),
            status: "CONNECTED - 2 GAME(S) ON THIS SERVER",
            status_err: false,
            connecting: false,
            connected: true,
            games: &games,
            rules: Rules::default(),
            show_server_btn: false,
            hover: ui::NetHit::Game(0),
        };
        ui::draw_net_menu(&mut fb, W, H, &view, 0.35);
        png::write_png(&format!("{}_menu.png", prefix), W, H, &to_rgb(&fb));
    }
    // 2) lobby panel (host, two players in)
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 4, &kinds, 0, Language::default(), ui::Hit::None, 0.35, true);
        names.push("Player-name".to_string());
        names.push("ANNA".to_string());
        let lobby = [Some(names[0].clone()), Some(names[1].clone()), None, None];
        let ready = [false, true, false, false];
        let view = ui::NetPanelView {
            room: "Friday Night",
            seat: 0,
            host_seat: 0,
            host: true,
            started: false,
            max_players: 3,
            net_active: false,
            status: "WAITING FOR PLAYERS - YOU CAN PLAY A LOCAL GAME",
            status_err: false,
            lobby: &lobby,
            ready: &ready,
            rules: Rules::default(),
        };
        ui::draw_net_panel(&mut fb, W, H, &view, Some(ui::NetPanelAction::Start), 0.35);
        png::write_png(&format!("{}_panel.png", prefix), W, H, &to_rgb(&fb));
    }
    // 3) join popup over the setup screen
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 4, &kinds, 0, Language::default(), ui::Hit::None, 0.35, true);
        let view = ui::NetPopupView {
            title: "PLAYERS READY",
            line1: "ANNA JOINED THE LOBBY",
            line2: "2/4 PLAYERS - READY TO PLAY?",
            line3: None,
            buttons: true,
            btn0: "JOIN NETWORK GAME",
            btn1: "NOT NOW",
        };
        ui::draw_net_popup(&mut fb, W, H, &view, Some(ui::NetPopupAction::Join), 0.35);
        png::write_png(&format!("{}_popup.png", prefix), W, H, &to_rgb(&fb));
    }
    // 4) waiting popup: host pressed START, lobby not full yet
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 4, &kinds, 0, Language::default(), ui::Hit::None, 0.35, true);
        let view = ui::NetPopupView {
            title: "WAITING",
            line1: "WAITING FOR OTHER PLAYERS TO BE READY",
            line2: "2/3 PLAYERS READY  -  YOU CAN PLAY A LOCAL GAME",
            line3: None,
            buttons: false,
            btn0: "",
            btn1: "",
        };
        ui::draw_net_popup(&mut fb, W, H, &view, None, 0.35);
        png::write_png(&format!("{}_waiting.png", prefix), W, H, &to_rgb(&fb));
    }
    // 5) local game with the network-waiting strip on top
    {
        let mut g = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 3, 4242);
        for _ in 0..12 { g.ai_next_action(); }
        let mut scene2 = Scene::new();
        scene::set_lang(g.language);
        scene::build_scene(&mut scene2, &g);
        let cam2 = Camera::orbit([0.0, 0.0, 0.0], 15.0, 42.0, 24.0);
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam2, &scene2, scene::board_textures(), W, H);
        ui::draw_board_labels(&mut fb, W, H, &g, &cam2, None);
        let prompt = prompt_for(&g, true);
        ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false, None, false);
        ui::draw_net_strip(&mut fb, W, H, "NETWORK: 'FRIDAY NIGHT' - WAITING FOR PLAYERS (2/3)", 0.35);
        png::write_png(&format!("{}_strip.png", prefix), W, H, &to_rgb(&fb));
    }
    println!("wrote {}_menu.png, {}_panel.png, {}_popup.png, {}_waiting.png, {}_strip.png", prefix, prefix, prefix, prefix, prefix);
}

fn screenshot_menu(path: &str) {
    let preview = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 97531);
    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &preview);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 16.0, 48.0, 30.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_setup(&mut fb, W, H, 4, &[Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 0, Language::default(), ui::Hit::None, 0.0, false);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {}", path);
}

fn tokens_shot(path: &str) {
    let kinds = [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai];
    let mut g = Game::new(kinds, 4, 99);
    // positions + camera can be overridden for geometry checks:
    // MONO_POS=1,15,23,37  MONO_CAM=x,y,z,dist,elev,azim
    let pos: Vec<usize> = std::env::var("MONO_POS").ok()
        .map(|s| s.split(',').filter_map(|p| p.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 3, 5, 7]);
    for (i, pl) in g.players.iter_mut().enumerate() {
        pl.pos = pos[i % pos.len()];
    }
    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &g);
    // close low camera looking at the bottom edge from outside (default)
    let cam = match std::env::var("MONO_CAM") {
        Ok(s) => {
            let v: Vec<f32> = s.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            Camera::orbit([v[0], v[1], v[2]], v[3], v[4], v[5])
        }
        Err(_) => Camera::orbit([0.0, 0.4, 3.9], 7.0, 28.0, 15.0),
    };
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);

    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {} {}x{}", path, W, H);
}

/// Dev tool: one frame with the BUILD / SELL menu up over a board that has
/// houses and a hotel - for UI layout work.
fn build_shot(path: &str) {
    let mut g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 12345, Language::English);
    g.owner[1] = Some(0);
    g.owner[3] = Some(0);
    g.houses[1] = 2;
    g.houses[3] = 1;
    g.players[0].cash = 1200;
    g.current = 0;
    let mut scene = Scene::new();
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
    let prompt = prompt_for(&g, true);
    ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false, None, false);
    ui::draw_build_menu(&mut fb, W, H, &g, g.current, IHit::None, 0);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {}", path);
}

fn screenshot(path: &str) {
    let kinds = [Kind::Ai, Kind::Ai, Kind::Ai, Kind::Ai];
    let lang = std::env::var("MONO_LANG").ok()
        .and_then(|s| match s.as_str() { "nl" => Some(Language::Dutch), "uk" => Some(Language::British), "de" => Some(Language::German), _ => Some(Language::English) })
        .unwrap_or_default();
    let mut g = Game::new_lang(kinds, 4, 12345, lang);
    // play a while so the board fills up
    let mut guard = 0;
    while g.phase != Phase::GameOver && g.turn_no < 45 && guard < 5000 {
        g.ai_next_action();
        guard += 1;
    }
    // give everyone some cash and build houses for a lively scene
    for pl in g.players.iter_mut() {
        pl.cash += 800;
    }
    for p in 0..g.players.len() {
        g.current = p;
        g.ai_build();
    }
    g.current = 0;

    let mut scene = Scene::new();
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
    let prompt = prompt_for(&g, true);
    ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false, None, false);

    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {}", path);
}

/// Dev tool: one frame of the game view with the BUY card up (pawn landed on
/// an unowned top-row property), rendered offscreen - for UI layout work.
fn screenshot_buy(path: &str) {
    let mut g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 12345, Language::English);
    g.current = 0; // the opening toss may have picked an AI player
    g.phase = Phase::Buy;
    g.buy_space = Some(24);
    g.players[0].pos = 24;
    let mut scene = Scene::new();
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    // MONO_CAM=x,y,z,dist,elev,azim to shoot other camera angles (the zoomed
    // landing view and rotated views are what pushed the board under a
    // top-band card)
    let cam = match std::env::var("MONO_CAM") {
        Ok(s) => {
            let v: Vec<f32> = s.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            Camera::orbit([v[0], v[1], v[2]], v[3], v[4], v[5])
        }
        Err(_) => Camera::orbit([0.0, 0.1, 0.0], 15.0, 42.0, 20.0),
    };
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
    ui::draw_game_ui(&mut fb, W, H, &g, "", true, IHit::None, 0.0, true, true, false, None, false);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {}", path);
}

/// Offscreen renders for the house-rules menu and the auction panel:
/// --rules-shot base.png writes base_menu.png / base_lobby.png /
/// base_auction.png next to the given path.
fn screenshot_rules(path: &str) {
    let kinds = [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai];
    let cam = Camera::orbit([0.0, 0.0, 0.0], 15.0, 42.0, 24.0);
    let mut scene = Scene::new();
    let mut g = Game::new(kinds, 3, 4242);
    for _ in 0..12 { g.ai_next_action(); }
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    let prefix = path.trim_end_matches(".png");

    // 1) start menu with the house-rules menu open over it
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 3, &kinds, 0, g.language, ui::Hit::None, 0.35, true);
        ui::draw_rules_menu(&mut fb, W, H, &Rules::default(), IHit::None, 0.35);
        png::write_png(&format!("{}_menu.png", prefix), W, H, &to_rgb(&fb));
    }
    // 2) lobby panel with the RULES button and the live rules summary
    {
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
        ui::draw_setup(&mut fb, W, H, 3, &kinds, 0, g.language, ui::Hit::None, 0.35, true);
        let lobby = [Some("GUEST".to_string()), Some("ANNA".to_string()), None, None];
        let ready = [true, false, false, false];
        let rules = Rules { auctions: true, go_landing_bonus: true, unlimited_housing: false, allow_uneven_build: false, free_parking: FreeParkingRule::TaxPot };
        let view = ui::NetPanelView {
            room: "Friday Night", seat: 0, host_seat: 0, host: true, started: false,
            max_players: 3, net_active: false, status: "WAITING FOR PLAYERS", status_err: false,
            lobby: &lobby, ready: &ready, rules,
        };
        ui::draw_net_panel(&mut fb, W, H, &view, Some(ui::NetPanelAction::Rules), 0.35);
        png::write_png(&format!("{}_lobby.png", prefix), W, H, &to_rgb(&fb));
    }
    // 3) in-game: the auction card docked in the right panel
    {
        g.phase = Phase::Auction;
        g.auction = Some(Auction { space: 1, high_bid: 40, high_bidder: Some(1), turn: 0, out: vec![2] });
        let mut scene2 = Scene::new();
        scene::set_lang(g.language);
        scene::build_scene(&mut scene2, &g);
        let mut fb = vec![0u32; W * H];
        let mut zbuf = vec![f32::MAX; W * H];
        render::render(&mut fb, &mut zbuf, &cam, &scene2, scene::board_textures(), W, H);
        ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
        ui::draw_game_ui(&mut fb, W, H, &g, "", true, IHit::AucBid(10), 0.35, false, false, true, None, false);
        png::write_png(&format!("{}_auction.png", prefix), W, H, &to_rgb(&fb));
    }
    println!("wrote {}_menu.png / {}_lobby.png / {}_auction.png", prefix, prefix, prefix);
}

/// Dev tool: one frame of a freshly started game with the opening-toss
/// winner line surfaced as the top pill (what note_toss does at game start).
fn screenshot_toss(path: &str) {
    let lang = std::env::var("MONO_LANG").ok()
        .and_then(|s| match s.as_str() { "nl" => Some(Language::Dutch), "uk" => Some(Language::British), "de" => Some(Language::German), _ => Some(Language::English) })
        .unwrap_or_default();
    let g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 4242, lang);
    // the toss winner line is exactly what note_toss picks up and shows
    let note = g.log.iter().rev()
        .find(|l| l.ends_with("TAKES THE FIRST TURN!"))
        .cloned().unwrap_or_default();
    let mut scene = Scene::new();
    scene::set_lang(g.language);
    scene::build_scene(&mut scene, &g);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam, None);
    ui::draw_game_ui(&mut fb, W, H, &g, &note, true, IHit::None, 0.0, true, true, false, None, false);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {} (pill: '{}')", path, note);
}

fn main() {
    // echo the build version so "am I running the right binary?" has an answer
    println!("MONOPOLY 3D client v{}", env!("CARGO_PKG_VERSION"));
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--build-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "build_menu.png".to_string());
        build_shot(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--dump-board") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "board_preview.png".to_string());
        let (w, h, data) = boardtex::paint(186);
        let mut rgb = vec![0u8; w * h * 3];
        for (i, p) in data.iter().enumerate() {
            rgb[i * 3] = (p >> 16) as u8;
            rgb[i * 3 + 1] = (p >> 8) as u8;
            rgb[i * 3 + 2] = *p as u8;
        }
        png::write_png(&path, w, h, &rgb);
        println!("wrote {} {}x{}", path, w, h);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--tokens-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "tokens.png".to_string());
        tokens_shot(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--menu-screenshot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "menu.png".to_string());
        screenshot_menu(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--netshots") {
        let prefix = args.get(pos + 1).cloned().unwrap_or_else(|| "net".to_string());
        net_shots(&prefix);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--screenshot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "monopoly.png".to_string());
        screenshot(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--buypopup-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "buypopup.png".to_string());
        screenshot_buy(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--toss-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "toss.png".to_string());
        screenshot_toss(&path);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--rules-shot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "rules.png".to_string());
        screenshot_rules(&path);
        return;
    }

    let mut app = App::fresh();

    let mut window = Window::new(
        "MONOPOLY 3D",
        W,
        H,
        WindowOptions {
            scale: minifb::Scale::X1,
            resize: false,
            ..Default::default()
        },
    )
    .expect("could not open window");
    window.set_target_fps(60);
    window.set_cursor_visibility(true);
    // event-level character feed: independent of frame rate
    window.set_input_callback(Box::new(DeskKeys(app.keyq.clone())));

    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    let mut scene = Scene::new();
    let mut last = std::time::Instant::now();

    while window.is_open() && !app.quit {
        // ---- platform input -> shared Input ----
        let now = std::time::Instant::now();
        let dt = now.duration_since(last).as_secs_f32().min(0.1);
        last = now;
        let mut inp = Input {
            chars: app.keyq.take(),
            pressed: window.get_keys_pressed(KeyRepeat::No).into_iter().filter_map(map_key).collect(),
            held: [AKey::Left, AKey::Right, AKey::Up, AKey::Down, AKey::Equal, AKey::Minus, AKey::Ctrl]
                .into_iter().filter(|k| held_key(&window, *k)).collect(),
            mouse: window.get_mouse_pos(MouseMode::Pass)
                .map(|(x, y)| (x as i64, y as i64))
                .filter(|(x, y)| *x >= 0 && *y >= 0 && (*x as usize) < W && (*y as usize) < H),
            clicked: window.was_left_clicked(),
            mouse_down: window.get_mouse_down(MouseButton::Left),
            paste: if (window.is_key_down(Key::LeftCtrl) || window.is_key_down(Key::RightCtrl))
                    && window.is_key_pressed(Key::V, KeyRepeat::No) { clipboard_read() } else { None },
        };
        frame(&mut app, dt, &mut inp, &mut fb, &mut zbuf, &mut scene);
        window.update_with_buffer(&fb, W, H).unwrap();
    }
}

#[cfg(test)]
mod rules_hit_tests {
    /// Regression: the house-rules menu draws `ig::RULES_ROWS` rows and the
    /// mouse hit test must answer a click for EVERY one of them. The
    /// free-parking row was once drawn but unclickable because the hit loop
    /// was still hardcoded to 4 rows.
    #[test]
    fn all_drawn_rules_rows_are_clickable() {
        use crate::ui::{ig, IHit};
        let (w, h) = (1024usize, 768usize);
        let c = crate::ui::HitCtx {
            w, h, buy: false, buy_rect: (0, 0, 0, 0), end: false,
            mort: false, mort_rows: 0, bld: false, bld_rows: 0,
            opt_open: false, game_over: false, trade: false,
            trade_await: false, trade_rows: 0, debt_banner: false, net_popup: false,
            net_panel: false, np_host: false, np_started: false,
            np_active: false, np_humans: 0, rules_menu: true, auc: false,
            roll_pill: false, roll_text: String::new(),
            deed_rects: Vec::new(), player_cards: Vec::new(), inspect_rect: None, inspect_actions: false,
        };
        for i in 0..ig::RULES_ROWS {
            let (x, y, rw, rh) = ig::rules_row(i, w, h);
            assert_eq!(ig::hit(x + rw / 2, y + rh / 2, &c), IHit::RulesRow(i),
                "rules row {} is drawn but not clickable", i);
        }
        let (dx, dy, dw, dh) = ig::rules_done(w, h);
        assert_eq!(ig::hit(dx + dw / 2, dy + dh / 2, &c), IHit::RulesDone);
    }

    /// The top prompt pill doubles as a click-to-roll button. The hit target
    /// must line up with the painted pill and only answer while it is live.
    #[test]
    fn roll_prompt_pill_is_clickable() {
        use crate::ui::{ig, IHit};
        let (w, h) = (1024usize, 768usize);
        let text = "PRESS  SPACE  TO ROLL THE DICE";
        let (x, y, rw, rh) = ig::prompt_pill(w, h, text);
        // sanity: the pill sits top-centre over the board, not off-screen
        assert!(y >= 0 && y + rh <= h as i64, "pill rect {}..{} off screen", y, y + rh);
        let c_on = crate::ui::HitCtx {
            w, h, buy: false, buy_rect: (0, 0, 0, 0), end: false,
            mort: false, mort_rows: 0, bld: false, bld_rows: 0,
            opt_open: false, game_over: false, trade: false,
            trade_await: false, trade_rows: 0, debt_banner: false, net_popup: false,
            net_panel: false, np_host: false, np_started: false,
            np_active: false, np_humans: 0, rules_menu: false, auc: false,
            roll_pill: true, roll_text: text.to_string(),
            deed_rects: Vec::new(), player_cards: Vec::new(), inspect_rect: None, inspect_actions: false,
        };
        // centre of the painted pill answers a roll
        assert_eq!(ig::hit(x + rw / 2, y + rh / 2, &c_on), IHit::Roll);
        // ...and so does a point near its left edge (whole rect is live)
        assert_eq!(ig::hit(x + 2, y + rh / 2, &c_on), IHit::Roll);
        // a click just below the pill is NOT a roll (no overshoot)
        assert_ne!(ig::hit(x + rw / 2, y + rh + 4, &c_on), IHit::Roll);
        // when the pill is not a roll button, the same point is inert
        let mut c_off = c_on.clone();
        c_off.roll_pill = false;
        assert_ne!(ig::hit(x + rw / 2, y + rh / 2, &c_off), IHit::Roll);
    }

    /// Regression: the deeds panel is drawn right below the viewed player's
    /// card and pushes every card underneath it further down. The click
    /// targets used to stay at the naive stacked positions, so clicking the
    /// drawn other-player cards hit nothing ("can't click other players in
    /// the right panel"). The targets must follow the panel shift.
    #[test]
    fn player_cards_below_deed_panel_are_clickable() {
        use crate::ui::{ig, IHit};
        use crate::game::{Game, Kind, TileKind};
        let (w, h) = (1024usize, 768usize);
        let mut g = Game::new([Kind::Human, Kind::Human, Kind::Ai, Kind::Ai], 2, 42);
        // give player 0 (the grid owner) a few properties so the panel has height
        let mut assigned = 0;
        for (s, tile) in crate::game::BOARD.iter().enumerate() {
            if assigned == 3 { break; }
            if tile.kind == TileKind::Property {
                g.owner[s] = Some(0);
                assigned += 1;
            }
        }
        assert_eq!(assigned, 3);
        let rects = crate::ui::player_card_rects(&g, 0, w, h);
        let layout = crate::ui::deed_panel_layout(&g, 0, w, h);
        // cards below the panel must start below the panel, not on top of it
        for i in 1..rects.len() {
            assert!(rects[i].1 >= layout.end_y,
                "player {} card target y={} overlaps the deed panel (ends at {})",
                i, rects[i].1, layout.end_y);
        }
        // and a click in the centre of each drawn card answers with that player
        let c = crate::ui::HitCtx {
            w, h, buy: false, buy_rect: (0, 0, 0, 0), end: false,
            mort: false, mort_rows: 0, bld: false, bld_rows: 0,
            opt_open: false, game_over: false, trade: false,
            trade_await: false, trade_rows: 0, debt_banner: false, net_popup: false,
            net_panel: false, np_host: false, np_started: false,
            np_active: false, np_humans: 0, rules_menu: false, auc: false,
            roll_pill: false, roll_text: String::new(),
            deed_rects: layout.cards.iter().map(|r| (r.x, r.y, r.w, r.h, r.space)).collect(),
            player_cards: rects,
            inspect_rect: None,
            inspect_actions: false,
        };
        for i in 0..2 {
            let (x, y, rw, rh) = c.player_cards[i];
            assert_eq!(ig::hit(x + rw / 2, y + rh / 2, &c), IHit::PlayerCard(i),
                "player {} card is drawn but its click target does not answer", i);
        }
    }
}


