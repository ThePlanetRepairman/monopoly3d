// scene.rs - builds the 3D board scene from game state

use crate::game::{Game, TileKind, Language, BOARD};
use crate::render::{Scene, Texture, TexTri};
use std::cell::RefCell;
use std::collections::HashMap;

/// height of the printed board surface
pub const BY: f32 = 0.125;

thread_local! {
    static BOARD_TEX: RefCell<HashMap<&'static str, Texture>> = RefCell::new(HashMap::new());
    static CUR_LANG: RefCell<Language> = RefCell::new(Language::default());
}

fn load_raw(file: &str) -> Option<Texture> {
    let bytes = std::fs::read(file).ok()?;
    let w = 2048usize;
    let h = 2048usize;
    if bytes.len() != w * h * 3 {
        return None;
    }
    let mut data = vec![0u32; w * h];
    for i in 0..w * h {
        let r = bytes[i * 3] as u32;
        let g = bytes[i * 3 + 1] as u32;
        let b = bytes[i * 3 + 2] as u32;
        data[i] = (r << 16) | (g << 8) | b;
    }
    Some(Texture::new(w, h, data))
}

pub fn board_texture_for(lang: Language) -> &'static Texture {
    let key: &'static str = match lang {
        Language::English => "board_us.raw",
        Language::Dutch => "board_nl.raw",
        Language::British => "board_uk.raw",
        Language::German => "board_de.raw",
    };
    if !BOARD_TEX.with(|c| c.borrow().contains_key(key)) {
        let tex = load_raw(&format!("assets/{}", key))
            .or_else(|| load_raw("assets/board.raw"))
            .unwrap_or_else(|| {
                // Fallback: procedural Atlantic-City style print
                let (w, h, data) = crate::boardtex::paint(186);
                Texture::new(w, h, data)
            });
        BOARD_TEX.with(|c| c.borrow_mut().insert(key, tex));
    }
    // The cache never removes entries, so leaking the borrow is sound here;
    // thread_local's own API cannot return a 'static ref to interior data.
    BOARD_TEX.with(|c| c.borrow().get(key).map(|t| unsafe { &*(t as *const Texture) }).unwrap())
}

pub fn board_texture() -> &'static Texture {
    CUR_LANG.with(|l| board_texture_for(*l.borrow()))
}

/// Remember the active language so plain `board_textures()` calls follow it.
pub fn set_lang(lang: Language) {
    CUR_LANG.with(|l| *l.borrow_mut() = lang);
}

pub fn board_textures() -> &'static [Texture] {
    std::slice::from_ref(board_texture())
}

/// grid cell (gx, gz) for board space i (11x11 board).
/// Only used by the procedural fallback painter (boardtex.rs); the 3D scene
/// uses the exact printed rectangles from tile_world() below.
pub fn tile_cell(i: usize) -> (usize, usize) {
    match i {
        0..=10 => (10 - i, 10),
        11..=20 => (0, 10 - (i - 10)),
        21..=30 => (i - 20, 0),
        _ => (10, i - 30),
    }
}

// ---------- exact printed-tile geometry ----------
// Source of truth: tiles_exact.md (project notes)
// Image 2000-space maps to world as v*0.0055 - 5.5; the print is measured
// on assets/board_nl.raw (2048px): separator lines at B*1.024, corner tiles
// 267x267, edge tiles 162.89 wide, colour bands 48 units deep on the INNER
// edge with 8-unit side margins.
const KW: f32 = 0.0055;
const OFFW: f32 = -5.5;
#[inline]
fn wv(v: f32) -> f32 { v * KW + OFFW }
/// B-list boundary k (2000-space) as world coord
#[inline]
fn bw(k: usize) -> f32 { wv(267.0 + k as f32 * 162.89) }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side { Bottom, Left, Top, Right, Corner }

pub fn tile_side(i: usize) -> Side {
    match i {
        0 => Side::Corner,           // GO
        1..=9 => Side::Bottom,
        10 => Side::Corner,          // JAIL
        11..=19 => Side::Left,
        20 => Side::Corner,          // FREE PARKING
        21..=29 => Side::Top,
        30 => Side::Corner,          // GO TO JAIL
        _ => Side::Right,
    }
}

/// Exact printed tile rect (x0, z0, x1, z1) in world units.
pub fn tile_world(i: usize) -> (f32, f32, f32, f32) {
    match i {
        0 => (wv(1733.0), wv(1733.0), wv(2000.0), wv(2000.0)),                 // GO
        1..=9 => (bw(9 - i), wv(1741.0), bw(10 - i), wv(1996.0)),              // bottom
        10 => (wv(0.0), wv(1733.0), wv(267.0), wv(2000.0)),                    // JAIL
        11..=19 => (wv(4.0), bw(19 - i), wv(263.0), bw(20 - i)),               // left
        20 => (wv(0.0), wv(0.0), wv(267.0), wv(267.0)),                        // FREE PARKING
        21..=29 => (bw(i as usize - 21), wv(4.0), bw(i as usize - 20), wv(255.0)), // top
        30 => (wv(1733.0), wv(0.0), wv(2000.0), wv(267.0)),                    // GO TO JAIL
        _ => (wv(1741.0), bw(i as usize - 31), wv(1996.0), bw(i as usize - 30)), // right
    }
}

/// Where pawn `pi` stands on tile `i`.
/// Tokens land on the MIDDLE-LOWER half of the printed tile: the outer half
/// of the body (price side, away from the colour band, which is the house
/// zone). Rows sit 0.16 / 0.46 from the OUTER edge (tile depth ~1.40, so the
/// whole cluster - even the token footprint - stays in the outer half);
/// two lateral columns at +/-0.17. Corners use a 2x2 grid around the corner
/// centre. Verified with top-down renders of all four sides (2025-12-19).
pub fn token_anchor(pi: usize, i: usize) -> (f32, f32) {
    let (x0, z0, x1, z1) = tile_world(i);
    let cx = (x0 + x1) * 0.5;
    let cz = (z0 + z1) * 0.5;
    const ROWS: [f32; 2] = [0.16, 0.46];
    match tile_side(i) {
        Side::Bottom => (cx + if pi % 2 == 0 { -0.17 } else { 0.17 }, z1 - ROWS[pi / 2]),
        Side::Top => (cx + if pi % 2 == 0 { -0.17 } else { 0.17 }, z0 + ROWS[pi / 2]),
        Side::Left => (x0 + ROWS[pi / 2], cz + if pi % 2 == 0 { -0.17 } else { 0.17 }),
        Side::Right => (x1 - ROWS[pi / 2], cz + if pi % 2 == 0 { -0.17 } else { 0.17 }),
        Side::Corner => (
            cx + if pi % 2 == 0 { -0.28 } else { 0.28 },
            cz + if pi / 2 == 0 { -0.28 } else { 0.28 },
        ),
    }
}

/// The printed colour band: 48 print units (0.264 world) deep on the INNER
/// edge of every edge tile, 8-unit side margins. This is the house/hotel zone.
/// Band side per notes/tiles_exact.md: bottom=n, left=e, top=s, right=w - i.e.
/// always toward the board centre. (Left/Right were mirrored until 2025-12-19:
/// houses sat on the OUTER edge of the left/right columns.)
fn stripe_rect(i: usize) -> (f32, f32, f32, f32) {
    const D: f32 = 0.264; // 48 print units
    const M: f32 = 0.044; // 8 print units side margin
    let (x0, z0, x1, z1) = tile_world(i);
    match tile_side(i) {
        Side::Bottom => (x0 + M, z0, x1 - M, z0 + D),
        Side::Top => (x0 + M, z1 - D, x1 - M, z1),
        Side::Left => (x1 - D, z0 + M, x1, z1 - M),
        Side::Right => (x0, z0 + M, x0 + D, z1 - M),
        Side::Corner => (x0, z0, x1, z1),
    }
}

fn stripe_horizontal(i: usize) -> bool {
    matches!(tile_side(i), Side::Bottom | Side::Top)
}

pub fn build_scene(scene: &mut Scene, g: &Game) {
    build_scene_at(scene, g, None)
}

/// Build the scene. `moving` = Some((player, x, z, hop_y)) overrides that
/// player's token position (walk animation); all other tokens use anchors.
pub fn build_scene_at(scene: &mut Scene, g: &Game, moving: Option<(usize, f32, f32, f32)>) {
    scene.clear();

    // table
    scene.box_(-11.0, -0.7, -11.0, 11.0, -0.3, 11.0, (96, 64, 40), true);
    // plank seams on the table top for texture
    for k in 0..9 {
        let z = -11.0 + k as f32 * 2.45;
        scene.box_(-11.0, -0.3, z, 11.0, -0.297, z + 0.05, (62, 40, 24), false);
    }
    // board base (rim visible around the printed surface)
    scene.box_(-5.8, -0.3, -5.8, 5.8, 0.12, 5.8, (226, 222, 206), true);

    // printed board surface: one big textured quad
    {
        let e = 5.5_f32;
        let y = BY;
        let a = [-e, y, -e]; let b = [-e, y, e]; let c = [e, y, e]; let d = [e, y, -e];
        let push = |scene: &mut Scene, v: [[f32; 3]; 3], uv: [[f32; 2]; 3]| {
            scene.tex_tris.push(TexTri { v, uv, tex: 0, normal: [0.0, 1.0, 0.0] });
        };
        push(scene, [a, b, c], [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0]]);
        push(scene, [a, c, d], [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0]]);
    }

    // tiles: owner rings, houses, (surface art comes from the texture)
    for i in 0..40 {
        let (x0, z0, x1, z1) = tile_world(i);
        let t = &BOARD[i];

        // owner ring
        if let Some(o) = g.owner[i] {
            let c = g.players[o].color;
            let (rx0, rz0, rx1, rz1) = (x0 + 0.05, z0 + 0.05, x1 - 0.05, z1 - 0.05);
            let th = 0.055;
            scene.box_(rx0, BY, rz0, rx1, BY + 0.03, rz0 + th, c, false);
            scene.box_(rx0, BY, rz1 - th, rx1, BY + 0.03, rz1, c, false);
            scene.box_(rx0, BY, rz0, rx0 + th, BY + 0.03, rz1, c, false);
            scene.box_(rx1 - th, BY, rz0, rx1, BY + 0.03, rz1, c, false);
        }

        // houses / hotel
        let h = g.houses[i];
        if h > 0 && t.kind == TileKind::Property {
            let horiz = stripe_horizontal(i);
            let (sx0, sz0, sx1, sz1) = stripe_rect(i);
            let cx = (sx0 + sx1) * 0.5;
            let cz = (sz0 + sz1) * 0.5;
            let len = if horiz { sx1 - sx0 } else { sz1 - sz0 };
            if h == 4 {
                // hotel
                let hw = 0.42; let hd = 0.22;
                let (bx0, bz0, bx1, bz1) = if horiz {
                    (cx - hw * 0.5, cz - hd * 0.5, cx + hw * 0.5, cz + hd * 0.5)
                } else {
                    (cx - hd * 0.5, cz - hw * 0.5, cx + hd * 0.5, cz + hw * 0.5)
                };
                scene.box_(bx0, BY, bz0, bx1, BY + 0.13, bz1, (200, 40, 40), true);
                scene.pyramid(bx0, BY + 0.13, bz0, bx1, BY + 0.25, bz1, (150, 25, 25));
            } else {
                let positions = [0.25_f32, 0.5, 0.75];
                for k in 0..h {
                    let f = positions[k as usize];
                    let (hx, hz) = if horiz {
                        (sx0 + len * f, cz)
                    } else {
                        (cx, sz0 + len * f)
                    };
                    let s = 0.09;
                    scene.box_(hx - s, BY, hz - s, hx + s, BY + 0.12, hz + s, (35, 165, 70), true);
                    scene.pyramid(hx - s - 0.02, BY + 0.12, hz - s - 0.02, hx + s + 0.02, BY + 0.21, hz + s + 0.02, (20, 120, 50));
                }
            }
        }
    }

    // highlight current player's tile
    if g.phase != crate::game::Phase::GameOver {
        let cp = g.players[g.current].pos;
        let (x0, z0, x1, z1) = tile_world(cp);
        let th = 0.07;
        let y0 = BY; let y1 = BY + 0.10;
        let c = (255, 220, 70);
        scene.box_(x0 + 0.03, y0, z0 + 0.03, x1 - 0.03, y1, z0 + 0.03 + th, c, false);
        scene.box_(x0 + 0.03, y0, z1 - 0.03 - th, x1 - 0.03, y1, z1 - 0.03, c, false);
        scene.box_(x0 + 0.03, y0, z0 + 0.03, x0 + 0.03 + th, y1, z1 - 0.03, c, false);
        scene.box_(x1 - 0.03 - th, y0, z0 + 0.03, x1 - 0.03, y1, z1 - 0.03, c, false);
    }

    // player pieces (pawns)
    for (pi, p) in g.players.iter().enumerate() {
        if !p.alive { continue; }
        let (cx, cz, hop) = match moving {
            Some((mp, x, z, hy)) if mp == pi => (x, z, hy),
            _ => {
                let (ax, az) = token_anchor(pi, p.pos);
                (ax, az, 0.0)
            }
        };
        let c = p.color;
        let base_y = BY + 0.005 + hop;
        // soft drop shadow on the tile (stays on the ground, shrinks with hop)
        let sc = 1.0 - hop * 1.2;
        let sh = (196, 194, 184);
        let r = 0.165 * sc;
        scene.quad([cx - r, BY + 0.004, cz - r], [cx - r, BY + 0.004, cz + r],
                   [cx + r, BY + 0.004, cz + r], [cx + r, BY + 0.004, cz - r], sh, [0.0, 1.0, 0.0]);
        draw_token(scene, pi, cx, base_y, cz, c);
    }

/// Classic Monopoly tokens drawn from primitives:
/// 0 top hat, 1 racecar, 2 thimble, 3 scottie dog
/// Sized ~0.8x so a 2x2 cluster fits the middle-lower half of a tile without
/// visually reaching the colour band (see token_anchor).
fn draw_token(scene: &mut Scene, kind: usize, cx: f32, y0: f32, cz: f32, c: (u8, u8, u8)) {
    // darker shade for details
    let d = (c.0 * 2 / 3, c.1 * 2 / 3, c.2 * 2 / 3);
    match kind {
        0 => {
            // top hat: wide brim + tall crown
            scene.cylinder(cx, y0, y0 + 0.032, cz, 0.16, 0.16, c, 14);
            scene.cylinder(cx, y0 + 0.032, y0 + 0.27, cz, 0.10, 0.108, c, 14);
            // band
            scene.cylinder(cx, y0 + 0.032, y0 + 0.088, cz, 0.106, 0.106, d, 14);
        }
        1 => {
            // racecar: low body + cabin + wheels (long axis along +x)
            scene.box_(cx - 0.16, y0 + 0.04, cz - 0.064, cx + 0.16, y0 + 0.104, cz + 0.064, c, false);
            scene.box_(cx - 0.08, y0 + 0.104, cz - 0.048, cx + 0.048, y0 + 0.168, cz + 0.048, d, false);
            // nose wedge
            scene.pyramid(cx + 0.08, y0 + 0.04, cz - 0.064, cx + 0.208, y0 + 0.088, cz + 0.064, c);
            // wheels
            for (wx, wz) in [(-0.104f32, 0.072f32), (0.104, 0.072), (-0.104, -0.072), (0.104, -0.072)] {
                scene.cylinder(cx + wx, y0, y0 + 0.056, cz + wz, 0.04, 0.04, (30, 30, 34), 8);
            }
        }
        2 => {
            // thimble: flared base tapering to a dome
            scene.cylinder(cx, y0, y0 + 0.04, cz, 0.112, 0.096, c, 12);
            scene.cylinder(cx, y0 + 0.04, y0 + 0.208, cz, 0.096, 0.072, c, 12);
            scene.sphere(cx, y0 + 0.208, cz, 0.072, c, 5, 10);
        }
        _ => {
            // scottie dog: body + head + legs + tail + ears
            scene.box_(cx - 0.128, y0 + 0.08, cz - 0.056, cx + 0.08, y0 + 0.176, cz + 0.056, c, false);
            scene.box_(cx + 0.064, y0 + 0.128, cz - 0.048, cx + 0.176, y0 + 0.24, cz + 0.048, c, false);
            // snout
            scene.box_(cx + 0.16, y0 + 0.136, cz - 0.028, cx + 0.224, y0 + 0.176, cz + 0.028, d, false);
            // legs
            for (wx, wz) in [(-0.096f32, 0.04f32), (0.048, 0.04), (-0.096, -0.04), (0.048, -0.04)] {
                scene.box_(cx + wx - 0.024, y0, cz + wz - 0.024, cx + wx + 0.024, y0 + 0.08, cz + wz + 0.024, d, false);
            }
            // tail up
            scene.box_(cx - 0.152, y0 + 0.144, cz - 0.016, cx - 0.112, y0 + 0.256, cz + 0.016, d, false);
            // ears
            scene.box_(cx + 0.08, y0 + 0.224, cz - 0.044, cx + 0.116, y0 + 0.288, cz - 0.012, d, false);
            scene.box_(cx + 0.08, y0 + 0.224, cz + 0.012, cx + 0.116, y0 + 0.288, cz + 0.044, d, false);
        }
    }
}

    // decorative dice in the center showing the last roll
    if g.last_roll_sum > 0 {
        draw_die(scene, -0.55, BY + 0.005, 0.0, g.dice[0]);
        draw_die(scene, 0.55, BY + 0.005, 0.0, g.dice[1]);
    }
}

fn draw_die(scene: &mut Scene, cx: f32, y0: f32, cz: f32, value: u32) {
    let s = 0.36;
    let y1 = y0 + 2.0 * s;
    // shadow on the board
    let sh = (10, 88, 50);
    scene.quad([cx - s - 0.06, y0 - 0.001, cz - s - 0.06], [cx - s - 0.06, y0 - 0.001, cz + s + 0.06],
               [cx + s + 0.06, y0 - 0.001, cz + s + 0.06], [cx + s + 0.06, y0 - 0.001, cz - s - 0.06], sh, [0.0, 1.0, 0.0]);
    scene.box_(cx - s, y0, cz - s, cx + s, y1, cz + s, (245, 245, 245), true);
    // pips on top face
    let g = 0.17;
    let pip: &[(f32, f32)] = match value {
        1 => &[(0.0, 0.0)],
        2 => &[(-g, -g), (g, g)],
        3 => &[(-g, -g), (0.0, 0.0), (g, g)],
        4 => &[(-g, -g), (g, -g), (-g, g), (g, g)],
        5 => &[(-g, -g), (g, -g), (0.0, 0.0), (-g, g), (g, g)],
        _ => &[(-g, -g), (-g, 0.0), (-g, g), (g, -g), (g, 0.0), (g, g)],
    };
    let ps = 0.055;
    for &(px, pz) in pip {
        scene.box_(cx + px - ps, y1, cz + pz - ps, cx + px + ps, y1 + 0.015, cz + pz + ps, (25, 25, 30), false);
    }
}
