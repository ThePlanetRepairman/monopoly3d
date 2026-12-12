// ui.rs - 2D overlay: panels, text, HUD

use crate::font;
use crate::game::{Game, Kind, Phase, PLAYER_COLORS};

pub fn rgb(r: u8, g: u8, b: u8) -> u32 { ((r as u32) << 16) | ((g as u32) << 8) | b as u32 }

pub fn fill_rect(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, rw: i64, rh: i64, color: u32) {
    for py in y.max(0)..(y + rh).min(h as i64) {
        for px in x.max(0)..(x + rw).min(w as i64) {
            fb[py as usize * w + px as usize] = color;
        }
    }
}

pub fn panel(fb: &mut [u32], w: usize, h: usize, x: i64, y: i64, rw: i64, rh: i64) {
    fill_rect(fb, w, h, x - 2, y - 2, rw + 4, rh + 4, rgb(70, 90, 130));
    fill_rect(fb, w, h, x, y, rw, rh, rgb(13, 18, 32));
}

/// Checkerboard-dim the whole screen so the 3D scene stays visible underneath.
fn dim_screen(fb: &mut [u32], w: usize, h: usize, modu: i64, color: u32) {
    for y in 0..h as i64 {
        let row = y * w as i64;
        for x in 0..w as i64 {
            if (x + y) % modu != 0 {
                fb[(row + x) as usize] = color;
            }
        }
    }
}

pub fn draw_setup(fb: &mut [u32], w: usize, h: usize, count: usize, kinds: &[Kind; 4], sel: usize) {
    // dither-dim background so the rotating board shows through
    dim_screen(fb, w, h, 3, rgb(8, 11, 22));
    // decorative border
    for i in 0..3 {
        let c = rgb(200, 60, 60);
        fill_rect(fb, w, h, 20 + i * 4, 20 + i * 4, (w as i64) - 40 - i * 8, 2, c);
        fill_rect(fb, w, h, 20 + i * 4, (h as i64) - 22 - i * 4, (w as i64) - 40 - i * 8, 2, c);
        fill_rect(fb, w, h, 20 + i * 4, 20 + i * 4, 2, (h as i64) - 40 - i * 8, c);
        fill_rect(fb, w, h, (w as i64) - 22 - i * 4, 20 + i * 4, 2, (h as i64) - 40 - i * 8, c);
    }

    font::draw_text_center(fb, w, h, (w / 2) as u32, 70, "MONOPOLY 3D", 6, rgb(240, 240, 250));
    font::draw_text_center(fb, w, h, (w / 2) as u32, 130, "A CLASSIC BOARD GAME AGAINST THE COMPUTER", 2, rgb(140, 160, 200));

    let bx = (w / 2 - 300) as i64;
    panel(fb, w, h, bx, 190, 600, 90);
    font::draw_text(fb, w, h, (bx + 30) as u32, 215, "NUMBER OF PLAYERS:", 3, rgb(220, 220, 230));
    for i in 2..=4 {
        let x = bx + 380 + (i - 2) * 70;
        let selc = (i as usize) == count;
        fill_rect(fb, w, h, x, 205, 54, 54, if selc { rgb(60, 110, 200) } else { rgb(30, 38, 58) });
        font::draw_text_center(fb, w, h, (x + 27) as u32, 218, &format!("{}", i), 4, rgb(255, 255, 255));
    }

    let mut y = 320;
    for i in 0..4 {
        if i >= count { break; }
        let active = i == sel;
        panel(fb, w, h, bx, y, 600, 70);
        if active {
            fill_rect(fb, w, h, bx - 6, y + 20, 6, 30, rgb(240, 200, 60));
        }
        // piece color chip
        let c = PLAYER_COLORS[i];
        fill_rect(fb, w, h, bx + 20, y + 15, 40, 40, rgb(c.0, c.1, c.2));
        font::draw_text(fb, w, h, (bx + 80) as u32, (y + 26) as u32, &format!("PLAYER {}", i + 1), 3, rgb(230, 230, 240));
        // HUMAN / AI toggle
        let k = kinds[i];
        let label = match k { Kind::Human => "HUMAN", Kind::Ai => "COMPUTER" };
        let col = match k { Kind::Human => rgb(120, 220, 130), Kind::Ai => rgb(240, 160, 80) };
        let tw = font::text_width(label, 3);
        font::draw_text(fb, w, h, (bx + 600 - 30 - tw as i64) as u32, (y + 26) as u32, "<  >", 2, rgb(120, 130, 150));
        font::draw_text(fb, w, h, (bx + 570 - tw as i64 - 40) as u32, (y + 26) as u32, label, 3, col);
        y += 90;
    }

    font::draw_text_center(fb, w, h, (w / 2) as u32, 700, "UP/DOWN SELECT   LEFT/RIGHT CHANGE TYPE   2-4 PICK COUNT", 2, rgb(150, 165, 195));
    font::draw_text_center(fb, w, h, (w / 2) as u32, 735, "PRESS ENTER TO START", 3, rgb(240, 240, 250));
}

pub fn draw_game_ui(fb: &mut [u32], w: usize, h: usize, g: &Game, prompt: &str) {
    // ---- right panel ----
    let px = (w - 340) as i64;
    panel(fb, w, h, px, 10, 330, (h - 20) as i64);

    font::draw_text(fb, w, h, (px + 16) as u32, 26, "MONOPOLY 3D", 3, rgb(240, 240, 250));
    fill_rect(fb, w, h, px + 12, 52, 306, 2, rgb(70, 90, 130));

    // dice
    let d = g.dice;
    let dbl = d[0] == d[1];
    let ds = format!("DICE: {} + {} = {}{}", d[0], d[1], d[0] + d[1], if dbl { "  DOUBLE!" } else { "" });
    font::draw_text(fb, w, h, (px + 16) as u32, 66, &ds, 2, if dbl { rgb(250, 210, 90) } else { rgb(190, 200, 220) });

    // players
    let mut y = 100;
    for (i, p) in g.players.iter().enumerate() {
        let cur = i == g.current && g.phase != Phase::GameOver;
        let bg = if cur { rgb(35, 48, 78) } else { rgb(20, 26, 42) };
        fill_rect(fb, w, h, px + 10, y, 310, 74, bg);
        if !p.alive {
            fill_rect(fb, w, h, px + 10, y, 310, 74, rgb(15, 15, 20));
        }
        let c = p.color;
        fill_rect(fb, w, h, px + 18, y + 8, 16, 58, rgb(c.0, c.1, c.2));
        if p.alive {
            let tag = match p.kind { Kind::Human => "", Kind::Ai => " [AI]" };
            font::draw_text(fb, w, h, (px + 44) as u32, (y + 8) as u32, &format!("{}{}", p.name, tag), 2, rgb(235, 235, 245));
            font::draw_text(fb, w, h, (px + 44) as u32, (y + 26) as u32, &format!("CASH: ${}", p.cash), 2, rgb(140, 230, 150));
            let nprops = g.player_props(i).len();
            let mut nhouses = 0;
            for s in g.player_props(i) { nhouses += g.houses[s] as u32; }
            font::draw_text(fb, w, h, (px + 44) as u32, (y + 44) as u32,
                &format!("PROPERTIES: {}   BUILDINGS: {}", nprops, nhouses), 1, rgb(170, 180, 200));
            if p.in_jail {
                font::draw_text(fb, w, h, (px + 220) as u32, (y + 8) as u32, "IN JAIL", 1, rgb(250, 120, 90));
            } else if !p.alive {
                font::draw_text(fb, w, h, (px + 200) as u32, (y + 8) as u32, "BANKRUPT", 1, rgb(200, 60, 60));
            }
            if cur {
                font::draw_text(fb, w, h, (px + 288) as u32, (y + 30) as u32, ">", 3, rgb(250, 210, 90));
            }
        } else {
            font::draw_text(fb, w, h, (px + 44) as u32, (y + 26) as u32, &format!("{} - BANKRUPT", p.name), 2, rgb(120, 80, 80));
        }
        y += 80;
    }

    // current space info
    y += 6;
    fill_rect(fb, w, h, px + 10, y, 310, 2, rgb(70, 90, 130));
    y += 12;
    let cp = &g.players[g.current];
    let space = cp.pos;
    let t = &crate::game::BOARD[space];
    font::draw_text(fb, w, h, (px + 16) as u32, y as u32, "CURRENT SPACE:", 1, rgb(150, 165, 195));
    y += 18;
    font::draw_text(fb, w, h, (px + 16) as u32, y as u32, t.name, 2, rgb(240, 240, 250));
    y += 22;
    let mut info = String::new();
    if t.price > 0 { info = format!("PRICE: ${}", t.price); }
    match t.group {
        Some(gr) => info = format!("{} GROUP  {}", gr.name(), info),
        None => {}
    }
    font::draw_text(fb, w, h, (px + 16) as u32, y as u32, &info, 1, rgb(170, 180, 200));
    y += 16;
    match g.owner[space] {
        Some(o) => {
            let rent = g.rent_of(space, 1);
            let houses = g.houses[space];
            let hs = if houses == 4 { "HOTEL".to_string() } else if houses > 0 { format!("{} HOUSES", houses) } else { String::new() };
            font::draw_text(fb, w, h, (px + 16) as u32, y as u32,
                &format!("OWNER: {}  RENT: ${} {}", g.players[o].name, rent, hs), 1, rgb(230, 200, 130));
        }
        None => {
            font::draw_text(fb, w, h, (px + 16) as u32, y as u32, "OWNER: THE BANK", 1, rgb(150, 160, 180));
        }
    }

    // ---- prompt bar ----
    let pb_y = (h - 256) as i64;
    panel(fb, w, h, 10, pb_y, 640, 46);
    font::draw_text(fb, w, h, 26, (pb_y + 14) as u32, prompt, 2, rgb(250, 225, 130));

    // ---- log ----
    let log_y = (h - 186) as i64;
    panel(fb, w, h, 10, log_y, 640, 146);
    let n = g.log.len().min(7);
    for (k, line) in g.log[g.log.len() - n..].iter().enumerate() {
        let col = if line.starts_with("***") || line.starts_with("!!") {
            rgb(250, 120, 90)
        } else if k == n - 1 {
            rgb(235, 235, 245)
        } else {
            rgb(140, 152, 175)
        };
        font::draw_text(fb, w, h, 26, (log_y + 10 + k as i64 * 19) as u32, line, 2, col);
    }

    // ---- controls ----
    font::draw_text(fb, w, h, 16, (h - 26) as u32,
        "SPACE ROLL   B BUY   P PASS   J JAIL FEE   H BUILD   ARROWS/R ROTATE   +/- ZOOM   ESC QUIT", 1, rgb(110, 122, 145));
}

/// Draw price labels on tiles and floating player markers, projected from 3D.
pub fn draw_board_labels(fb: &mut [u32], w: usize, h: usize, g: &Game, cam: &crate::render::Camera) {
    // NOTE: per-tile name/price labels removed: the high-res board print
    // (assets/board.raw) already carries all names and prices.

    // floating P1..P4 markers above the pawns
    let offsets = [(-0.24_f32, -0.24_f32), (0.24, -0.24), (-0.24, 0.24), (0.24, 0.24)];
    for (pi, p) in g.players.iter().enumerate() {
        if !p.alive { continue; }
        let (x0, z0, x1, z1) = crate::scene::tile_world(p.pos);
        let (ox, oz) = offsets[pi];
        let cx = (x0 + x1) * 0.5 + ox;
        let cz = (z0 + z1) * 0.5 + oz;
        if let Some((sx, sy, _)) = crate::render::project([cx, 0.85, cz], cam, w, h) {
            let label = format!("P{}", pi + 1);
            let tw = font::text_width(&label, 1) as f32;
            let x = (sx - tw * 0.5).round().max(0.0) as u32;
            let y = sy.round().max(0.0) as u32;
            let c = p.color;
            font::draw_text(fb, w, h, x + 1, y + 1, &label, 1, rgb(8, 8, 12));
            font::draw_text(fb, w, h, x, y, &label, 1, rgb(c.0, c.1, c.2));
        }
    }
}

pub fn draw_game_over(fb: &mut [u32], w: usize, h: usize, g: &Game) {
    let bw = 560; let bh = 180;
    let bx = (w / 2 - bw / 2) as i64;
    let by = (h / 2 - bh / 2) as i64;
    // dither-dim so the board stays visible
    dim_screen(fb, w, h, 2, rgb(4, 4, 8));
    panel(fb, w, h, bx, by, bw as i64, bh as i64);
    match g.winner {
        Some(win) => {
            let c = g.players[win].color;
            font::draw_text_center(fb, w, h, (w / 2) as u32, (by + 30) as u32,
                &format!("{} WINS!", g.players[win].name), 5, rgb(c.0, c.1, c.2));
        }
        None => {
            font::draw_text_center(fb, w, h, (w / 2) as u32, (by + 30) as u32, "NO WINNER", 5, rgb(200, 200, 210));
        }
    }
    font::draw_text_center(fb, w, h, (w / 2) as u32, (by + 90) as u32, "PRESS N FOR A NEW GAME", 2, rgb(220, 220, 235));
    font::draw_text_center(fb, w, h, (w / 2) as u32, (by + 120) as u32, "PRESS ESC TO QUIT", 2, rgb(150, 160, 180));
}
