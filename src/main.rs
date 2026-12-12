mod boardtex;
mod font;
mod game;
mod png;
mod render;
mod scene;
mod ui;

use game::{Game, Kind, Phase};
use minifb::{Key, KeyRepeat, Window, WindowOptions};
use render::{Camera, Scene};

const W: usize = 1280;
const H: usize = 800;

struct App {
    count: usize,
    kinds: [Kind; 4],
    sel: usize,
    game: Option<Game>,
    preview: Game,
    cam_azim: f32,
    cam_elev: f32,
    cam_dist: f32,
    ai_timer: f32,
    time: f32,
    build_cycle: usize,
}

fn prompt_for(g: &Game) -> String {
    if g.phase == Phase::GameOver {
        return String::new();
    }
    let human = !g.cur().is_ai();
    match g.phase {
        Phase::Buy => {
            if human { "PRESS  B  TO BUY   OR   P  TO PASS".to_string() }
            else { "COMPUTER IS DECIDING...".to_string() }
        }
        Phase::Roll => {
            if g.cur().in_jail {
                if human {
                    if g.has_jail_options() {
                        "IN JAIL:  J  PAY $50/USE CARD   OR   SPACE  ROLL FOR DOUBLES".to_string()
                    } else {
                        "IN JAIL:  SPACE  TO ROLL FOR DOUBLES".to_string()
                    }
                } else { "COMPUTER IS IN JAIL...".to_string() }
            } else if human {
                "PRESS  SPACE  TO ROLL THE DICE".to_string()
            } else {
                "COMPUTER IS THINKING...".to_string()
            }
        }
        _ => String::new(),
    }
}

fn human_build(app: &mut App) {
    if let Some(g) = app.game.as_mut() {
        let p = g.current;
        let mut spots: Vec<usize> = (0..40).filter(|&i| g.can_build(p, i)).collect();
        if spots.is_empty() {
            g.log("NOTHING TO BUILD (NEED A COMPLETE COLOR GROUP)".to_string());
            return;
        }
        spots.sort_by_key(|&i| (g.houses[i], i));
        let pick = spots[app.build_cycle % spots.len()];
        app.build_cycle += 1;
        let cost = game::BOARD[pick].house_cost;
        if g.players[p].cash < cost {
            g.log(format!("NOT ENOUGH CASH TO BUILD (${}/{})", g.players[p].cash, cost));
        } else {
            g.build_house(p, pick);
        }
    }
}

fn screenshot_menu(path: &str) {
    let preview = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 97531);
    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &preview);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 16.0, 48.0, 30.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_setup(&mut fb, W, H, 4, &[Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 0);
    let mut rgbv = vec![0u8; W * H * 3];
    for (i, &px) in fb.iter().enumerate() {
        rgbv[i * 3] = (px >> 16) as u8;
        rgbv[i * 3 + 1] = (px >> 8) as u8;
        rgbv[i * 3 + 2] = px as u8;
    }
    png::write_png(path, W, H, &rgbv);
    println!("wrote {}", path);
}

fn tokens_shot(path: &str) {
    let kinds = [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai];
    let mut g = Game::new(kinds, 4, 99);
    // spread players along the bottom row for a legible line-up
    for (i, pl) in g.players.iter_mut().enumerate() {
        pl.pos = 1 + i * 2; // tiles 1,3,5,7 -> spread along bottom edge
    }
    let mut scene = Scene::new();
    scene::build_scene(&mut scene, &g);
    // close low camera looking at the bottom edge from outside
    let cam = Camera::orbit([0.0, 0.4, 3.9], 7.0, 28.0, 15.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam);

    let mut rgbv = vec![0u8; W * H * 3];
    for (i, &px) in fb.iter().enumerate() {
        rgbv[i * 3] = (px >> 16) as u8;
        rgbv[i * 3 + 1] = (px >> 8) as u8;
        rgbv[i * 3 + 2] = px as u8;
    }
    png::write_png(path, W, H, &rgbv);
    println!("wrote {} {}x{}", path, W, H);
}

fn screenshot(path: &str) {
    let kinds = [Kind::Ai, Kind::Ai, Kind::Ai, Kind::Ai];
    let mut g = Game::new(kinds, 4, 12345);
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
    scene::build_scene(&mut scene, &g);
    let cam = Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);
    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
    ui::draw_board_labels(&mut fb, W, H, &g, &cam);
    let prompt = prompt_for(&g);
    ui::draw_game_ui(&mut fb, W, H, &g, &prompt);

    let mut rgbv = vec![0u8; W * H * 3];
    for (i, &px) in fb.iter().enumerate() {
        rgbv[i * 3] = (px >> 16) as u8;
        rgbv[i * 3 + 1] = (px >> 8) as u8;
        rgbv[i * 3 + 2] = px as u8;
    }
    png::write_png(path, W, H, &rgbv);
    println!("wrote {}", path);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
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
    if let Some(pos) = args.iter().position(|a| a == "--screenshot") {
        let path = args.get(pos + 1).cloned().unwrap_or_else(|| "monopoly.png".to_string());
        screenshot(&path);
        return;
    }

    let mut app = App {
        count: 2,
        kinds: [Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai],
        sel: 0,
        game: None,
        preview: Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 4, 97531),
        cam_azim: 20.0,
        cam_elev: 42.0,
        cam_dist: 15.0,
        ai_timer: 1.0,
        time: 0.0,
        build_cycle: 0,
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

    let mut fb = vec![0u32; W * H];
    let mut zbuf = vec![f32::MAX; W * H];
    let mut scene = Scene::new();
    let mut last = std::time::Instant::now();

    while window.is_open() && !window.is_key_down(Key::Escape) {
        let now = std::time::Instant::now();
        let dt = now.duration_since(last).as_secs_f32().min(0.1);
        last = now;
        app.time += dt;

        // ---------------- input & logic ----------------
        let mut want_build = false;
        if let Some(g) = app.game.as_mut() {
            let cur_ai = g.phase != Phase::GameOver && g.cur().is_ai();

            if cur_ai {
                app.ai_timer -= dt;
                if app.ai_timer <= 0.0 {
                    app.ai_timer = 0.85;
                    g.ai_next_action();
                }
            }

            // human actions
            if !cur_ai && g.phase != Phase::GameOver {
                let human = !g.cur().is_ai();
                if human {
                    match g.phase {
                        Phase::Roll => {
                            if window.is_key_pressed(Key::J, KeyRepeat::No) && g.cur().in_jail && g.has_jail_options() {
                                g.pay_jail_fee();
                            }
                            if window.is_key_pressed(Key::Space, KeyRepeat::No) {
                                g.roll();
                            }
                        }
                        Phase::Buy => {
                            if window.is_key_pressed(Key::B, KeyRepeat::No) { g.do_buy(g.current); }
                            if window.is_key_pressed(Key::P, KeyRepeat::No) { g.pass_buy(); }
                        }
                        _ => {}
                    }
                    if window.is_key_pressed(Key::H, KeyRepeat::No) {
                        want_build = true;
                    }
                }
            }

            if g.phase == Phase::GameOver && window.is_key_pressed(Key::N, KeyRepeat::No) {
                app.game = None;
            }
        }
        if want_build {
            human_build(&mut app);
        }
        if app.game.is_none() {
            // setup screen
            if window.is_key_pressed(Key::Up, KeyRepeat::No) && app.sel > 0 { app.sel -= 1; }
            if window.is_key_pressed(Key::Down, KeyRepeat::No) && app.sel + 1 < app.count { app.sel += 1; }
            if window.is_key_pressed(Key::Left, KeyRepeat::No) || window.is_key_pressed(Key::Right, KeyRepeat::No) {
                app.kinds[app.sel] = match app.kinds[app.sel] {
                    Kind::Human => Kind::Ai,
                    Kind::Ai => Kind::Human,
                };
            }
            if window.is_key_pressed(Key::Key2, KeyRepeat::No) { app.count = 2; app.sel = app.sel.min(1); }
            if window.is_key_pressed(Key::Key3, KeyRepeat::No) { app.count = 3; app.sel = app.sel.min(2); }
            if window.is_key_pressed(Key::Key4, KeyRepeat::No) { app.count = 4; app.sel = app.sel.min(3); }
            if window.is_key_pressed(Key::Enter, KeyRepeat::No) {
                let seed = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH).unwrap()
                    .as_nanos() as u64;
                app.game = Some(Game::new(app.kinds, app.count, seed));
                app.ai_timer = 1.0;
            }
        }

        // camera: slow auto-rotate + arrows
        app.cam_azim += dt * 1.5;
        if window.is_key_down(Key::Left) { app.cam_azim -= dt * 30.0; }
        if window.is_key_down(Key::Right) { app.cam_azim += dt * 30.0; }
        if window.is_key_down(Key::Up) { app.cam_elev = (app.cam_elev + dt * 25.0).min(70.0); }
        if window.is_key_down(Key::Down) { app.cam_elev = (app.cam_elev - dt * 25.0).max(18.0); }
        if window.is_key_down(Key::Equal) { app.cam_dist = (app.cam_dist - dt * 8.0).max(9.0); }
        if window.is_key_down(Key::Minus) { app.cam_dist = (app.cam_dist + dt * 8.0).min(24.0); }

        // ---------------- render ----------------
        match &app.game {
            None => {
                // rotating board as living backdrop behind the menu
                scene::build_scene(&mut scene, &app.preview);
                let cam = Camera::orbit([0.0, 0.0, 0.0], 16.0, 48.0, app.cam_azim * 0.5);
                render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
                ui::draw_setup(&mut fb, W, H, app.count, &app.kinds, app.sel);
            }
            Some(g) => {
                scene::build_scene(&mut scene, g);
                let cam = Camera::orbit([0.0, 0.0, 0.0], app.cam_dist, app.cam_elev, app.cam_azim);
                render::render(&mut fb, &mut zbuf, &cam, &scene, scene::board_textures(), W, H);
                ui::draw_board_labels(&mut fb, W, H, g, &cam);
                let prompt = prompt_for(g);
                ui::draw_game_ui(&mut fb, W, H, g, &prompt);
                if g.phase == Phase::GameOver {
                    ui::draw_game_over(&mut fb, W, H, g);
                }
            }
        }

        window.update_with_buffer(&fb, W, H).unwrap();
    }
}
