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
    static CUR_TIME: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

/// Wall-clock seconds for animated scene elements (the neon rim pulse).
/// Set once per frame by the shells; screenshots leave it at 0.
pub fn set_time(t: f32) {
    CUR_TIME.with(|c| c.set(t));
}
fn cur_time() -> f32 {
    CUR_TIME.with(|c| c.get())
}

/// The four language boards are embedded at compile time, zlib-compressed
/// (each ~12 MB raw print becomes ~1.2 MB) and inflated into a texture the
/// first time a language is used, then cached. Every build - native AND the
/// browser client - can show all four prints, and the binaries stay small
/// instead of carrying 48 MB of raw pixels.
static BOARD_US_Z: &[u8] = include_bytes!("../assets/board_us.raw.z");
static BOARD_NL_Z: &[u8] = include_bytes!("../assets/board_nl.raw.z");
static BOARD_UK_Z: &[u8] = include_bytes!("../assets/board_uk.raw.z");
static BOARD_DE_Z: &[u8] = include_bytes!("../assets/board_de.raw.z");

const BOARD_DIM: usize = 2048;

fn tex_from(z: &'static [u8]) -> Texture {
    let mut bytes = Vec::with_capacity(BOARD_DIM * BOARD_DIM * 3);
    std::io::Read::read_to_end(
        &mut flate2::read::ZlibDecoder::new(z),
        &mut bytes,
    )
    .expect("embedded board asset is corrupt");
    assert_eq!(
        bytes.len(),
        BOARD_DIM * BOARD_DIM * 3,
        "embedded board asset has the wrong size"
    );
    let mut data = vec![0u32; BOARD_DIM * BOARD_DIM];
    for i in 0..BOARD_DIM * BOARD_DIM {
        let r = bytes[i * 3] as u32;
        let g = bytes[i * 3 + 1] as u32;
        let b = bytes[i * 3 + 2] as u32;
        data[i] = (r << 16) | (g << 8) | b;
    }
    Texture::new(BOARD_DIM, BOARD_DIM, data)
}

pub fn board_texture_for(lang: Language) -> &'static Texture {
    let (key, bytes): (&'static str, &'static [u8]) = match lang {
        Language::English => ("board_us", BOARD_US_Z),
        Language::Dutch => ("board_nl", BOARD_NL_Z),
        Language::British => ("board_uk", BOARD_UK_Z),
        Language::German => ("board_de", BOARD_DE_Z),
    };
    if !BOARD_TEX.with(|c| c.borrow().contains_key(key)) {
        BOARD_TEX.with(|c| c.borrow_mut().insert(key, tex_from(bytes)));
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

// ---------- rim: dark garden-hose frame + LED segments ----------
// The print ends at 5.5, the base slab at 5.8. Between them sits a recessed
// LED strip (5.49..5.62) and, outside it, a rounded dark-grey "garden hose"
// frame (5.62..5.80) standing 0.07 above the base. Lit tiles show a coloured
// LED segment with a soft glow falloff; everything else stays dark.
const HOSE_IN: f32 = 5.62;
const HOSE_OUT: f32 = 5.80;
const BASE_TOP: f32 = 0.12;
const HOSE_H: f32 = 0.19;      // frame top, bottom/top sides
const HOSE_H_LR: f32 = 0.187;  // left/right a hair lower: at the corners the
                               // higher pair overlaps the lower one and the
                               // tops are never coplanar (no z-fighting)
const FRAME_GREY: (u8, u8, u8) = (66, 66, 76);
const FRAME_HI: (u8, u8, u8) = (102, 102, 116);
const BASE_DARK: (u8, u8, u8) = (40, 40, 48);

/// The four capsule tubes + their lighter top highlight stadiums that form
/// the rounded hose frame around the whole rim.
fn draw_hose_frame(scene: &mut Scene) {
    scene.rounded_tube(-HOSE_OUT, HOSE_IN, HOSE_OUT, HOSE_OUT, BASE_TOP, HOSE_H, 0.09, FRAME_GREY);
    scene.rounded_tube(-HOSE_OUT, -HOSE_OUT, HOSE_OUT, -HOSE_IN, BASE_TOP, HOSE_H, 0.09, FRAME_GREY);
    scene.rounded_tube(-HOSE_OUT, -HOSE_OUT, -HOSE_IN, HOSE_OUT, BASE_TOP, HOSE_H_LR, 0.09, FRAME_GREY);
    scene.rounded_tube(HOSE_IN, -HOSE_OUT, HOSE_OUT, HOSE_OUT, BASE_TOP, HOSE_H_LR, 0.09, FRAME_GREY);
    // highlight: narrower, lighter stadium riding each top face (sunk 0.005
    // into the frame so no face is ever coplanar with the one below)
    let hi = 0.012;
    scene.rounded_tube(-5.70, HOSE_IN + 0.04, 5.70, HOSE_OUT - 0.04, HOSE_H - 0.005, HOSE_H + hi, 0.05, FRAME_HI);
    scene.rounded_tube(-5.70, -HOSE_OUT + 0.04, 5.70, -HOSE_IN - 0.04, HOSE_H - 0.005, HOSE_H + hi, 0.05, FRAME_HI);
    scene.rounded_tube(-HOSE_OUT + 0.04, -5.70, -HOSE_IN - 0.04, 5.70, HOSE_H_LR - 0.005, HOSE_H_LR + hi, 0.05, FRAME_HI);
    scene.rounded_tube(HOSE_IN + 0.04, -5.70, HOSE_OUT - 0.04, 5.70, HOSE_H_LR - 0.005, HOSE_H_LR + hi, 0.05, FRAME_HI);
}

/// Flat glow pad mapped to the rim band: `horiz` picks whether `a` runs along
/// x (bottom/top) or along z (left/right); `b` is the depth into the band.
/// The along-rim ends (`a0`/`a1`) are kept SQUARE and the depth ends rounded:
/// neighbouring lit segments must butt seamlessly into a continuous light,
/// so rounding the along-rim ends would open dark slivers at every joint.
fn led_pad(scene: &mut Scene, horiz: bool, a0: f32, a1: f32, b0: f32, b1: f32,
           y: f32, r: f32, col: (u8, u8, u8)) {
    // radius applies across the band only; along the rim the pad is square
    // so adjacent pads share a full edge (r = 0 there).
    if horiz {
        scene.rounded_rect(a0, b0, a1, b1, y, 0.0, col);
    } else {
        scene.rounded_rect(b0, a0, b1, a1, y, 0.0, col);
    }
}

/// One lit LED segment for tile `i`: recessed colour strip between the print
/// edge and the hose, soft glow falloff, bright pulsed core tube, and a hint
/// of light spilling onto the inner edge of the hose top. `c` is the LED
/// colour (owner / token / blink mix), `pulse` in 0..1.
fn draw_led_segment(scene: &mut Scene, i: usize, c: (u8, u8, u8), pulse: f32) {
    let (x0, z0, x1, z1) = tile_world(i);
    // No inset along the rim: segments run tile-edge to tile-edge so a run of
    // lit tiles reads as one continuous light (previously G=0.05 plus the
    // rounded ends left a dark sliver at every joint).
    const G: f32 = 0.0;
    let mixc = |f: f32| -> (u8, u8, u8) {
        (
            (BASE_DARK.0 as f32 + (c.0 as f32 - BASE_DARK.0 as f32) * f) as u8,
            (BASE_DARK.1 as f32 + (c.1 as f32 - BASE_DARK.1 as f32) * f) as u8,
            (BASE_DARK.2 as f32 + (c.2 as f32 - BASE_DARK.2 as f32) * f) as u8,
        )
    };
    // bright core: LED colour lifted toward white, gently pulsed
    let lift = 0.25;
    let bright = 0.82 + 0.18 * pulse;
    let core = (
        ((c.0 as f32 + (255.0 - c.0 as f32) * lift) * bright) as u8,
        ((c.1 as f32 + (255.0 - c.1 as f32) * lift) * bright) as u8,
        ((c.2 as f32 + (255.0 - c.2 as f32) * lift) * bright) as u8,
    );
    match tile_side(i) {
        Side::Bottom => {
            let (a0, a1) = (x0 + G, x1 - G);
            led_pad(scene, true, a0, a1, 5.505, 5.652, 0.126, 0.03, mixc(0.22));
            led_pad(scene, true, a0, a1, 5.512, 5.630, 0.128, 0.03, mixc(0.48));
            scene.rounded_tube(a0, 5.532, a1, 5.607, BASE_TOP, BASE_TOP + 0.034, 0.028, core);
            led_pad(scene, true, a0, a1, HOSE_IN, 5.660, HOSE_H + 0.003, 0.02, mixc(0.30));
        }
        Side::Top => {
            let (a0, a1) = (x0 + G, x1 - G);
            led_pad(scene, true, a0, a1, -5.652, -5.505, 0.126, 0.03, mixc(0.22));
            led_pad(scene, true, a0, a1, -5.630, -5.512, 0.128, 0.03, mixc(0.48));
            scene.rounded_tube(a0, -5.607, a1, -5.532, BASE_TOP, BASE_TOP + 0.034, 0.028, core);
            led_pad(scene, true, a0, a1, -5.660, -HOSE_IN, HOSE_H + 0.003, 0.02, mixc(0.30));
        }
        Side::Left => {
            let (a0, a1) = (z0 + G, z1 - G);
            led_pad(scene, false, a0, a1, -5.652, -5.505, 0.126, 0.03, mixc(0.22));
            led_pad(scene, false, a0, a1, -5.630, -5.512, 0.128, 0.03, mixc(0.48));
            scene.rounded_tube(-5.607, a0, -5.532, a1, BASE_TOP, BASE_TOP + 0.034, 0.028, core);
            led_pad(scene, false, a0, a1, -5.660, -HOSE_IN, HOSE_H + 0.003, 0.02, mixc(0.30));
        }
        Side::Right => {
            let (a0, a1) = (z0 + G, z1 - G);
            led_pad(scene, false, a0, a1, 5.505, 5.652, 0.126, 0.03, mixc(0.22));
            led_pad(scene, false, a0, a1, 5.512, 5.630, 0.128, 0.03, mixc(0.48));
            scene.rounded_tube(5.532, a0, 5.607, a1, BASE_TOP, BASE_TOP + 0.034, 0.028, core);
            led_pad(scene, false, a0, a1, HOSE_IN, 5.660, HOSE_H + 0.003, 0.02, mixc(0.30));
        }
        Side::Corner => {
            // square patch in the corner of the strip zone
            let (sx, sz) = match i {
                0 => (1.0f32, 1.0f32),    // GO: bottom-right
                10 => (-1.0, 1.0),        // JAIL: bottom-left
                20 => (-1.0, -1.0),       // FREE PARKING: top-left
                _ => (1.0, -1.0),         // GO TO JAIL: top-right
            };
            let mp = |s: f32, sg: f32| if sg > 0.0 { s } else { -s };
            let (xa, xb) = (mp(5.505, sx), mp(5.652, sx));
            let (za, zb) = (mp(5.505, sz), mp(5.652, sz));
            let (x2a, x2b) = (mp(5.512, sx), mp(5.630, sx));
            let (z2a, z2b) = (mp(5.512, sz), mp(5.630, sz));
            let (xa3, xb3) = (mp(5.532, sx), mp(5.607, sx));
            let (za3, zb3) = (mp(5.532, sz), mp(5.607, sz));
            let (xa4, xb4) = (mp(HOSE_IN, sx), mp(5.660, sx));
            let (za4, zb4) = (mp(HOSE_IN, sz), mp(5.660, sz));
            // corner pads: square on the rim-facing sides so they meet the
            // adjacent side-tile segments without a dark sliver (r = 0)
            scene.rounded_rect(xa.min(xb), za.min(zb), xa.max(xb), za.max(zb), 0.126, 0.0, mixc(0.22));
            scene.rounded_rect(x2a.min(x2b), z2a.min(z2b), x2a.max(x2b), z2a.max(z2b), 0.128, 0.0, mixc(0.48));
            scene.rounded_tube(xa3.min(xb3), za3.min(zb3), xa3.max(xb3), za3.max(zb3),
                BASE_TOP, BASE_TOP + 0.034, 0.028, core);
            scene.rounded_rect(xa4.min(xb4), za4.min(zb4), xa4.max(xb4), za4.max(zb4),
                HOSE_H + 0.003, 0.0, mixc(0.30));
        }
    }
}

/// Extra light on the VERY OUTER rim: a glowing pad on top of the dark hose
/// in the player's colour, sitting under the token and sliding along the rim
/// with it - including while the token is mid-walk. (x, z) is the token's
/// current world position; the pad is projected onto the square ring of the
/// hose centreline (R = 5.71), nearest side wins.
fn draw_rim_follower(scene: &mut Scene, x: f32, z: f32, c: (u8, u8, u8), t: f32) {
    const R: f32 = 5.71;    // hose centreline
    const HW: f32 = 0.082;  // half-width across the hose top
    const CL: f32 = 0.42;   // keep the pad on the straight run, off the corners
    let sx = if x >= 0.0 { 1.0 } else { -1.0 };
    let sz = if z >= 0.0 { 1.0 } else { -1.0 };
    const PO: f32 = 5.806;  // outer wall plane, a hair outside the slab face
    const TABLE_Y: f32 = -0.294;
    // distance from the token to the vertical sides (|x| = R) vs the
    // horizontal ones (|z| = R); nearest side gets the light
    let dv = (x.abs() - R).abs().max(0.0).hypot((z.abs() - R).max(0.0));
    let dh = (z.abs() - R).abs().max(0.0).hypot((x.abs() - R).max(0.0));
    let (along, horiz) = if dv <= dh {
        (z.clamp(-R + CL, R - CL), false)
    } else {
        (x.clamp(-R + CL, R - CL), true)
    };
    let y_top = if horiz { HOSE_H } else { HOSE_H_LR };
    let pulse = 0.5 + 0.5 * (t * 3.0).sin();
    // lift toward white for the lit core, gently pulsed
    let bright = 0.85 + 0.15 * pulse;
    let core = (
        ((c.0 as f32 + (255.0 - c.0 as f32) * 0.22) * bright) as u8,
        ((c.1 as f32 + (255.0 - c.1 as f32) * 0.22) * bright) as u8,
        ((c.2 as f32 + (255.0 - c.2 as f32) * 0.22) * bright) as u8,
    );
    let mixw = |a: (u8, u8, u8), b: (u8, u8, u8), f: f32| -> (u8, u8, u8) {
        (
            (a.0 as f32 + (b.0 as f32 - a.0 as f32) * f) as u8,
            (a.1 as f32 + (b.1 as f32 - a.1 as f32) * f) as u8,
            (a.2 as f32 + (b.2 as f32 - a.2 as f32) * f) as u8,
        )
    };

    // NOTE: the old "glow pool" on the table is gone on purpose. The software
    // rasterizer has no alpha blending and no bloom, so any falloff halo ends
    // up as blocky steps on a square patch - per the player's call: no proper
    // rounded glow means no glow at all. The light now reads from the lit
    // core tube, the round spill pad on the hose top and the wall band below.

    // ---- 1) the colour band on the OUTER wall: from the hose top all the
    // way down to the brown table. Vertical gradient quads (bright crown,
    // saturated body), emissive so the wall reads as lit, not shaded.
    const NB: usize = 8;
    for k in 0..NB {
        let f0 = k as f32 / NB as f32;
        let f1 = (k + 1) as f32 / NB as f32;
        let ya = y_top - (y_top - TABLE_Y) * f0;
        let yb = y_top - (y_top - TABLE_Y) * f1;
        let l = 0.22 * bright * (1.0 - f0);
        let col = (
            (c.0 as f32 + (255.0 - c.0 as f32) * l) as u8,
            (c.1 as f32 + (255.0 - c.1 as f32) * l) as u8,
            (c.2 as f32 + (255.0 - c.2 as f32) * l) as u8,
        );
        let hl = 0.31;
        if horiz {
            let nrm = [0.0, 0.0, sz];
            if sz > 0.0 {
                scene.quad_em([along + hl, yb, PO], [along - hl, yb, PO],
                    [along - hl, ya, PO], [along + hl, ya, PO], col, nrm);
            } else {
                scene.quad_em([along - hl, yb, -PO], [along + hl, yb, -PO],
                    [along + hl, ya, -PO], [along - hl, ya, -PO], col, nrm);
            }
        } else {
            let nrm = [sx, 0.0, 0.0];
            if sx > 0.0 {
                scene.quad_em([PO, yb, along - hl], [PO, yb, along + hl],
                    [PO, ya, along + hl], [PO, ya, along - hl], col, nrm);
            } else {
                scene.quad_em([-PO, yb, along + hl], [-PO, yb, along - hl],
                    [-PO, ya, along - hl], [-PO, ya, along + hl], col, nrm);
            }
        }
    }

    // ---- 2) emissive pads on the hose top: soft spill, then bright core
    let (b0, b1) = if (horiz && sz > 0.0) || (!horiz && sx > 0.0) {
        (R - HW, R + HW)
    } else {
        (-R - HW, -R + HW)
    };
    let spill = mixw(BASE_DARK, c, 0.45);
    if horiz {
        scene.rounded_rect_em(along - 0.52, b0.min(b1) - 0.02, along + 0.52, b0.max(b1) + 0.02,
            y_top + 0.002, 0.06, spill);
        scene.rounded_tube_em(along - 0.31, b0.min(b1), along + 0.31, b0.max(b1),
            y_top, y_top + 0.030, 0.028, core);
    } else {
        scene.rounded_rect_em(b0.min(b1) - 0.02, along - 0.52, b0.max(b1) + 0.02, along + 0.52,
            y_top + 0.002, 0.06, spill);
        scene.rounded_tube_em(b0.min(b1), along - 0.31, b0.max(b1), along + 0.31,
            y_top, y_top + 0.030, 0.028, core);
    }
}

// ---------- LED segment state: owner colour, token colour, contest blink ----------

/// A contested tile: another player's token stands on an owned property.
/// The segment blinks between the two colours - 0.5 s per cycle at first,
/// slowing to 1.5 s once the rent has been paid - and falls back to the
/// owner's colour when the turn ends.
struct Contest { who: usize, start: f32, paid: bool }

thread_local! {
    static CONTESTS: RefCell<HashMap<usize, Contest>> = RefCell::new(HashMap::new());
    static LAST_POS: RefCell<Vec<isize>> = RefCell::new(Vec::new());
    static LAST_LOG: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn update_contests(g: &Game, t: f32) {
    // rent paid? scan NEW log lines for "RENT" next to a board name
    {
        let mut last = LAST_LOG.with(|c| c.get());
        if last > g.log.len() { last = 0; } // trimmed log or a brand-new game
        for line in g.log.iter().skip(last) {
            if line.contains("RENT") {
                for i in 1..40usize {
                    if line.contains(BOARD[i].name) {
                        CONTESTS.with(|c| {
                            if let Some(ct) = c.borrow_mut().get_mut(&i) { ct.paid = true; }
                        });
                    }
                }
            }
        }
        LAST_LOG.with(|c| c.set(g.log.len()));
    }
    // landings: a player moved onto a tile owned by somebody else
    LAST_POS.with(|lp| {
        let mut lp = lp.borrow_mut();
        while lp.len() < g.players.len() { lp.push(-1); }
        for (pi, p) in g.players.iter().enumerate() {
            if lp[pi] as usize != p.pos {
                if let Some(o) = g.owner[p.pos] {
                    if o != pi {
                        CONTESTS.with(|c| {
                            c.borrow_mut().insert(p.pos, Contest { who: pi, start: t, paid: false });
                        });
                    }
                }
                lp[pi] = p.pos as isize;
            }
        }
    });
    // a contest ends with the turn (or when the intruder leaves the tile)
    CONTESTS.with(|c| c.borrow_mut().retain(|&i, ct| {
        g.current == ct.who && g.players[ct.who].pos == i && g.owner[i].is_some()
    }));
}

/// Per-tile LED colours for this frame:
/// - owned tiles stay lit in the owner's colour;
/// - unowned tiles light up in the colour of the token standing on them;
/// - contested tiles blink between owner and intruder colour.
fn led_map(g: &Game, t: f32) -> Vec<(usize, (u8, u8, u8))> {
    update_contests(g, t);
    let mut m: HashMap<usize, (u8, u8, u8)> = HashMap::new();
    for i in 0..40 {
        if let Some(o) = g.owner[i] {
            m.insert(i, g.players[o].color);
        }
    }
    for p in g.players.iter() {
        if !p.alive { continue; }
        if g.owner[p.pos].is_none() {
            m.entry(p.pos).or_insert(p.color);
        }
    }
    CONTESTS.with(|c| {
        for (&i, ct) in c.borrow().iter() {
            let owner = g.players[g.owner[i].unwrap()].color;
            let intruder = g.players[ct.who].color;
            let period = if ct.paid { 1.5 } else { 0.5 };
            let ph = ((t - ct.start) / period) % 1.0;
            m.insert(i, if ph < 0.5 { owner } else { intruder });
        }
    });
    let mut out: Vec<(usize, (u8, u8, u8))> = m.into_iter().collect();
    out.sort_by_key(|&(i, _)| i);
    out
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
    const ROWS: [f32; 2] = [0.21, 0.52];
    match tile_side(i) {
        Side::Bottom => (cx + if pi % 2 == 0 { -0.20 } else { 0.20 }, z1 - ROWS[pi / 2]),
        Side::Top => (cx + if pi % 2 == 0 { -0.20 } else { 0.20 }, z0 + ROWS[pi / 2]),
        Side::Left => (x0 + ROWS[pi / 2], cz + if pi % 2 == 0 { -0.20 } else { 0.20 }),
        Side::Right => (x1 - ROWS[pi / 2], cz + if pi % 2 == 0 { -0.20 } else { 0.20 }),
        Side::Corner => (
            cx + if pi % 2 == 0 { -0.31 } else { 0.31 },
            cz + if pi / 2 == 0 { -0.31 } else { 0.31 },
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
    // board base: dark charcoal slab; the print surface (below) covers the
    // middle, so only the rim band around it shows this dark colour.
    scene.box_(-5.8, -0.3, -5.8, 5.8, 0.12, 5.8, (46, 46, 54), true);

    // printed board surface: an 8x8 grid of textured quads instead of one
    // giant quad. The renderer picks the mip level per TRIANGLE from its
    // screen span, so a single whole-board quad forced one (too coarse) mip
    // for everything and the print looked soft; per-cell selection keeps the
    // near half of the board sharp and the far half cheap.
    {
        // 16x16 instead of 8x8: smaller quads => the per-triangle mip pick is
        // far more local, so the print stays sharp near and clean far without
        // one coarse mip smearing a whole near tile.
        const N: usize = 16;
        let e = 5.5_f32;
        let y = BY;
        let step = (2.0 * e) / N as f32;
        for gy in 0..N {
            for gx in 0..N {
                let x0 = -e + gx as f32 * step;
                let x1 = x0 + step;
                let z0 = -e + gy as f32 * step;
                let z1 = z0 + step;
                let u0 = gx as f32 / N as f32;
                let u1 = (gx + 1) as f32 / N as f32;
                let v0 = gy as f32 / N as f32;
                let v1 = (gy + 1) as f32 / N as f32;
                let a = [x0, y, z0]; let b = [x0, y, z1]; let c = [x1, y, z1]; let d = [x1, y, z0];
                scene.tex_tris.push(TexTri { v: [a, b, c], uv: [[u0, v0], [u0, v1], [u1, v1]], tex: 0, normal: [0.0, 1.0, 0.0] });
                scene.tex_tris.push(TexTri { v: [a, c, d], uv: [[u0, v0], [u1, v1], [u1, v0]], tex: 0, normal: [0.0, 1.0, 0.0] });
            }
        }
    }

    // tiles: houses, (surface art comes from the texture; ownership is shown
    // by the rim LED segments, not by rings on the print)
    for i in 0..40 {
        let (x0, z0, x1, z1) = tile_world(i);
        let t = &BOARD[i];

        // houses / hotel
        let h = g.houses[i];
        if h > 0 && t.kind == TileKind::Property {
            let horiz = stripe_horizontal(i);
            let (sx0, sz0, sx1, sz1) = stripe_rect(i);
            let cx = (sx0 + sx1) * 0.5;
            let cz = (sz0 + sz1) * 0.5;
            let len = if horiz { sx1 - sx0 } else { sz1 - sz0 };
            if h == 4 {
                // hotel: a little larger than a house, red with dark roof
                let hw = 0.26; let hd = 0.18;
                let (bx0, bz0, bx1, bz1) = if horiz {
                    (cx - hw * 0.5, cz - hd * 0.5, cx + hw * 0.5, cz + hd * 0.5)
                } else {
                    (cx - hd * 0.5, cz - hw * 0.5, cx + hd * 0.5, cz + hw * 0.5)
                };
                scene.box_(bx0, BY, bz0, bx1, BY + 0.12, bz1, (205, 45, 45), true);
                scene.pyramid(bx0, BY + 0.12, bz0, bx1, BY + 0.20, bz1, (160, 28, 28));
            } else {
                // up to four light-green houses share the colour strip
                let positions: &[f32] = match h {
                    1 => &[0.5],
                    2 => &[0.3125, 0.6875],
                    3 => &[0.2, 0.5, 0.8],
                    _ => &[0.125, 0.375, 0.625, 0.875],
                };
                for k in 0..h {
                    let f = positions[k as usize];
                    let (hx, hz) = if horiz {
                        (sx0 + len * f, cz)
                    } else {
                        (cx, sz0 + len * f)
                    };
                    let s = 0.075;
                    scene.box_(hx - s, BY, hz - s, hx + s, BY + 0.10, hz + s, (140, 230, 160), true);
                    scene.pyramid(hx - s - 0.02, BY + 0.10, hz - s - 0.02, hx + s + 0.02, BY + 0.17, hz + s + 0.02, (90, 200, 120));
                }
            }
        }
    }

    // ---- rim: dark hose frame with LED segments ----
    {
        let t = cur_time();
        draw_hose_frame(scene);
        for (i, c) in led_map(g, t) {
            let pulse = 0.5 + 0.5 * (t * 3.0 + i as f32 * 0.35).sin();
            draw_led_segment(scene, i, c, pulse);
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
        let r = 0.20 * sc;
        scene.quad([cx - r, BY + 0.004, cz - r], [cx - r, BY + 0.004, cz + r],
                   [cx + r, BY + 0.004, cz + r], [cx + r, BY + 0.004, cz - r], sh, [0.0, 1.0, 0.0]);
        draw_token(scene, pi, cx, base_y, cz, c);
        // follower light on the outer rim: tracks this token's live position,
        // so it slides along the hose even while the token is mid-walk
        draw_rim_follower(scene, cx, cz, c, cur_time());
    }

/// Classic Monopoly tokens drawn from primitives:
/// 0 top hat, 1 racecar, 2 thimble, 3 scottie dog
/// ~1.2x the old proportions: reads clearly from the default camera while a
/// 2x2 cluster still fits a tile without reaching the colour band.
fn draw_token(scene: &mut Scene, kind: usize, cx: f32, y0: f32, cz: f32, c: (u8, u8, u8)) {
    // darker shade for details
    let d = ((c.0 as u16 * 2 / 3) as u8, (c.1 as u16 * 2 / 3) as u8, (c.2 as u16 * 2 / 3) as u8);
    match kind {
        0 => {
            // top hat: wide brim + tall crown
            scene.cylinder(cx, y0, y0 + 0.038, cz, 0.192, 0.192, c, 16);
            scene.cylinder(cx, y0 + 0.038, y0 + 0.324, cz, 0.12, 0.13, c, 16);
            // band
            scene.cylinder(cx, y0 + 0.038, y0 + 0.105, cz, 0.128, 0.128, d, 16);
        }
        1 => {
            // racecar: low body + cabin + wheels (long axis along +x)
            scene.box_(cx - 0.192, y0 + 0.048, cz - 0.077, cx + 0.192, y0 + 0.125, cz + 0.077, c, false);
            scene.box_(cx - 0.096, y0 + 0.125, cz - 0.058, cx + 0.058, y0 + 0.202, cz + 0.058, d, false);
            // nose wedge
            scene.pyramid(cx + 0.096, y0 + 0.048, cz - 0.077, cx + 0.25, y0 + 0.106, cz + 0.077, c);
            // wheels
            for (wx, wz) in [(-0.125f32, 0.086f32), (0.125, 0.086), (-0.125, -0.086), (0.125, -0.086)] {
                scene.cylinder(cx + wx, y0, y0 + 0.067, cz + wz, 0.048, 0.048, (30, 30, 34), 10);
            }
        }
        2 => {
            // thimble: flared base tapering to a dome
            scene.cylinder(cx, y0, y0 + 0.048, cz, 0.134, 0.115, c, 14);
            scene.cylinder(cx, y0 + 0.048, y0 + 0.25, cz, 0.115, 0.086, c, 14);
            scene.sphere(cx, y0 + 0.25, cz, 0.086, c, 6, 12);
        }
        _ => {
            // scottie dog: body + head + legs + tail + ears
            scene.box_(cx - 0.154, y0 + 0.096, cz - 0.067, cx + 0.096, y0 + 0.211, cz + 0.067, c, false);
            scene.box_(cx + 0.077, y0 + 0.154, cz - 0.058, cx + 0.211, y0 + 0.288, cz + 0.058, c, false);
            // snout
            scene.box_(cx + 0.192, y0 + 0.163, cz - 0.034, cx + 0.269, y0 + 0.211, cz + 0.034, d, false);
            // legs
            for (wx, wz) in [(-0.115f32, 0.048f32), (0.058, 0.048), (-0.115, -0.048), (0.058, -0.048)] {
                scene.box_(cx + wx - 0.029, y0, cz + wz - 0.029, cx + wx + 0.029, y0 + 0.096, cz + wz + 0.029, d, false);
            }
            // tail up
            scene.box_(cx - 0.182, y0 + 0.173, cz - 0.019, cx - 0.134, y0 + 0.307, cz + 0.019, d, false);
            // ears
            scene.box_(cx + 0.096, y0 + 0.269, cz - 0.053, cx + 0.139, y0 + 0.346, cz - 0.014, d, false);
            scene.box_(cx + 0.096, y0 + 0.269, cz + 0.014, cx + 0.139, y0 + 0.346, cz + 0.053, d, false);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lang_name(lang: Language) -> &'static str {
        match lang {
            Language::English => "EN",
            Language::Dutch => "NL",
            Language::British => "UK",
            Language::German => "DE",
        }
    }

    /// Regression guard: every language board must be the correct light-
    /// green print with the red Monopoly banner in the middle. The old dark
    /// green board (RGB 14,105,58) may never come back - not as a file
    /// fallback, not as a procedural painter.
    #[test]
    fn all_language_boards_are_the_light_green_print() {
        for lang in [
            Language::English,
            Language::Dutch,
            Language::British,
            Language::German,
        ] {
            let t = board_texture_for(lang);
            let px = |x: usize, y: usize| t.data[y * t.w + x];
            // light-green field around the centre logo
            for &(x, y) in &[(700, 1024), (1024, 700), (1400, 1400), (800, 800)] {
                let c = px(x, y);
                let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
                assert!(
                    g > 240 && r > 180 && b > 180,
                    "{}: centre field is not light green at ({},{}): {:06X}",
                    lang_name(lang),
                    x,
                    y,
                    c
                );
            }
            // solid red Monopoly banner dead centre
            let c = px(1024, 1024);
            let (r, g, _) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
            assert!(
                r > 200 && g < 80,
                "{}: red Monopoly banner missing at centre: {:06X}",
                lang_name(lang),
                c
            );
        }
    }
}
