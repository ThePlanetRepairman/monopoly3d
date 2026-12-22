// boardtex.rs - paints a crisp classic Atlantic-City style board into a texture buffer.

use crate::font;
use crate::game::BOARD;
use crate::scene;

pub const CREAM: u32 = 0xEEECE2;
pub const INK: u32 = 0x1A1A1A;
/// Light green of the correct four-language board print (was the old dark
/// green 0x0E693A, which users identified as the "wrong board").
pub const GREEN: u32 = 0xD6FEDA;
pub const RED: u32 = 0xC81E28;

pub struct Buf { pub w: usize, pub h: usize, pub data: Vec<u32> }

impl Buf {
    pub fn new(w: usize, h: usize, bg: u32) -> Buf { Buf { w, h, data: vec![bg; w * h] } }
    fn px(&mut self, x: i64, y: i64, c: u32) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.data[y as usize * self.w + x as usize] = c;
        }
    }
    fn rect(&mut self, x: i64, y: i64, rw: i64, rh: i64, c: u32) {
        for yy in y.max(0)..(y + rh).min(self.h as i64) {
            let row = yy as usize * self.w;
            for xx in x.max(0)..(x + rw).min(self.w as i64) {
                self.data[row + xx as usize] = c;
            }
        }
    }
    fn frame(&mut self, x: i64, y: i64, rw: i64, rh: i64, t: i64, c: u32) {
        self.rect(x, y, rw, t, c);
        self.rect(x, y + rh - t, rw, t, c);
        self.rect(x, y, t, rh, c);
        self.rect(x + rw - t, y, t, rh, c);
    }
    fn circle(&mut self, cx: i64, cy: i64, r: i64, c: u32) {
        for dy in -r..=r {
            let dx = ((r * r - dy * dy) as f32).sqrt() as i64;
            self.rect(cx - dx, cy + dy, 2 * dx + 1, 1, c);
        }
    }
    fn tri(&mut self, pts: [(i64, i64); 3], c: u32) {
        let miny = pts.iter().map(|p| p.1).min().unwrap();
        let maxy = pts.iter().map(|p| p.1).max().unwrap();
        for y in miny..=maxy {
            let mut xs = vec![];
            for k in 0..3 {
                let (x1, y1) = pts[k];
                let (x2, y2) = pts[(k + 1) % 3];
                if (y1 <= y && y < y2) || (y2 <= y && y < y1) {
                    let t = (y - y1) as f32 / (y2 - y1) as f32;
                    xs.push(x1 as f32 + t * (x2 - x1) as f32);
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for pair in xs.windows(2) {
                self.rect(pair[0] as i64, y, (pair[1] - pair[0]) as i64 + 1, 1, c);
            }
        }
    }
    /// Draws text centered at (cx, cy), rotated clockwise by angle_deg (screen space, y down).
    pub fn text_angle(&mut self, s: &str, scale: i64, cx: i64, cy: i64, angle_deg: f32, c: u32) {
        let n = s.chars().count() as i64;
        let tw = n * 6 * scale;
        let th = 7 * scale;
        let mut mask = vec![false; (tw * th).max(1) as usize];
        let mut x = 0i64;
        for ch in s.chars() {
            if let Some(g) = font::glyph(ch as u8) {
                for row in 0..7 {
                    for col in 0..5 {
                        if g[row] & (1 << (4 - col)) != 0 {
                            for dy in 0..scale {
                                for dx in 0..scale {
                                    let px = x + col as i64 * scale + dx;
                                    let py = row as i64 * scale + dy;
                                    mask[(py * tw + px) as usize] = true;
                                }
                            }
                        }
                    }
                }
            }
            x += 6 * scale;
        }
        let a = angle_deg.to_radians();
        let (ca, sa) = (a.cos(), a.sin());
        let rad = (((tw * tw + th * th) as f32).sqrt() / 2.0) as i64 + 2;
        for dy in -rad..=rad {
            for dx in -rad..=rad {
                let u = ca * dx as f32 + sa * dy as f32;
                let v = -sa * dx as f32 + ca * dy as f32;
                let sx = (u + tw as f32 / 2.0) as i64;
                let sy = (v + th as f32 / 2.0) as i64;
                if sx >= 0 && sy >= 0 && (sx as usize) < tw as usize
                    && (sy as usize) < th as usize && mask[(sy * tw + sx) as usize]
                {
                    self.px(cx + dx, cy + dy, c);
                }
            }
        }
    }
}

fn wrap(s: &str, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    let mut cur = String::new();
    for w in s.split(' ') {
        if cur.is_empty() {
            cur = w.to_string();
        } else if cur.chars().count() + 1 + w.chars().count() <= max {
            cur.push(' ');
            cur.push_str(w);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = w.to_string();
        }
    }
    if !cur.is_empty() { lines.push(cur); }
    let mut out = vec![];
    for l in lines {
        let cs: Vec<char> = l.chars().collect();
        if cs.len() > max {
            out.push(cs[..max].iter().collect::<String>());
            out.push(cs[max..].iter().collect::<String>());
        } else {
            out.push(l);
        }
    }
    out
}

pub fn paint(cell: i64) -> (usize, usize, Vec<u32>) {
    let n = 11 * cell;
    let mut b = Buf::new(n as usize, n as usize, CREAM);

    // center field
    b.rect(cell, cell, 9 * cell, 9 * cell, GREEN);
    b.frame(cell, cell, 9 * cell, 9 * cell, 5, 0x0A5A32);
    let cc = (5.5 * cell as f64) as i64;
    b.text_angle("MONOPOLY", cell / 24, cc, cc, 45.0, 0xF5EEDC);
    b.text_angle("MONOPOLY", cell / 24 + 1, cc, cc + 2, 45.0, 0xF5EEDC);
    // card decks
    b.rect(cc - 330, cc + 200, 150, 100, 0xF7941D);
    b.frame(cc - 330, cc + 200, 150, 100, 4, INK);
    b.text_angle("?", 8, cc - 255, cc + 250, 45.0, INK);
    b.rect(cc + 180, cc - 300, 150, 100, 0x5F96E1);
    b.frame(cc + 180, cc - 300, 150, 100, 4, INK);
    b.text_angle("CC", 6, cc + 255, cc - 250, 45.0, INK);

    // grid lines + outer border
    for k in 0..=11 {
        let p = k * cell;
        b.rect(p - 1, 0, 2, n, INK);
        b.rect(0, p - 1, n, 2, INK);
    }
    b.frame(0, 0, n, n, 6, INK);

    // tiles
    for i in 0..40 {
        let (gx, gz) = (scene::tile_cell(i).0 as i64, scene::tile_cell(i).1 as i64);
        if i % 10 == 0 { corner(&mut b, i, gx, gz, cell); }
        else { normal_tile(&mut b, i, gx, gz, cell); }
    }
    (n as usize, n as usize, b.data)
}

fn corner(b: &mut Buf, i: usize, gx: i64, gz: i64, cell: i64) {
    let x0 = gx * cell;
    let y0 = gz * cell;
    let cx = x0 + cell / 2;
    let cy = y0 + cell / 2;
    match i {
        0 => { // GO
            b.text_angle("COLLECT", 2, cx, cy - 62, 0.0, INK);
            b.text_angle("$200 SALARY", 2, cx, cy - 40, 0.0, INK);
            b.text_angle("AS YOU PASS", 2, cx, cy - 18, 0.0, INK);
            b.text_angle("GO", 11, cx, cy + 38, 0.0, RED);
            b.rect(x0 + 24, y0 + cell - 18, cell - 40, 8, RED);
            b.tri([(x0 + 26, y0 + cell - 32), (x0 + 26, y0 + cell - 2), (x0 + 2, y0 + cell - 17)], RED);
        }
        10 => { // JAIL
            b.rect(x0, y0, cell, cell, 0xF7941D);
            let bx = x0 + cell / 2;
            let by = y0 + 6;
            b.rect(bx, by, cell / 2 - 6, cell / 2 - 6, 0xF8F6EE);
            b.frame(bx, by, cell / 2 - 6, cell / 2 - 6, 3, INK);
            for k in 0..3 {
                b.rect(bx + 12 + k * 20, by + 8, 4, 40, INK);
            }
            b.text_angle("JAIL", 3, bx + (cell / 2 - 6) / 2, by + 62, 0.0, INK);
            b.text_angle("JUST VISITING", 2, cx + 12, y0 + cell - 18, 0.0, INK);
        }
        20 => { // FREE PARKING
            b.text_angle("FREE", 5, cx, cy - 40, 180.0, INK);
            b.text_angle("PARKING", 4, cx, cy + 5, 180.0, INK);
            b.rect(cx - 34, cy + 38, 68, 16, RED);
            b.rect(cx - 16, cy + 26, 32, 14, RED);
            b.circle(cx - 18, cy + 58, 7, INK);
            b.circle(cx + 18, cy + 58, 7, INK);
        }
        _ => { // GO TO JAIL (30)
            b.text_angle("GO TO", 5, cx, cy - 50, 180.0, RED);
            b.text_angle("JAIL", 6, cx, cy + 5, 180.0, RED);
            b.rect(x0 + 20, y0 + 10, cell - 40, 8, RED);
            b.tri([(x0 + 22, y0 + 2), (x0 + 22, y0 + 26), (x0 - 2, y0 + 14)], RED);
        }
    }
}

fn normal_tile(b: &mut Buf, i: usize, gx: i64, gz: i64, cell: i64) {
    let x0 = gx * cell;
    let y0 = gz * cell;
    let t = &BOARD[i];
    let st = 46i64;

    // stripe on the inner edge, with color per kind
    let stripe = match t.kind {
        crate::game::TileKind::Property => {
            let (r, g, bl) = t.group.unwrap().color();
            ((r as u32) << 16) | ((g as u32) << 8) | bl as u32
        }
        crate::game::TileKind::Railroad => 0x2A2A2A,
        crate::game::TileKind::Utility => 0x8A8A8A,
        crate::game::TileKind::Chance => 0xF7941D,
        crate::game::TileKind::Chest => 0x5F96E1,
        crate::game::TileKind::Tax => 0x6B8E23,
        _ => CREAM,
    };

    // orientation: angle, text-area center, and where the stripe goes
    let (angle, tcx, tcy, sx, sy, sw, sh): (f32, i64, i64, i64, i64, i64, i64) = if gz == 10 {
        (0.0, x0 + cell / 2, y0 + st + (cell - st) / 2, x0, y0, cell, st)
    } else if gz == 0 {
        (180.0, x0 + cell / 2, y0 + (cell - st) / 2, x0, y0 + cell - st, cell, st)
    } else if gx == 0 {
        (90.0, x0 + (cell - st) / 2, y0 + cell / 2, x0 + cell - st, y0, st, cell)
    } else {
        (-90.0, x0 + st + (cell - st) / 2, y0 + cell / 2, x0, y0, st, cell)
    };
    b.rect(sx, sy, sw, sh, stripe);
    b.frame(sx, sy, sw, sh, 2, INK);

    let s = 2i64;
    let line_h = 22i64;
    let ca = angle.to_radians().cos();
    let sa = angle.to_radians().sin();
    // local offset (0, ly) rotated into world space
    let mut place = |ly: i64| -> (i64, i64) {
        (tcx + (-sa * ly as f32) as i64, tcy + (ca * ly as f32) as i64)
    };

    if t.kind == crate::game::TileKind::Chance {
        let (px, py) = place(0);
        b.text_angle("?", 6, px, py, angle, INK);
        return;
    }

    let mut lines = wrap(t.name, 13);
    if lines.len() > 3 { lines.truncate(3); }
    let price = if t.price > 0 { format!("${}", t.price) } else { String::new() };
    let has_price = !price.is_empty();
    let block_h = lines.len() as i64 * line_h + if has_price { 26 } else { 0 };
    let mut ly = -(block_h / 2) + 7;
    for l in &lines {
        let (px, py) = place(ly);
        b.text_angle(l, s, px, py, angle, INK);
        ly += line_h;
    }
    if has_price {
        let (px, py) = place(ly + 4);
        b.text_angle(&price, 3, px, py, angle, 0x333333);
    }
}
