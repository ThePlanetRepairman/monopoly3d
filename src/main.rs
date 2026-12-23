// The engine, renderer and UI live in the shared library so the browser
// client (webclient/) can reuse the exact same code compiled to wasm32.
use monopoly3d_lib::{boardtex, game, netcommon, png, protocol, render, scene, ui};

use game::{BOARD, Auction, FreeParkingRule, Game, Kind, Language, Phase, Rules};
use minifb::{Key, KeyRepeat, MouseMode, Window, WindowOptions};
use render::{Camera, Scene};
use ui::IHit;
use netcommon::{FirstCmd, NetClient, NetCmd, NetEvent, parse_server_addr};
use protocol::GameInfo;

use monopoly3d_lib::app::*;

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


fn chat_type(app: &mut App, window: &Window) {
    let chars: Vec<char> = std::mem::take(&mut *app.keyq.0.lock().unwrap());
    for c in chars {
        if (c.is_ascii_graphic() || c == ' ') && app.net.chat_input.chars().count() < 96 {
            app.net.chat_input.push(c);
        }
    }
    if window.get_keys_pressed(KeyRepeat::No).contains(&Key::Backspace) {
        app.net.chat_input.pop();
    }
    if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
        let msg = app.net.chat_input.trim().to_string();
        if !msg.is_empty() {
            if app.net.room.is_empty() && app.net.name.trim().is_empty() {
                // no name, no chat: browsing players need a name set
                app.net.chat_input.clear();
            } else {
                let name = if app.net.room.is_empty() { app.net.name.trim().to_string() } else { String::new() };
                net_send(app, NetCmd::Say { msg, name });
                app.net.chat_input.clear();
            }
        }
    }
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
            GameInfo { name: "Friday Night".into(), players: 2, max_players: 4, host: Some("ANNA".into()), started: false },
            GameInfo { name: "Office Rivalry".into(), players: 1, max_players: 2, host: Some("KO".into()), started: true },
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
        ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false);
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
    ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false);
    ui::draw_build_menu(&mut fb, W, H, &g, IHit::None);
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
    ui::draw_game_ui(&mut fb, W, H, &g, &prompt, true, IHit::None, 0.0, false, true, false);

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
    ui::draw_game_ui(&mut fb, W, H, &g, "", true, IHit::None, 0.0, true, true, false);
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
        ui::draw_game_ui(&mut fb, W, H, &g, "", true, IHit::AucBid(10), 0.35, false, false, true);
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
    let mut g = Game::new_lang([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 4242, lang);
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
    ui::draw_game_ui(&mut fb, W, H, &g, &note, true, IHit::None, 0.0, true, true, false);
    png::write_png(path, W, H, &to_rgb(&fb));
    println!("wrote {} (pill: '{}')", path, note);
}

fn main() {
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

    let mut app = App {
        count: 2,
        kinds: [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai],
        sel: 0,
        lang: Language::default(),
        game: None,
        preview: Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 97531),
        cam_azim: 20.0,
        cam_elev: 42.0,
        cam_dist: 15.0,
        cam_auto: true,
        focus: 0.0,
        last_move: None,
        ai_timer: 1.0,
        time: 0.0,
        build_cycle: 0,

        mort_menu: false,
        build_menu: false,
        mort_sel: 0,
        rules: Rules::default(),
        rules_menu: false,
        opt_open: false,
        trade: TradeState::fresh(),
        net: NetState::fresh(),
        local_saved: None,
        resume_prompt_t: 0.0,
        keyq: KeyChars::default(),
        anim: None,
        buy_wait: 0.0,
        toss_note: String::new(),
        toss_t: 0.0,
        quit: false,
    };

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
    let lang_order = [Language::English, Language::Dutch, Language::British, Language::German];

    while window.is_open() && !app.quit {
        let now = std::time::Instant::now();
        let dt = now.duration_since(last).as_secs_f32().min(0.1);
        last = now;
        app.time += dt;

        // ---------------- network events ----------------
        net_poll(&mut app);

        // ---------------- walk animation ----------------
        let mut moving: Option<(usize, f32, f32, f32)> = None;
        if let Some(a) = app.anim.as_mut() {
            a.t += dt;
            let total = a.step_dur * (a.path.len() - 1) as f32;
            if a.t >= total {
                app.anim = None;
            } else {
                let f = a.t / a.step_dur;
                let k = (f.floor() as usize).min(a.path.len() - 2);
                let frac = (f - k as f32).clamp(0.0, 1.0);
                let (x0, z0) = scene::token_anchor(a.pi, a.path[k]);
                let (x1, z1) = scene::token_anchor(a.pi, a.path[k + 1]);
                let x = x0 + (x1 - x0) * frac;
                let z = z0 + (z1 - z0) * frac;
                let hop = (frac * std::f32::consts::PI).sin() * 0.26;
                moving = Some((a.pi, x, z, hop));
            }
        }
        let anim_active = app.anim.is_some();
        // buy-card timing: count the settle time only once the pawn has
        // fully landed on a property that is actually for sale
        let buy_pending = app.game.as_ref().map_or(false, |g| {
            g.phase == Phase::Buy && g.buy_space.is_some() && !g.cur().is_ai()
                && (!app.net.net_active || g.current == app.net.seat)
        });
        if anim_active || !buy_pending {
            app.buy_wait = 0.0;
        } else {
            app.buy_wait += dt;
        }
        app.toss_t = (app.toss_t - dt).max(0.0);
        if let Some((pi, x, z, _)) = moving {
            app.last_move = Some((pi, x, z));
        }
        if app.anim.is_none() && app.focus < 0.03 {
            app.last_move = None;
        }

        // ---------------- input & logic ----------------
        let mut want_build = false;
        let human_turn = app.game.as_ref().map(|g| g.phase != Phase::GameOver && !g.cur().is_ai()).unwrap_or(false);
        // modal menus block game hotkeys so nothing fires behind them
        let modal = app.opt_open || app.mort_menu || app.build_menu || app.trade.open
            || app.net.popup.is_some() || app.net.screen == NetScreen::Panel;

        if app.game.is_some() {
            let cur_ai = {
                let g = app.game.as_ref().unwrap();
                g.phase != Phase::GameOver && g.cur().is_ai()
            };

            if cur_ai && !anim_active && !app.net.net_active {
                app.ai_timer -= dt;
                if app.ai_timer <= 0.0 {
                    app.ai_timer = 0.85;
                    let before = snap_positions(app.game.as_ref().unwrap());
                    app.game.as_mut().unwrap().ai_next_action();
                    if let Some(a) = make_anim(app.game.as_ref().unwrap(), &before) {
                        app.anim = Some(a);
                    }
                }
            }

            // human actions
            let phase = app.game.as_ref().unwrap().phase;
            let awaiting_end = app.game.as_ref().unwrap().awaiting_end;
            if !cur_ai && phase != Phase::GameOver && !anim_active && !modal {
                let net_on = app.net.net_active;
                let my_turn = !net_on || app.game.as_ref().unwrap().current == app.net.seat;
                if net_on && my_turn {
                    // network game: send intentions for OUR seat only; the
                    // server validates and broadcasts the new state back
                    match phase {
                        Phase::Roll => {
                            let in_jail = app.game.as_ref().unwrap().cur().in_jail;
                            let jail_opts = app.game.as_ref().unwrap().has_jail_options();
                            if window.is_key_pressed(Key::J, KeyRepeat::No) && in_jail && jail_opts {
                                net_send(&mut app, NetCmd::Act { a: "jail".into(), space: None });
                            }
                            if window.is_key_pressed(Key::Space, KeyRepeat::No) && !awaiting_end {
                                net_send(&mut app, NetCmd::Act { a: "roll".into(), space: None });
                            }
                            if window.is_key_pressed(Key::E, KeyRepeat::No) && awaiting_end {
                                net_send(&mut app, NetCmd::Act { a: "end".into(), space: None });
                            }
                        }
                        Phase::Buy => {
                            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                                net_send(&mut app, NetCmd::Act { a: "buy".into(), space: None });
                            }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                                net_send(&mut app, NetCmd::Act { a: "pass".into(), space: None });
                            }
                        }
                        Phase::Auction => {
                            // on the bidder's turn: B +10, N +50, P pass out
                            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 10));
                                if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                            }
                            if window.is_key_pressed(Key::N, KeyRepeat::No) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 50));
                                if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                            }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                                auc_act(&mut app, None);
                            }
                        }
                        _ => {}
                    }
                    if window.is_key_pressed(Key::H, KeyRepeat::No) {
                        let pick = { let g = app.game.as_ref().unwrap(); build_pick(g, &mut app.build_cycle) };
                        match pick {
                            Some(s) => net_send(&mut app, NetCmd::Act { a: "build".into(), space: Some(s) }),
                            None => app.game.as_mut().unwrap().log("NOTHING TO BUILD (NEED A COMPLETE COLOR GROUP)".to_string()),
                        }
                    }
                }
                let human = !net_on && !app.game.as_ref().unwrap().cur().is_ai();
                if human {

                    match phase {
                        Phase::Roll => {
                            let in_jail = app.game.as_ref().unwrap().cur().in_jail;
                            let jail_opts = app.game.as_ref().unwrap().has_jail_options();
                            if window.is_key_pressed(Key::J, KeyRepeat::No) && in_jail && jail_opts {
                                app.game.as_mut().unwrap().pay_jail_fee();
                            }
                            if window.is_key_pressed(Key::Space, KeyRepeat::No) {
                                let before = snap_positions(app.game.as_ref().unwrap());
                                app.game.as_mut().unwrap().roll();
                                if let Some(a) = make_anim(app.game.as_ref().unwrap(), &before) {
                                    app.anim = Some(a);
                                }
                            }
                            if window.is_key_pressed(Key::E, KeyRepeat::No) && awaiting_end {
                                app.game.as_mut().unwrap().end_turn();
                            }
                        }
                        Phase::Buy => {
                            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                                let cur = app.game.as_ref().unwrap().current;
                                app.game.as_mut().unwrap().do_buy(cur);
                            }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                                app.game.as_mut().unwrap().pass_buy();
                            }
                        }
                        Phase::Auction => {
                            if window.is_key_pressed(Key::B, KeyRepeat::No) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 10));
                                if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                            }
                            if window.is_key_pressed(Key::N, KeyRepeat::No) {
                                let amt = app.game.as_ref().map(|g| auc_bid_amount(g, 50));
                                if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                            }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) {
                                auc_act(&mut app, None);
                            }
                        }
                        _ => {}
                    }
                    if window.is_key_pressed(Key::H, KeyRepeat::No) {
                        want_build = true;
                    }
                }
            }

            if app.game.as_ref().unwrap().phase == Phase::GameOver
                && !app.net.net_active
                && window.is_key_pressed(Key::N, KeyRepeat::No)
            {
                app.game = None;
            }
        }
        if want_build {
            human_build(&mut app);
        }

        // ---- mouse state ----
        // Position: Pass mode + manual bounds check so hover doesn't stick to
        // the window edge when the cursor is outside (Clamp clamped out-of-bounds
        // coordinates and caused phantom hovers/clicks near the border).
        let mpos = window
            .get_mouse_pos(MouseMode::Pass)
            .map(|(x, y)| (x as i64, y as i64))
            .filter(|(x, y)| *x >= 0 && *y >= 0 && (*x as usize) < W && (*y as usize) < H);
        // Click: event-latched in the vendored minifb, so even a fast
        // press+release that happens between two frames still registers.
        let mouse_clicked = window.was_left_clicked();

        // ---- shoutbox ----
        // C toggles the box (anywhere while connected); clicking it focuses
        // the input; while focused it swallows ALL game/menu input.
        let shout_vis = shoutbox_visible(&app);
        if window.is_key_pressed(Key::C, KeyRepeat::No) && !app.net.chat_focus
            && (app.net.connected || !app.net.room.is_empty())
        {
            app.net.chat_open = !app.net.chat_open;
            if !app.net.chat_open {
                app.net.chat_focus = false;
                app.net.chat_input.clear();
            }
        }
        let shout_shift = if buy_card_up(&app) || auc_up(&app) { ui::ig::BUY_CARD_H + 8 } else { 0 };
        let shout_in = mpos.map_or(false, |(mx, my)| ui::in_shoutbox(mx, my, W, H, shout_shift));
        if shout_vis && mouse_clicked && shout_in && !app.net.chat_focus {
            app.net.chat_focus = true;
            app.keyq.0.lock().unwrap().clear();
        }
        if app.net.chat_focus && shout_vis {
            if mouse_clicked && !shout_in {
                app.net.chat_focus = false;
            } else {
                chat_type(&mut app, &window);
            }
        } else if app.game.is_none() {
            let nsc = app.net.screen;
            let popup_on = app.net.popup.is_some();
            if nsc != NetScreen::Menu {
                // never keep characters typed outside the menu's text fields
                app.keyq.0.lock().unwrap().clear();
            }
            if popup_on {
                // ---- popup: modal over the menu, kind-aware ----
                let kind_join = matches!(app.net.popup, Some(NetPopup::Joined(_)));
                let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                let passive = matches!(app.net.popup,
                    Some(NetPopup::Waiting) | Some(NetPopup::Started)
                        | Some(NetPopup::Ended(_)) | Some(NetPopup::Left(_)));
                let hov = mpos.and_then(|(mx, my)| ui::net_popup_hit(mx, my, W, H));
                if mouse_clicked || (passive && !window.get_keys_pressed(KeyRepeat::No).is_empty()) {
                    if kind_join && hov == Some(ui::NetPopupAction::Join) { net_enter_game(&mut app); }
                    else if kind_resume && hov == Some(ui::NetPopupAction::Join) { net_resume_saved(&mut app); }
                    else if kind_resume && hov == Some(ui::NetPopupAction::Later) { net_keep_saved(&mut app); }
                    else { app.net.popup = None; }
                }
                if !passive {
                    if window.is_key_pressed(Key::Y, KeyRepeat::No) {
                        if kind_resume { net_resume_saved(&mut app); } else { net_enter_game(&mut app); }
                    }
                    if window.is_key_pressed(Key::N, KeyRepeat::No) && kind_resume {
                        net_keep_saved(&mut app);
                    }
                }
            } else if nsc == NetScreen::Menu {
                // ---- network menu: text fields + buttons ----
                let nh = mpos.map(|(mx, my)| ui::net_menu_hit(mx, my, W, H)).unwrap_or(ui::NetHit::None);
                if mouse_clicked {
                    match nh {
                        ui::NetHit::Field(i) => app.net.focus = Some(i),
                        ui::NetHit::Connect => net_connect(&mut app),
                        ui::NetHit::Host => net_host_game(&mut app),
                        ui::NetHit::Join => net_join_game(&mut app),
                        ui::NetHit::Game(i) => {
                            let req = app.net.games.get(i)
                                .filter(|g| !g.started && app.net.connected)
                                .map(|g| (g.name.clone(), net_player_name(&app)));
                            if let Some((game, name)) = req {
                                app.net.status = format!("JOINING '{}' ...", game);
                                app.net.status_err = false;
                                net_send(&mut app, NetCmd::JoinGame { game, name });
                            }
                        }
                        ui::NetHit::Back => { app.net.screen = NetScreen::Off; app.net.focus = None; }
                        ui::NetHit::None => app.net.focus = None,
                    }
                }
                if let Some(f) = app.net.focus {
                    // Ctrl+V: paste from the system clipboard (IP / URL / names)
                    let ctrl = window.is_key_down(Key::LeftCtrl) || window.is_key_down(Key::RightCtrl);
                    if ctrl && window.is_key_pressed(Key::V, KeyRepeat::No) {
                        let lim = net_field_limit(f);
                        let ok = net_field_ok(f);
                        match clipboard_read() {
                            Some(txt) => {
                                let field = net_field_mut(&mut app, f);
                                for c in txt.chars() {
                                    if ok(c) && field.chars().count() < lim { field.push(c); }
                                }
                                app.net.status = "PASTED FROM CLIPBOARD".into();
                                app.net.status_err = false;
                            }
                            None => {
                                app.net.status = "NO CLIPBOARD TOOL (INSTALL XCLIP, XSEL OR WL-PASTE)".into();
                                app.net.status_err = true;
                            }
                        }
                    }
                    // typed characters arrive via the minifb input callback
                    let chars: Vec<char> = std::mem::take(&mut *app.keyq.0.lock().unwrap());
                    let lim = net_field_limit(f);
                    let ok = net_field_ok(f);
                    let field = net_field_mut(&mut app, f);
                    for c in chars {
                        if ok(c) && field.chars().count() < lim { field.push(c); }
                    }
                    if window.get_keys_pressed(KeyRepeat::No).contains(&Key::Backspace) {
                        field.pop();
                    }
                } else {
                    // no field focused: drop stale characters so they never
                    // land in a field later
                    app.keyq.0.lock().unwrap().clear();
                }
            } else if nsc == NetScreen::Panel {
                // ---- lobby panel over the menu ----
                if app.rules_menu {
                    // the rules menu is modal on top of the lobby: only its
                    // rows / DONE answer, clicks must never reach the lobby
                    // buttons underneath
                    if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                        app.rules_menu = false;
                    }
                    if mouse_clicked {
                        let ih = mpos.map(|(mx, my)| ui::ig::hit(mx, my, &rules_menu_hitctx(&app, true))).unwrap_or(IHit::None);
                        match ih {
                            IHit::RulesRow(i) => toggle_rules(&mut app, i),
                            IHit::RulesDone => { app.rules_menu = false; }
                            _ => {}
                        }
                    }
                } else {
                    let act = {
                        let pv = net_panel_view(&app);
                        mpos.and_then(|(mx, my)| ui::net_panel_hit(mx, my, &pv, W, H))
                    };
                    if mouse_clicked {
                        if let Some(a) = act { net_panel_action(&mut app, a); }
                    }
                }
            } else if let Some((mx, my)) = mpos {
                if app.rules_menu {
                    // the house-rules menu is modal on top of the start menu:
                    // only its rows / DONE answer, clicks must never reach the
                    // player rows or the START button underneath
                    if mouse_clicked {
                        let ih = ui::ig::hit(mx, my, &rules_menu_hitctx(&app, false));
                        match ih {
                            IHit::RulesRow(i) => toggle_rules(&mut app, i),
                            IHit::RulesDone => { app.rules_menu = false; }
                            _ => {}
                        }
                    }
                } else {
                let hov = ui::layout::hit(mx, my, app.count);

                match hov {
                    ui::Hit::Row(i) | ui::Hit::Pill(i) if i < app.count => app.sel = i,
                    _ => {}
                }
                if mouse_clicked {
                    match hov {
                        ui::Hit::Count(n) => { app.count = n; app.sel = app.sel.min(n - 1); }
                        ui::Hit::Row(i) | ui::Hit::Pill(i) if i < app.count => {
                            app.kinds[i] = match app.kinds[i] { Kind::Human => Kind::Ai, Kind::Ai => Kind::Human };
                        }
                        ui::Hit::Lang(li) => { app.lang = lang_order[li]; }
                        ui::Hit::Net => {
                            if app.net.client.is_some() { app.net.screen = NetScreen::Panel; }
                            else { app.net.screen = NetScreen::Menu; }
                            app.net.focus = None;
                        }
                        ui::Hit::Rules => { app.rules_menu = true; }
                        ui::Hit::Start => {
                            let seed = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH).unwrap()
                                .as_nanos() as u64;
                            app.game = Some(Game::new_lang(app.kinds, app.count, seed, app.lang));
                            app.game.as_mut().unwrap().rules = app.rules;
                            note_toss(&mut app);
                            app.ai_timer = 1.0;
                            app.mort_menu = false; app.build_menu = false;
                            app.opt_open = false;
                            trade_clear(&mut app);
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            // reset camera: the menu auto-rotates cam_azim, so without
                            // this the game could start viewed from the "back side"
                            app.cam_azim = 20.0;
                            app.cam_elev = 42.0;
                            app.cam_dist = 15.0;
                        }
                        _ => {}
                    }
                }
                }
            }

            // ---- keyboard (setup only) ----
            if nsc == NetScreen::Off && !popup_on {
            if window.is_key_pressed(Key::Up, KeyRepeat::No) && app.sel > 0 { app.sel -= 1; }
            // sel == count selects the language row
            if window.is_key_pressed(Key::Down, KeyRepeat::No) && app.sel + 1 <= app.count { app.sel += 1; }
            if app.sel < app.count {
                if window.is_key_pressed(Key::Left, KeyRepeat::No) || window.is_key_pressed(Key::Right, KeyRepeat::No) {
                    app.kinds[app.sel] = match app.kinds[app.sel] {
                        Kind::Human => Kind::Ai,
                        Kind::Ai => Kind::Human,
                    };
                }
            } else {
                // language row: cycle US -> NL -> UK -> DE -> US
                if window.is_key_pressed(Key::Right, KeyRepeat::No) || window.is_key_pressed(Key::Left, KeyRepeat::No) {
                    let cur = lang_order.iter().position(|&l| l == app.lang).unwrap_or(0);
                    let dir = if window.is_key_pressed(Key::Right, KeyRepeat::No) { 1 } else { 3 };
                    app.lang = lang_order[(cur + dir) % 4];
                }
            }
            if window.is_key_pressed(Key::Key2, KeyRepeat::No) { app.count = 2; app.sel = app.sel.min(1); }
            if window.is_key_pressed(Key::Key3, KeyRepeat::No) { app.count = 3; app.sel = app.sel.min(2); }
            if window.is_key_pressed(Key::Key4, KeyRepeat::No) { app.count = 4; app.sel = app.sel.min(3); }
            if app.rules_menu && window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                app.rules_menu = false;
            } else if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                let seed = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH).unwrap()
                    .as_nanos() as u64;
                app.game = Some(Game::new_lang(app.kinds, app.count, seed, app.lang));
                app.game.as_mut().unwrap().rules = app.rules;
                note_toss(&mut app);
                app.ai_timer = 1.0;
                app.mort_menu = false; app.build_menu = false;
                app.opt_open = false;
                trade_clear(&mut app);
                app.anim = None;
                app.focus = 0.0;
                app.last_move = None;
            }
            }
        } else {
            // the game ending closes any open menu
            if app.game.as_ref().unwrap().phase == Phase::GameOver
                && (app.trade.open || app.trade.await_resp)
            {
                trade_clear(&mut app);
            }

            // ---- in-game menus (options / trade / mortgage) ----
            // hit-test context for everything visible in-game
            let (buy_showing, end_show, mort_rows, game_over, trade_rows, auc_showing) = {
                let g = app.game.as_ref().unwrap();
                let my_seat_turn = !app.net.net_active || g.current == app.net.seat;
                // the buy popup belongs to the player whose turn it is only,
                // and only after the pawn has stood on the property a beat
                let human_buy = buy_card_up(&app);
                let end_show = g.phase == Phase::Roll && g.awaiting_end && !g.cur().is_ai()
                    && my_seat_turn && !anim_active;
                let tgt = app.trade.target.min(g.players.len() - 1);
                let tr = if app.trade.open {
                    g.player_props(g.current).len().max(g.player_props(tgt).len())
                } else { 0 };
                let auc_showing = g.phase == Phase::Auction;
                (human_buy && g.buy_space.is_some(), end_show, g.player_props(g.current).len(),
                 g.phase == Phase::GameOver, tr, auc_showing)
            };
            // popup over the game: kind-aware; passive notices dismiss on
            // any key, Y/N answer the interactive ones
            if app.net.popup.is_some() {
                let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                let kind_trade = matches!(app.net.popup, Some(NetPopup::TradeOffer { .. }));
                let passive = matches!(app.net.popup,
                    Some(NetPopup::Waiting) | Some(NetPopup::Started)
                        | Some(NetPopup::Ended(_)) | Some(NetPopup::Left(_)));
                if passive && !window.get_keys_pressed(KeyRepeat::No).is_empty() {
                    app.net.popup = None;
                } else if !passive {
                    if window.is_key_pressed(Key::Y, KeyRepeat::No) {
                        if kind_trade {
                            net_send(&mut app, NetCmd::TradeResp { ok: true });
                            app.net.popup = None;
                        } else if kind_resume { net_resume_saved(&mut app); } else { net_enter_game(&mut app); }
                    }
                    if window.is_key_pressed(Key::N, KeyRepeat::No) && (kind_resume || kind_trade) {
                        if kind_trade {
                            net_send(&mut app, NetCmd::TradeResp { ok: false });
                            app.net.popup = None;
                        } else {
                            net_keep_saved(&mut app);
                        }
                    }
                }
            }
            // the house-rules menu closes with Escape / Enter like other menus
            let rules_was_open = app.rules_menu;
            if rules_was_open
                && (window.is_key_pressed(Key::Escape, KeyRepeat::No)
                    || window.is_key_pressed(Key::Enter, KeyRepeat::No))
            {
                app.rules_menu = false;
            }
            // Escape peels back one layer: an open sub-menu closes first, then
            // an in-play game (or a joined net room) is abandoned back to the
            // start menu. Only the start menu itself exits the program.
            if !rules_was_open && window.is_key_pressed(Key::Escape, KeyRepeat::No) {
                if escape_press(&mut app) {
                    app.quit = true;
                }
            }
            if app.net.popup.is_none() && window.is_key_pressed(Key::Tab, KeyRepeat::No) {
                app.opt_open = !app.opt_open;
                if app.opt_open { app.mort_menu = false; app.build_menu = false; trade_clear(&mut app); }
            }
            // T opens/closes the trade menu: your turn only, no buy popup up
            if window.is_key_pressed(Key::T, KeyRepeat::No)
                && human_turn && !anim_active && !buy_showing && app.net.popup.is_none()
            {
                if app.net.net_active && app.trade.await_resp {
                    // T while waiting: withdraw the pending network offer
                    net_send(&mut app, NetCmd::TradeCancel);
                    app.trade.await_resp = false;
                } else if app.trade.open {
                    trade_clear(&mut app);
                } else {
                    open_trade_menu(&mut app);
                }
            }
            let hctx = ui::HitCtx {
                bld: app.build_menu,
                bld_rows: app.game.as_ref().map(|g| g.build_menu_spaces(g.current).len()).unwrap_or(0),
                w: W, h: H,
                buy: buy_showing,
                buy_rect: ui::ig::buy_slot(W, H),
                end: end_show,
                mort: app.mort_menu,
                mort_rows,
                opt_open: app.opt_open,
                game_over,
                trade: app.trade.open,
                trade_await: app.trade.await_resp,
                trade_rows,
                net_popup: app.net.popup.is_some(),
                net_panel: app.net.screen == NetScreen::Panel,
                rules_menu: app.rules_menu,
                auc: auc_showing,
                np_host: app.net.host,
                np_started: app.net.started,
                np_active: app.net.net_active,
                np_humans: ui::lobby_humans(&app.net.lobby),
            };
            let ihit = match mpos {
                Some((mx, my)) => ui::ig::hit(mx, my, &hctx),
                None => IHit::None,
            };
            if mouse_clicked {
                // a passive notice swallows the click and disappears
                if matches!(app.net.popup,
                    Some(NetPopup::Waiting) | Some(NetPopup::Started)
                        | Some(NetPopup::Ended(_)) | Some(NetPopup::Left(_)))
                    && !matches!(ihit, IHit::NetPopup(_))
                {
                    app.net.popup = None;
                }
                // clicking the green network strip parks the local game and
                // opens the lobby panel - the connection stays alive
                if app.game.is_some() && !buy_showing && app.net.connected
                    && !app.net.net_active && !app.net.lobby.is_empty()
                    && !app.net.started && app.net.popup.is_none()
                {
                    if let Some((mx, my)) = mpos {
                        let (sx, sy, sw, sh) = ui::net_strip_rect(&net_waiting_line(&app));
                        if mx >= sx && mx < sx + sw && my >= sy && my < sy + sh {
                            park_local_for_net(&mut app);
                        }
                    }
                }
                match ihit {
                    IHit::Buy => {
                        // in a network game the click is an INTENTION: the
                        // server decides, the client never mutates game state
                        if app.net.net_active {
                            net_send(&mut app, NetCmd::Act { a: "buy".into(), space: None });
                        } else if let Some(g) = app.game.as_mut() {
                            g.do_buy(g.current);
                        }
                    }
                    IHit::Pass => {
                        if app.net.net_active {
                            net_send(&mut app, NetCmd::Act { a: "pass".into(), space: None });
                        } else if let Some(g) = app.game.as_mut() {
                            g.pass_buy();
                        }
                    }
                    IHit::EndTurn => {
                        let my = {
                            let g = app.game.as_ref().unwrap();
                            !app.net.net_active || g.current == app.net.seat
                        };
                        if my && !anim_active {
                            if app.net.net_active {
                                net_send(&mut app, NetCmd::Act { a: "end".into(), space: None });
                            } else {
                                app.game.as_mut().unwrap().end_turn();
                            }
                        }
                    }
                    IHit::MortRow(k) => { app.mort_sel = k; }
                    IHit::BldClose => app.build_menu = false,
                    IHit::BldPlus(k) | IHit::BldSell(k) => {
                        let plus = ihit == IHit::BldPlus(k);
                        let s = match app.game.as_ref() {
                            Some(g) => g.build_menu_spaces(g.current).get(k).copied(),
                            None => None,
                        };
                        if let Some(s) = s {
                            if app.net.net_active {
                                // the server validates and applies the transaction
                                net_send(&mut app, NetCmd::Act {
                                    a: if plus { "build" } else { "sell" }.into(),
                                    space: Some(s),
                                });
                            } else if let Some(g) = app.game.as_mut() {
                                let p = g.current;
                                let ok = if plus { g.build_house(p, s) } else { g.sell_house(p, s) };
                                if !ok {
                                    g.log(format!("{} NOT POSSIBLE HERE",
                                        if plus { "BUILD" } else { "SELL" }));
                                }
                            }
                        }
                    }
                    IHit::MortMort | IHit::MortUnmort => {
                        let unm = ihit == IHit::MortUnmort;
                        let target = {
                            let g = app.game.as_ref().unwrap();
                            let props = g.player_props(g.current);
                            if app.mort_sel < props.len() { Some(props[app.mort_sel]) } else { None }
                        };
                        if let Some(s) = target {
                            if app.net.net_active {
                                // the server validates and applies the action
                                net_send(&mut app, NetCmd::Act {
                                    a: if unm { "unmortgage" } else { "mortgage" }.into(),
                                    space: Some(s),
                                });
                            } else if let Some(g) = app.game.as_mut() {
                                let p = g.current;
                                let ok = if unm { g.unmortgage_property(p, s) } else { g.mortgage_property(p, s) };
                                if !ok {
                                    g.log(if unm { "CANNOT UNMORTGAGE (NOT ENOUGH CASH)".to_string() }
                                         else { "CANNOT MORTGAGE (ALREADY MORTGAGED OR BUILDINGS BUILT)".to_string() });
                                }
                            }
                        }
                    }
                    IHit::OptPill => {
                        app.opt_open = !app.opt_open;
                        if app.opt_open { app.mort_menu = false; app.build_menu = false; }
                    }
                    IHit::Opt(i) => match i {
                        0 => {
                            // cycle language US -> NL -> UK -> DE
                            let cur = lang_order.iter().position(|&l| l == app.lang).unwrap_or(0);
                            app.lang = lang_order[(cur + 1) % 4];
                            if let Some(g) = app.game.as_mut() { g.language = app.lang; }
                        }
                        1 => app.cam_auto = !app.cam_auto,
                        2 => {
                            // NETWORK: open the lobby panel when connected
                            app.opt_open = false;
                            if app.net.client.is_some() {
                                app.net.screen = NetScreen::Panel;
                            } else if let Some(g) = app.game.as_mut() {
                                g.log("NOT CONNECTED TO A SERVER".to_string());
                            }
                        }
                        3 => {
                            // TRADE MENU - in network games the offer goes
                            // through the server (same menu as local)
                            app.opt_open = false;
                            if human_turn && !anim_active && !buy_showing && !app.trade.await_resp {
                                open_trade_menu(&mut app);
                            }
                        }
                        4 => {
                            // MORTGAGE MENU - in network games the actions
                            // go through the server
                            app.opt_open = false;
                            if human_turn {
                                app.mort_menu = true;
                                app.mort_sel = 0;
                            }
                        }
                        5 => {
                            app.game = None;
                            app.opt_open = false;
                            app.mort_menu = false; app.build_menu = false;
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            trade_clear(&mut app);
                        }
                        _ => app.quit = true,
                    },
                    // ---- trade menu clicks ----
                    IHit::TradeChip(false, i) => {
                        let s = {
                            let g = app.game.as_ref().unwrap();
                            let p = g.player_props(g.current);
                            p.get(i).copied()
                        };
                        if let Some(s) = s {
                            if let Some(pos) = app.trade.give.iter().position(|&v| v == s) {
                                app.trade.give.remove(pos);
                            } else {
                                app.trade.give.push(s);
                            }
                        }
                    }
                    IHit::TradeChip(true, i) => {
                        let s = {
                            let g = app.game.as_ref().unwrap();
                            let t = app.trade.target.min(g.players.len() - 1);
                            let p = g.player_props(t);
                            p.get(i).copied()
                        };
                        if let Some(s) = s {
                            if let Some(pos) = app.trade.get.iter().position(|&v| v == s) {
                                app.trade.get.remove(pos);
                            } else {
                                app.trade.get.push(s);
                            }
                        }
                    }
                    IHit::TradeCash(side, delta) => {
                        let max = {
                            let g = app.game.as_ref().unwrap();
                            let t = if side == 0 { g.current } else { app.trade.target.min(g.players.len() - 1) };
                            g.players[t].cash as i64
                        };
                        let cur = if side == 0 { app.trade.cash_out as i64 } else { app.trade.cash_in as i64 };
                        let nv = (cur + delta as i64 * 50).clamp(0, max) as u32;
                        if side == 0 { app.trade.cash_out = nv; } else { app.trade.cash_in = nv; }
                    }
                    IHit::TradeTgt(dir) => trade_cycle_target(&mut app, dir),
                    IHit::TradePropose => trade_propose(&mut app),
                    IHit::TradeCancel => trade_clear(&mut app),
                    IHit::TradeAccept => trade_finish(&mut app, true),
                    IHit::TradeReject => trade_finish(&mut app, false),
                    IHit::NetPopup(a) => {
                        let kind_join = matches!(app.net.popup, Some(NetPopup::Joined(_)));
                        let kind_resume = matches!(app.net.popup, Some(NetPopup::ResumeSaved));
                        let kind_trade = matches!(app.net.popup, Some(NetPopup::TradeOffer { .. }));
                        match (kind_join, kind_resume, kind_trade, a) {
                            (true, _, _, ui::NetPopupAction::Join) => net_enter_game(&mut app),
                            (_, true, _, ui::NetPopupAction::Join) => net_resume_saved(&mut app),
                            (_, _, true, ui::NetPopupAction::Join) => {
                                net_send(&mut app, NetCmd::TradeResp { ok: true });
                                app.net.popup = None;
                            }
                            (_, true, _, ui::NetPopupAction::Later) => net_keep_saved(&mut app),
                            (_, _, true, ui::NetPopupAction::Later) => {
                                net_send(&mut app, NetCmd::TradeResp { ok: false });
                                app.net.popup = None;
                            }
                            _ => app.net.popup = None,
                        }
                    }
                    IHit::NetPanel(a) => net_panel_action(&mut app, a),
                    IHit::RulesRow(i) => toggle_rules(&mut app, i),
                    IHit::RulesDone => { app.rules_menu = false; }
                    IHit::AucBid(step) => {
                        let amt = app.game.as_ref().map(|g| auc_bid_amount(g, step));
                        if let Some(a) = amt { auc_act(&mut app, Some(a)); }
                    }
                    IHit::AucPass => auc_act(&mut app, None),
                    IHit::GoNew => {
                        if app.net.net_active {
                            if let Some(g) = app.game.as_mut() { g.log("NETWORK GAME: THE HOST CAN RESTART VIA OPTIONS > NETWORK".to_string()); }
                        } else {
                            let seed = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH).unwrap()
                                .as_nanos() as u64;
                            if let Some(g) = app.game.as_ref() {
                                app.game = Some(Game::new_lang(app.kinds, app.count, seed, g.language));
                                app.game.as_mut().unwrap().rules = app.rules;
                            }
                            note_toss(&mut app);
                            app.ai_timer = 1.0;
                            app.mort_menu = false; app.build_menu = false;
                            app.opt_open = false;
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            trade_clear(&mut app);
                        }
                    }
                    IHit::GoMenu => {
                        if app.net.net_active {
                            net_disconnect(&mut app);
                        } else {
                            app.game = None;
                            app.anim = None;
                            app.focus = 0.0;
                            app.last_move = None;
                            trade_clear(&mut app);
                        }
                    }
                    _ => {}
                }
            }

            // ---- trade menu keyboard ----
            if app.net.popup.is_none() && app.trade.open && !app.trade.await_resp {
                if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                    trade_propose(&mut app);
                }
            } else if app.net.popup.is_none() && app.trade.open {
                if window.is_key_pressed(Key::Y, KeyRepeat::No) {
                    trade_finish(&mut app, true);
                } else if window.is_key_pressed(Key::N, KeyRepeat::No) {
                    trade_finish(&mut app, false);
                }
            }

            // ---- build / sell menu keyboard ----
            if window.is_key_pressed(Key::B, KeyRepeat::No) && human_turn && !anim_active
                && !app.trade.open && app.net.popup.is_none()
                && (!app.net.net_active
                    || app.game.as_ref().map(|g| g.current == app.net.seat).unwrap_or(false))
                && app.game.as_ref().map(|g| g.phase != Phase::Auction).unwrap_or(false) {
                let openable = app.game.as_ref()
                    .map(|g| !g.build_menu_spaces(g.current).is_empty())
                    .unwrap_or(false);
                if app.build_menu {
                    app.build_menu = false;
                } else if openable {
                    app.build_menu = true;
                    app.mort_menu = false;
                    app.opt_open = false;
                }
            }

            // ---- mortgage menu keyboard ----
            let mut m_toggled = false;
            if window.is_key_pressed(Key::M, KeyRepeat::No) && human_turn && !anim_active && !app.trade.open && app.net.popup.is_none() {
                m_toggled = true;
                if app.mort_menu {
                    app.mort_menu = false; app.build_menu = false;
                } else {
                    app.mort_menu = true;
                    app.build_menu = false;
                    app.opt_open = false;
                    app.mort_sel = 0;
                }
            }
            // skip mortgage action on the same frame the menu was toggled
            if app.mort_menu && !m_toggled && app.net.popup.is_none() {
                let props: Vec<usize> = {
                    let g = app.game.as_ref().unwrap();
                    g.player_props(g.current)
                };
                if props.is_empty() { app.mort_menu = false; app.build_menu = false; }
                if window.is_key_pressed(Key::Up, KeyRepeat::No) && app.mort_sel > 0 { app.mort_sel -= 1; }
                if window.is_key_pressed(Key::Down, KeyRepeat::No) && app.mort_sel + 1 < props.len() { app.mort_sel += 1; }
                if !props.is_empty() && app.mort_sel < props.len() {
                    let s = props[app.mort_sel];
                    let p = app.game.as_ref().unwrap().current;
                    if window.is_key_pressed(Key::U, KeyRepeat::No) {
                        if app.net.net_active {
                            net_send(&mut app, NetCmd::Act { a: "unmortgage".into(), space: Some(s) });
                        } else {
                            let g = app.game.as_mut().unwrap();
                            if !g.unmortgage_property(p, s) {
                                g.log("CANNOT UNMORTGAGE (NOT ENOUGH CASH)".to_string());
                            }
                        }
                    } else if window.is_key_pressed(Key::X, KeyRepeat::No) {
                        if app.net.net_active {
                            net_send(&mut app, NetCmd::Act { a: "mortgage".into(), space: Some(s) });
                        } else {
                            let g = app.game.as_mut().unwrap();
                            if !g.mortgage_property(p, s) {
                                g.log("CANNOT MORTGAGE (ALREADY MORTGAGED OR BUILDINGS BUILT)".to_string());
                            }
                        }
                    }
                }
            }
        }

        // camera: slow auto-rotate (menu always; in-game unless disabled or a
        // token is walking); manual arrows in-game only (menu owns them)
        let in_game = app.game.is_some();
        if !in_game || (app.cam_auto && !anim_active) {
            app.cam_azim += dt * 1.5;
        }
        if in_game {
            if window.is_key_down(Key::Left) { app.cam_azim -= dt * 30.0; }
            if window.is_key_down(Key::Right) { app.cam_azim += dt * 30.0; }
            if window.is_key_down(Key::Up) { app.cam_elev = (app.cam_elev + dt * 25.0).min(70.0); }
            if window.is_key_down(Key::Down) { app.cam_elev = (app.cam_elev - dt * 25.0).max(18.0); }
            if window.is_key_down(Key::Equal) { app.cam_dist = (app.cam_dist - dt * 8.0).max(9.0); }
            if window.is_key_down(Key::Minus) { app.cam_dist = (app.cam_dist + dt * 8.0).min(24.0); }
        }

        // camera focus: while a token walks (and briefly after), glide the
        // orbit target from the board middle toward the moving token and zoom
        // in a little; ease back out when it lands.
        let focus_target = if anim_active { 1.0 } else { 0.0 };
        let rate = if anim_active { 6.0 } else { 2.5 };
        app.focus += (focus_target - app.focus) * (dt * rate).min(1.0);

        // ---------------- render ----------------
        match &app.game {
            None => {
                // rotating board as living backdrop behind the menu.
                scene::set_lang(app.lang);
                scene::build_scene(&mut scene, &app.preview);
                let cam = Camera::orbit([0.0, 0.0, 0.0], 21.5, 38.0, app.cam_azim * 0.5);
                render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
                let hover = match mpos {
                    Some((mx, my)) => ui::layout::hit(mx, my, app.count),
                    None => ui::Hit::None,
                };
                ui::draw_setup(&mut fb, W, H, app.count, &app.kinds, app.sel, app.lang, hover, app.time, app.net.client.is_some());
                if app.net.screen == NetScreen::Menu {
                    let nh = mpos.map(|(mx, my)| ui::net_menu_hit(mx, my, W, H)).unwrap_or(ui::NetHit::None);
                    let view = ui::NetMenuView {
                        addr: &app.net.addr,
                        port: &app.net.port,
                        name: &app.net.name,
                        game: &app.net.game,
                        focus: app.net.focus,
                        status: &app.net.status,
                        status_err: app.net.status_err,
                        connecting: app.net.connecting,
                        connected: app.net.connected,
                        games: &app.net.games,
                        hover: nh,
                    };
                    ui::draw_net_menu(&mut fb, W, H, &view, app.time);
                }
                if app.net.screen == NetScreen::Panel {
                    let pv = net_panel_view(&app);
                    let hov = mpos.and_then(|(mx, my)| ui::net_panel_hit(mx, my, &pv, W, H));
                    ui::draw_net_panel(&mut fb, W, H, &pv, hov, app.time);
                }
                if let Some(pt) = app.net.popup_text() {
                    let view = ui::NetPopupView { title: pt.title, line1: &pt.l1, line2: &pt.l2, line3: pt.l3.clone(), buttons: pt.buttons, btn0: pt.b0, btn1: pt.b1 };
                    let hov = mpos.and_then(|(mx, my)| ui::net_popup_hit(mx, my, W, H));
                    ui::draw_net_popup(&mut fb, W, H, &view, hov, app.time);
                }
                if shoutbox_visible(&app) {
                    ui::draw_shoutbox(&mut fb, W, H, &app.net.chat, &app.net.chat_input, app.net.chat_focus, app.time, 0);
                }
                if app.rules_menu {
                    // modal house-rules card on top of the start menu / lobby
                    // (drawn AFTER its hit test so hover lights up the row)
                    let rr = rules_menu_rules(&app);
                    let ih = mpos.map(|(mx, my)| ui::ig::hit(mx, my, &rules_menu_hitctx(&app, app.net.screen == NetScreen::Panel))).unwrap_or(IHit::None);
                    ui::draw_rules_menu(&mut fb, W, H, &rr, ih, app.time);
                }
            }
            Some(g) => {
                scene::set_lang(g.language);
                scene::build_scene_at(&mut scene, g, moving);
                let mut target = [0.0_f32, 0.1, 0.0];
                let mut dist = app.cam_dist;
                if let Some((_, x, z)) = app.last_move {
                    let f = app.focus * 0.85;
                    target = [x * f, 0.15, z * f];
                    dist = app.cam_dist + (9.5 - app.cam_dist) * app.focus;
                }
                let cam = Camera::orbit(target, dist, app.cam_elev, app.cam_azim);
                render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
                ui::draw_board_labels(&mut fb, W, H, g, &cam, moving);

                // hit state for the UI (computed above for clicks; recompute
                // for hover highlighting - same function, same result)
                let (buy_showing, end_show, mort_rows, game_over, trade_rows, auc_showing) = {
                    let my_seat_turn = !app.net.net_active || g.current == app.net.seat;
                    let human_buy = buy_card_up(&app);
                    let end_show = g.phase == Phase::Roll && g.awaiting_end && !g.cur().is_ai()
                        && my_seat_turn && !anim_active;
                    let tgt = app.trade.target.min(g.players.len() - 1);
                    let tr = if app.trade.open {
                        g.player_props(g.current).len().max(g.player_props(tgt).len())
                    } else { 0 };
                    let auc_showing = g.phase == Phase::Auction;
                    (human_buy && g.buy_space.is_some(), end_show, g.player_props(g.current).len(),
                     g.phase == Phase::GameOver, tr, auc_showing)
                };
                let hctx = ui::HitCtx {
                bld: app.build_menu,
                bld_rows: app.game.as_ref().map(|g| g.build_menu_spaces(g.current).len()).unwrap_or(0),
                    w: W, h: H, buy: buy_showing, buy_rect: ui::ig::buy_slot(W, H), end: end_show, mort: app.mort_menu,
                    mort_rows, opt_open: app.opt_open, game_over,
                    trade: app.trade.open, trade_await: app.trade.await_resp, trade_rows,
                    net_popup: app.net.popup.is_some(),
                    net_panel: app.net.screen == NetScreen::Panel,
                    rules_menu: app.rules_menu,
                    auc: auc_showing,
                    np_host: app.net.host,
                    np_started: app.net.started,
                    np_active: app.net.net_active,
                    np_humans: ui::lobby_humans(&app.net.lobby),
                };
                let ihit = match mpos {
                    Some((mx, my)) => ui::ig::hit(mx, my, &hctx),
                    None => IHit::None,
                };

                // prompt pill: hidden while walking, buy popup or trade menu is up
                let my_turn_net = !app.net.net_active || g.current == app.net.seat;
                let prompt = if anim_active || buy_showing || app.trade.open || app.net.popup.is_some() {
                    String::new()
                } else if app.toss_t > 0.0 {
                    app.toss_note.clone()
                } else if g.phase == Phase::Auction {
                    if auc_my_turn(&app) {
                        "AUCTION:  BID [B]/[N]  OR  PASS OUT [P]".to_string()
                    } else {
                        let t = g.auction.as_ref().map(|a| a.turn).unwrap_or(0);
                        format!("AUCTION RUNNING - {} IS BIDDING...", g.players[t].name)
                    }
                } else if app.trade.await_resp && app.net.net_active {
                    "TRADE OFFER SENT  -  PRESS T TO WITHDRAW".to_string()
                } else if app.net.net_active && !my_turn_net {
                    if g.cur().is_ai() { "COMPUTER IS THINKING...".to_string() }
                    else { format!("WAITING FOR {}...", g.players[g.current].name) }
                } else {
                    prompt_for(g, my_turn_net)
                };
                ui::draw_game_ui(&mut fb, W, H, g, &prompt, my_turn_net, ihit, app.time, shoutbox_visible(&app), buy_showing,
                    auc_showing && auc_my_turn(&app));
                ui::draw_options_pill(&mut fb, W, H, app.opt_open, ihit);
                if app.opt_open {
                    ui::draw_options_menu(&mut fb, W, H,
                        &ui::OptState {
                            lang: app.lang.name(),
                            spin: app.cam_auto,
                            net: if app.net.net_active { "IN GAME" } else if app.net.client.is_some() { "CONNECTED" } else { "OFF" },
                        }, ihit);
                }
                if app.mort_menu {
                    ui::draw_mortgage_panel(&mut fb, W, H, g, app.mort_sel, ihit);
                }
                // the build menu is its own modal - it must NOT hide inside
                // the mortgage menu, or it never shows on its own (network
                // games hit this because the mortgage menu never opens there)
                if app.build_menu {
                    if let Some(g) = app.game.as_ref() {
                        ui::draw_build_menu(&mut fb, W, H, g, ihit);
                    }
                }
                if app.trade.open {
                    let tgt = app.trade.target.min(g.players.len() - 1);
                    let your = g.player_props(g.current);
                    let theirs = g.player_props(tgt);
                    ui::draw_trade_menu(&mut fb, W, H, g, &ui::TradeView {
                        your_props: &your,
                        their_props: &theirs,
                        give: &app.trade.give,
                        get: &app.trade.get,
                        cash_out: app.trade.cash_out,
                        cash_in: app.trade.cash_in,
                        your_name: &g.players[g.current].name,
                        their_name: &g.players[tgt].name,
                        your_color: g.players[g.current].color,
                        their_color: g.players[tgt].color,
                        await_resp: app.trade.await_resp,
                        cur: g.language.cur(),
                    }, ihit, app.time);
                }
                if app.net.screen == NetScreen::Panel {
                    let pv = net_panel_view(&app);
                    let hov = match ihit { IHit::NetPanel(a) => Some(a), _ => None };
                    ui::draw_net_panel(&mut fb, W, H, &pv, hov, app.time);
                }
                // "network waiting" strip: a local game runs while the
                // lobby waits for the other players
                // (hidden while the buy card is up: both live in the top band)
                if !app.net.net_active && app.net.connected && !app.net.lobby.is_empty() && !app.net.started && !buy_showing {
                    let line = net_waiting_line(&app);
                    ui::draw_net_strip(&mut fb, W, H, &line, app.time);
                }
                if shoutbox_visible(&app) {
                    let shout_shift = if buy_card_up(&app) || auc_up(&app) { ui::ig::BUY_CARD_H + 8 } else { 0 };
                    ui::draw_shoutbox(&mut fb, W, H, &app.net.chat, &app.net.chat_input, app.net.chat_focus, app.time, shout_shift);
                }
                if let Some(pt) = app.net.popup_text() {
                    let view = ui::NetPopupView { title: pt.title, line1: &pt.l1, line2: &pt.l2, line3: pt.l3.clone(), buttons: pt.buttons, btn0: pt.b0, btn1: pt.b1 };
                    let hov = match ihit { IHit::NetPopup(a) => Some(a), _ => None };
                    ui::draw_net_popup(&mut fb, W, H, &view, hov, app.time);
                }
                if g.phase == Phase::GameOver {
                    ui::draw_game_over(&mut fb, W, H, g, ihit);
                }
            }
        }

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
            trade_await: false, trade_rows: 0, net_popup: false,
            net_panel: false, np_host: false, np_started: false,
            np_active: false, np_humans: 0, rules_menu: true, auc: false,
        };
        for i in 0..ig::RULES_ROWS {
            let (x, y, rw, rh) = ig::rules_row(i, w, h);
            assert_eq!(ig::hit(x + rw / 2, y + rh / 2, &c), IHit::RulesRow(i),
                "rules row {} is drawn but not clickable", i);
        }
        let (dx, dy, dw, dh) = ig::rules_done(w, h);
        assert_eq!(ig::hit(dx + dw / 2, dy + dh / 2, &c), IHit::RulesDone);
    }
}

