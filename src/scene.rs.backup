// scene.rs - builds the 3D board scene from game state

use crate::game::{Game, TileKind, BOARD};
use crate::render::{Scene, Texture, TexTri};
use std::sync::OnceLock;

/// height of the printed board surface
pub const BY: f32 = 0.125;

static BOARD_TEX: OnceLock<Texture> = OnceLock::new();

pub fn board_texture() -> &'static Texture {
    BOARD_TEX.get_or_init(|| {
        // Prefer the high-res board print (assets/board.raw, 2048x2048 RGB8)
        // extracted & enhanced from the classic 3D Monopoly release.
        if let Ok(bytes) = std::fs::read("assets/board.raw") {
            let w = 2048usize;
            let h = 2048usize;
            if bytes.len() == w * h * 3 {
                let mut data = vec![0u32; w * h];
                for i in 0..w * h {
                    let r = bytes[i * 3] as u32;
                    let g = bytes[i * 3 + 1] as u32;
                    let b = bytes[i * 3 + 2] as u32;
                    data[i] = (r << 16) | (g << 8) | b;
                }
                return Texture::new(w, h, data);
            }
        }
        // Fallback: procedural Atlantic-City style print
        let (w, h, data) = crate::boardtex::paint(186);
        Texture::new(w, h, data)
    })
}

pub fn board_textures() -> &'static [Texture] {
    std::slice::from_ref(board_texture())
}

/// grid cell (gx, gz) for board space i (11x11 board)
pub fn tile_cell(i: usize) -> (usize, usize) {
    match i {
        0..=10 => (10 - i, 10),
        11..=20 => (0, 10 - (i - 10)),
        21..=30 => (i - 20, 0),
        _ => (10, i - 30),
    }
}

pub fn tile_world(i: usize) -> (f32, f32, f32, f32) { // x0, z0, x1, z1
    let (gx, gz) = tile_cell(i);
    let x0 = gx as f32 - 5.5;
    let z0 = gz as f32 - 5.5;
    (x0, z0, x0 + 1.0, z0 + 1.0)
}

/// stripe rectangle on the inner edge of a tile (toward board center)
fn stripe_rect(i: usize, thick: f32) -> (f32, f32, f32, f32) {
    let (x0, z0, x1, z1) = tile_world(i);
    let (gx, gz) = tile_cell(i);
    if gz == 10 { // bottom row: stripe on north edge (z0 side)
        (x0 + 0.06, z0 + 0.04, x1 - 0.06, z0 + 0.04 + thick)
    } else if gz == 0 { // top row: stripe on south edge
        (x0 + 0.06, z1 - 0.04 - thick, x1 - 0.06, z1 - 0.04)
    } else if gx == 0 { // left column: stripe on east edge
        (x0 + 1.0 - 0.04 - thick, z0 + 0.06, x0 + 1.0 - 0.04, z1 - 0.06)
    } else { // right column: stripe on west edge
        (x0 + 0.04, z0 + 0.06, x0 + 0.04 + thick, z1 - 0.06)
    }
}

fn stripe_horizontal(i: usize) -> bool {
    let (_, gz) = tile_cell(i);
    gz == 0 || gz == 10
}

pub fn build_scene(scene: &mut Scene, g: &Game) {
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
            let (sx0, sz0, sx1, sz1) = stripe_rect(i, 0.30);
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
    let offsets = [(-0.24_f32, -0.24_f32), (0.24, -0.24), (-0.24, 0.24), (0.24, 0.24)];
    for (pi, p) in g.players.iter().enumerate() {
        if !p.alive { continue; }
        let (x0, z0, x1, z1) = tile_world(p.pos);
        let (ox, oz) = offsets[pi];
        let cx = (x0 + x1) * 0.5 + ox;
        let cz = (z0 + z1) * 0.5 + oz;
        let c = p.color;
        let base_y = BY + 0.005;
        // soft drop shadow on the tile
        let sh = (196, 194, 184);
        scene.quad([cx - 0.2, BY + 0.004, cz - 0.2], [cx - 0.2, BY + 0.004, cz + 0.2],
                   [cx + 0.2, BY + 0.004, cz + 0.2], [cx + 0.2, BY + 0.004, cz - 0.2], sh, [0.0, 1.0, 0.0]);
        draw_token(scene, pi, cx, base_y, cz, c);
    }

/// Classic Monopoly tokens drawn from primitives:
/// 0 top hat, 1 racecar, 2 thimble, 3 scottie dog
fn draw_token(scene: &mut Scene, kind: usize, cx: f32, y0: f32, cz: f32, c: (u8, u8, u8)) {
    // darker shade for details
    let d = (c.0 * 2 / 3, c.1 * 2 / 3, c.2 * 2 / 3);
    match kind {
        0 => {
            // top hat: wide brim + tall crown
            scene.cylinder(cx, y0, y0 + 0.04, cz, 0.20, 0.20, c, 14);
            scene.cylinder(cx, y0 + 0.04, y0 + 0.34, cz, 0.125, 0.135, c, 14);
            // band
            scene.cylinder(cx, y0 + 0.04, y0 + 0.11, cz, 0.132, 0.132, d, 14);
        }
        1 => {
            // racecar: low body + cabin + wheels
            let rot = 0.0_f32; // facing along +x
            scene.box_(cx - 0.20, y0 + 0.05, cz - 0.08, cx + 0.20, y0 + 0.13, cz + 0.08, c, false);
            scene.box_(cx - 0.10, y0 + 0.13, cz - 0.06, cx + 0.06, y0 + 0.21, cz + 0.06, d, false);
            // nose wedge
            scene.pyramid(cx + 0.10, y0 + 0.05, cz - 0.08, cx + 0.26, y0 + 0.11, cz + 0.08, c);
            // wheels
            for (wx, wz) in [(-0.13f32, 0.09f32), (0.13, 0.09), (-0.13, -0.09), (0.13, -0.09)] {
                scene.cylinder(cx + wx, y0, y0 + 0.07, cz + wz, 0.05, 0.05, (30, 30, 34), 8);
            }
            let _ = rot;
        }
        2 => {
            // thimble: flared base tapering to a dome
            scene.cylinder(cx, y0, y0 + 0.05, cz, 0.14, 0.12, c, 12);
            scene.cylinder(cx, y0 + 0.05, y0 + 0.26, cz, 0.12, 0.09, c, 12);
            scene.sphere(cx, y0 + 0.26, cz, 0.09, c, 5, 10);
        }
        _ => {
            // scottie dog: body + head + legs + tail + ears
            scene.box_(cx - 0.16, y0 + 0.10, cz - 0.07, cx + 0.10, y0 + 0.22, cz + 0.07, c, false);
            scene.box_(cx + 0.08, y0 + 0.16, cz - 0.06, cx + 0.22, y0 + 0.30, cz + 0.06, c, false);
            // snout
            scene.box_(cx + 0.20, y0 + 0.17, cz - 0.035, cx + 0.28, y0 + 0.22, cz + 0.035, d, false);
            // legs
            for (wx, wz) in [(-0.12f32, 0.05f32), (0.06, 0.05), (-0.12, -0.05), (0.06, -0.05)] {
                scene.box_(cx + wx - 0.03, y0, cz + wz - 0.03, cx + wx + 0.03, y0 + 0.10, cz + wz + 0.03, d, false);
            }
            // tail up
            scene.box_(cx - 0.19, y0 + 0.18, cz - 0.02, cx - 0.14, y0 + 0.32, cz + 0.02, d, false);
            // ears
            scene.box_(cx + 0.10, y0 + 0.28, cz - 0.055, cx + 0.145, y0 + 0.36, cz - 0.015, d, false);
            scene.box_(cx + 0.10, y0 + 0.28, cz + 0.015, cx + 0.145, y0 + 0.36, cz + 0.055, d, false);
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
