// render.rs - tiny software 3D engine: camera, meshes, z-buffered rasterizer.

pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy)]
pub struct Tri {
    pub v: [[f32; 3]; 3],
    pub color: Rgb,
    pub normal: [f32; 3],
}

#[derive(Clone, Copy)]
pub struct TexTri {
    pub v: [[f32; 3]; 3],
    pub uv: [[f32; 2]; 3],
    pub tex: usize,
    pub normal: [f32; 3],
}

/// RGBA texture with a mipmap chain (box-filtered halves), 0x00RRGGBB pixels.
pub struct Texture {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u32>,
    mips: Vec<(usize, usize, Vec<u32>)>,
}

impl Texture {
    pub fn new(w: usize, h: usize, data: Vec<u32>) -> Texture {
        let mut mips = vec![(w, h, data.clone())];
        let (mut mw, mut mh) = (w, h);
        while mw > 1 || mh > 1 {
            let (nw, nh) = ((mw + 1) / 2, (mh + 1) / 2);
            let (sw, sh_, sd) = (mips.last().unwrap().0, mips.last().unwrap().1, &mips.last().unwrap().2);
            let mut nd = vec![0u32; nw * nh];
            for y in 0..nh {
                for x in 0..nw {
                    let (mut sr, mut sg, mut sb, mut n) = (0u32, 0u32, 0u32, 0u32);
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let (sx, sy) = (x * 2 + dx, y * 2 + dy);
                            if sx < sw && sy < sh_ { // guard against odd sizes
                                let p = sd[sy.min(sh_ - 1) * sw + sx.min(sw - 1)];
                                sr += p >> 16 & 0xff;
                                sg += p >> 8 & 0xff;
                                sb += p & 0xff;
                                n += 1;
                            }
                        }
                    }
                    nd[y * nw + x] = ((sr / n) << 16) | ((sg / n) << 8) | (sb / n);
                }
            }
            mw = nw;
            mh = nh;
            mips.push((nw, nh, nd));
        }
        Texture { w, h, data, mips }
    }

    fn sample(&self, lod: f32, u: f32, v: f32) -> u32 {
        let m = (lod.round() as usize).min(self.mips.len() - 1);
        let (mw, mh, d) = &self.mips[m];
        let x = (u * *mw as f32) as usize;
        let y = (v * *mh as f32) as usize;
        d[y.min(mh - 1) * mw + x.min(mw - 1)]
    }
}

pub struct Scene {
    pub tris: Vec<Tri>,
    pub tex_tris: Vec<TexTri>,
}

const LIGHT: [f32; 3] = [-0.45, 0.8, 0.4]; // normalized-ish directional light

impl Scene {
    pub fn new() -> Scene { Scene { tris: Vec::with_capacity(8192), tex_tris: Vec::new() } }

    pub fn clear(&mut self) { self.tris.clear(); self.tex_tris.clear(); }

    pub fn tex_quad(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3],
                     uv: [[f32; 2]; 4], tex: usize, normal: [f32; 3]) {
        self.tex_tris.push(TexTri { v: [a, b, c], uv: [uv[0], uv[1], uv[2]], tex, normal });
        self.tex_tris.push(TexTri { v: [a, c, d], uv: [uv[0], uv[2], uv[3]], tex, normal });
    }

    fn push(&mut self, v: [[f32; 3]; 3], color: Rgb, normal: [f32; 3]) {
        self.tris.push(Tri { v, color, normal });
    }

    pub fn quad(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], color: Rgb, normal: [f32; 3]) {
        self.push([a, b, c], color, normal);
        self.push([a, c, d], color, normal);
    }

    /// Axis-aligned box from (x0,z0) to (x1,z1), y from y0 to y1.
    pub fn box_(&mut self, x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32, color: Rgb, shade_sides: bool) {
        let (r, g, b) = color;
        let top = (r, g, b);
        let side = if shade_sides { (r * 3 / 4, g * 3 / 4, b * 3 / 4) } else { color };
        let side2 = if shade_sides { (r / 2, g / 2, b / 2) } else { color };
        // top
        self.quad([x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0], top, [0.0, 1.0, 0.0]);
        // bottom
        self.quad([x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1], side2, [0.0, -1.0, 0.0]);
        // north (z0)
        self.quad([x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0], side, [0.0, 0.0, -1.0]);
        // south (z1)
        self.quad([x1, y0, z1], [x0, y0, z1], [x0, y1, z1], [x1, y1, z1], side, [0.0, 0.0, 1.0]);
        // west (x0)
        self.quad([x0, y0, z1], [x0, y0, z0], [x0, y1, z0], [x0, y1, z1], side2, [-1.0, 0.0, 0.0]);
        // east (x1)
        self.quad([x1, y0, z0], [x1, y0, z1], [x1, y1, z1], [x1, y1, z0], side2, [1.0, 0.0, 0.0]);
    }

    /// Vertical cylinder (for pawn bases etc.)
    pub fn cylinder(&mut self, cx: f32, y0: f32, y1: f32, cz: f32, r0: f32, r1: f32, color: Rgb, seg: usize) {
        for i in 0..seg {
            let a0 = std::f32::consts::TAU * i as f32 / seg as f32;
            let a1 = std::f32::consts::TAU * (i + 1) as f32 / seg as f32;
            let p00 = [cx + r0 * a0.cos(), y0, cz + r0 * a0.sin()];
            let p01 = [cx + r0 * a1.cos(), y0, cz + r0 * a1.sin()];
            let p10 = [cx + r1 * a0.cos(), y1, cz + r1 * a0.sin()];
            let p11 = [cx + r1 * a1.cos(), y1, cz + r1 * a1.sin()];
            let mid = (a0 + a1) * 0.5;
            let n = [mid.cos(), 0.25, mid.sin()];
            if r0 == r1 {
                self.quad(p00, p01, p11, p10, color, n);
            } else {
                // cone side: two triangles
                self.push([p00, p01, p11], color, n);
                self.push([p00, p11, p10], color, n);
            }
            // top cap
            self.push([[cx, y1, cz], p10, p11], color, [0.0, 1.0, 0.0]);
        }
    }

    pub fn sphere(&mut self, cx: f32, cy: f32, cz: f32, r: f32, color: Rgb, rings: usize, segs: usize) {
        for i in 0..rings {
            let t0 = std::f32::consts::PI * i as f32 / rings as f32;
            let t1 = std::f32::consts::PI * (i + 1) as f32 / rings as f32;
            for j in 0..segs {
                let p0 = std::f32::consts::TAU * j as f32 / segs as f32;
                let p1 = std::f32::consts::TAU * (j + 1) as f32 / segs as f32;
                let v = |t: f32, p: f32| [
                    cx + r * t.sin() * p.cos(),
                    cy + r * t.cos(),
                    cz + r * t.sin() * p.sin(),
                ];
                let a = v(t0, p0); let b = v(t0, p1); let c = v(t1, p1); let d = v(t1, p0);
                let na = [
                    (a[0] - cx) / r, (a[1] - cy) / r, (a[2] - cz) / r,
                ];
                self.quad(a, b, c, d, color, na);
            }
        }
    }

    /// Pyramid roof over a box footprint
    pub fn pyramid(&mut self, x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32, color: Rgb) {
        let apex = [(x0 + x1) * 0.5, y1, (z0 + z1) * 0.5];
        let a = [x0, y0, z0]; let b = [x1, y0, z0]; let c = [x1, y0, z1]; let d = [x0, y0, z1];
        self.push([a, apex, b], color, [0.0, 0.5, -0.7]);
        self.push([b, apex, c], color, [0.7, 0.5, 0.0]);
        self.push([c, apex, d], color, [0.0, 0.5, 0.7]);
        self.push([d, apex, a], color, [-0.7, 0.5, 0.0]);
    }
}

pub struct Camera {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    pub fov: f32,
}

impl Camera {
    pub fn orbit(target: [f32; 3], radius: f32, elev_deg: f32, azim_deg: f32) -> Camera {
        let e = elev_deg.to_radians();
        let a = azim_deg.to_radians();
        let eye = [
            target[0] + radius * e.cos() * a.sin(),
            target[1] + radius * e.sin(),
            target[2] + radius * e.cos() * a.cos(),
        ];
        Camera { eye, target, fov: 55.0_f32.to_radians() }
    }
}

/// Project a world point to screen space. Returns (x, y, camera-z); None if behind the near plane.
pub fn project(p: [f32; 3], cam: &Camera, w: usize, h: usize) -> Option<(f32, f32, f32)> {
    let fwd = norm(sub(cam.target, cam.eye));
    let right = norm(cross(fwd, [0.0, 1.0, 0.0]));
    let up = cross(right, fwd);
    let d = sub(p, cam.eye);
    let z = dot(d, fwd);
    if z < NEAR { return None; }
    let f = 1.0 / (cam.fov * 0.5).tan();
    let iz = f / z;
    let hh = h as f32 * 0.5;
    Some((w as f32 * 0.5 + dot(d, right) * iz * hh, hh - dot(d, up) * iz * hh, z))
}

struct CamV {
    right: [f32; 3],
    up: [f32; 3],
    fwd: [f32; 3],
    eye: [f32; 3],
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = (dot(a, a)).sqrt().max(1e-6);
    [a[0] / l, a[1] / l, a[2] / l]
}

const NEAR: f32 = 0.2;

/// Subtle glossy sheen for a surface with normal `n` at screen pixel (fx, fy).
/// Blinn half-vector between the key light and the eye ray; used sparingly
/// so printed surfaces get a faint lacquer-like highlight.
#[inline]
fn sheen(n: [f32; 3], fx: f32, fy: f32, cv: &CamV, f: f32, hw: f32, hh: f32, light: [f32; 3], strength: f32) -> f32 {
    let a = (fx - hw) / (hh * f);
    let b = (hh - fy) / (hh * f);
    // eye ray from camera through this pixel (not normalized yet)
    let d = [cv.fwd[0] + cv.right[0] * a + cv.up[0] * b,
             cv.fwd[1] + cv.right[1] * a + cv.up[1] * b,
             cv.fwd[2] + cv.right[2] * a + cv.up[2] * b];
    let dl = (dot(d, d)).sqrt().max(1e-6);
    // half vector between light direction and view-to-eye direction (-d)
    let h = [light[0] - d[0] / dl, light[1] - d[1] / dl, light[2] - d[2] / dl];
    let hl = (dot(h, h)).sqrt().max(1e-6);
    let s = dot(n, [h[0] / hl, h[1] / hl, h[2] / hl]).max(0.0);
    s.powf(18.0) * strength
}

pub fn render(fb: &mut [u32], zbuf: &mut [f32], cam: &Camera, scene: &Scene, texes: &[Texture], w: usize, h: usize) {
    // sky gradient
    for y in 0..h {
        let t = y as f32 / h as f32;
        let r = (18.0 + 40.0 * t) as u32;
        let g = (22.0 + 52.0 * t) as u32;
        let b = (48.0 + 80.0 * t) as u32;
        let c = (r << 16) | (g << 8) | b;
        for x in 0..w { fb[y * w + x] = c; }
    }
    for z in zbuf.iter_mut() { *z = f32::MAX; }

    let fwd = norm(sub(cam.target, cam.eye));
    let right = norm(cross(fwd, [0.0, 1.0, 0.0]));
    let up = cross(right, fwd);
    let cv = CamV { right, up, fwd, eye: cam.eye };

    let f = 1.0 / (cam.fov * 0.5).tan();
    let hw = w as f32 * 0.5;
    let hh = h as f32 * 0.5;

    let light = norm(LIGHT);

    for tri in &scene.tris {
        // to camera space
        let mut cs: [[f32; 4]; 3] = [[0.0; 4]; 3];
        let mut ok = true;
        for i in 0..3 {
            let d = sub(tri.v[i], cv.eye);
            let z = dot(d, cv.fwd);
            if z < NEAR { ok = false; break; }
            cs[i] = [dot(d, cv.right), dot(d, cv.up), z, 1.0];
        }
        if !ok { continue; }

        // project
        let mut sp: [(f32, f32, f32); 3] = [(0.0, 0.0, 0.0); 3];
        for i in 0..3 {
            let iz = f / cs[i][2];
            sp[i] = (hw + cs[i][0] * iz * hh, hh - cs[i][1] * iz * hh, cs[i][2]);
        }

        // screen-space bounding box
        let minx = sp[0].0.min(sp[1].0).min(sp[2].0).floor().max(0.0) as i32;
        let maxx = sp[0].0.max(sp[1].0).max(sp[2].0).ceil() as i32;
        let miny = sp[0].1.min(sp[1].1).min(sp[2].1).floor().max(0.0) as i32;
        let maxy = sp[0].1.max(sp[1].1).max(sp[2].1).ceil() as i32;
        if maxx < 0 || minx >= w as i32 || maxy < 0 || miny >= h as i32 { continue; }

        // facing cull via screen winding (cross product z)
        let e1x = sp[1].0 - sp[0].0; let e1y = sp[1].1 - sp[0].1;
        let e2x = sp[2].0 - sp[0].0; let e2y = sp[2].1 - sp[0].1;
        let area2 = e1x * e2y - e1y * e2x;
        if area2.abs() < 1e-6 { continue; }

        // lighting: warm key light + cool fill from the opposite side
        let fill = norm([0.55, 0.30, -0.60]);
        let lam = dot(tri.normal, light).max(0.0) * 0.75 + dot(tri.normal, fill).max(0.0) * 0.25;
        let shade = 0.46 + 0.54 * lam;
        // glossy surfaces (table top, board rim) get a faint sheen
        let sheen_s = if tri.normal[1] > 0.5 { 0.22 } else { 0.0 };
        // distance fog blending toward the horizon haze color
        let zavg = (cs[0][2] + cs[1][2] + cs[2][2]) / 3.0;
        let fog = ((zavg - 12.0) / 24.0).clamp(0.0, 0.55);
        let mix = |a: f32, b: f32| (a * (1.0 - fog) + b * fog) as u32;
        let br = mix(tri.color.0 as f32 * shade, 46.0).min(255);
        let bg = mix(tri.color.1 as f32 * shade, 56.0).min(255);
        let bb = mix(tri.color.2 as f32 * shade, 90.0).min(255);
        let col = (br << 16) | (bg << 8) | bb;

        let inv = 1.0 / area2;
        let x0 = minx.max(0); let x1 = maxx.min(w as i32 - 1);
        let y0 = miny.max(0); let y1 = maxy.min(h as i32 - 1);

        for py in y0..=y1 {
            let fy = py as f32 + 0.5;
            for px in x0..=x1 {
                let fx = px as f32 + 0.5;
                // barycentric edge functions; w0+w1+w2 == area2
                let w0 = (sp[2].0 - sp[1].0) * (fy - sp[1].1) - (sp[2].1 - sp[1].1) * (fx - sp[1].0);
                let w1 = (sp[0].0 - sp[2].0) * (fy - sp[2].1) - (sp[0].1 - sp[2].1) * (fx - sp[2].0);
                let w2 = (sp[1].0 - sp[0].0) * (fy - sp[0].1) - (sp[1].1 - sp[0].1) * (fx - sp[0].0);
                if area2 > 0.0 {
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 { continue; }
                } else if w0 > 0.0 || w1 > 0.0 || w2 > 0.0 { continue; }
                // perspective-correct depth
                let iw = (w0 / sp[0].2 + w1 / sp[1].2 + w2 / sp[2].2) * inv;
                let z = 1.0 / iw;
                let idx = py as usize * w + px as usize;
                if z < zbuf[idx] {
                    zbuf[idx] = z;
                    if sheen_s > 0.0 {
                        let s = sheen(tri.normal, fx, fy, &cv, f, hw, hh, light, sheen_s);
                        let (cr, cg, cb) = (col >> 16 & 0xff, col >> 8 & 0xff, col & 0xff);
                        let rr = ((cr as f32) + s * 220.0).min(255.0) as u32;
                        let gg = ((cg as f32) + s * 220.0).min(255.0) as u32;
                        let bb2 = ((cb as f32) + s * 230.0).min(255.0) as u32;
                        fb[idx] = (rr << 16) | (gg << 8) | bb2;
                    } else {
                        fb[idx] = col;
                    }
                }
            }
        }
    }

    // ---- textured triangles (board print) ----
    for tt in &scene.tex_tris {
        let tex = match texes.get(tt.tex) { Some(t) => t, None => continue };
        let mut cs: [[f32; 4]; 3] = [[0.0; 4]; 3];
        let mut ok = true;
        for i in 0..3 {
            let d = sub(tt.v[i], cv.eye);
            let z = dot(d, cv.fwd);
            if z < NEAR { ok = false; break; }
            cs[i] = [dot(d, cv.right), dot(d, cv.up), z, 1.0];
        }
        if !ok { continue; }
        let mut sp: [(f32, f32, f32); 3] = [(0.0, 0.0, 0.0); 3];
        for i in 0..3 {
            let iz = f / cs[i][2];
            sp[i] = (hw + cs[i][0] * iz * hh, hh - cs[i][1] * iz * hh, cs[i][2]);
        }
        let minx = sp[0].0.min(sp[1].0).min(sp[2].0).floor().max(0.0) as i32;
        let maxx = sp[0].0.max(sp[1].0).max(sp[2].0).ceil() as i32;
        let miny = sp[0].1.min(sp[1].1).min(sp[2].1).floor().max(0.0) as i32;
        let maxy = sp[0].1.max(sp[1].1).max(sp[2].1).ceil() as i32;
        if maxx < 0 || minx >= w as i32 || maxy < 0 || miny >= h as i32 { continue; }
        let e1x = sp[1].0 - sp[0].0; let e1y = sp[1].1 - sp[0].1;
        let e2x = sp[2].0 - sp[0].0; let e2y = sp[2].1 - sp[0].1;
        let area2 = e1x * e2y - e1y * e2x;
        if area2.abs() < 1e-6 { continue; }

        let fill = norm([0.55, 0.30, -0.60]);
        let lam = dot(tt.normal, light).max(0.0) * 0.75 + dot(tt.normal, fill).max(0.0) * 0.25;
        let shade = 0.46 + 0.54 * lam;
        let zavg = (cs[0][2] + cs[1][2] + cs[2][2]) / 3.0;
        let fog = ((zavg - 12.0) / 24.0).clamp(0.0, 0.55);
        let fr = 46.0 * fog; let fg = 56.0 * fog; let fbz = 90.0 * fog;

        // mip level from screen-space texel density
        let tw = tex.w as f32; let th = tex.h as f32;
        let du = ((tt.uv[0][0] - tt.uv[1][0]).abs()
            .max((tt.uv[1][0] - tt.uv[2][0]).abs())
            .max((tt.uv[2][0] - tt.uv[0][0]).abs())) * tw;
        let dv = ((tt.uv[0][1] - tt.uv[1][1]).abs()
            .max((tt.uv[1][1] - tt.uv[2][1]).abs())
            .max((tt.uv[2][1] - tt.uv[0][1]).abs())) * th;
        let span = (maxx - minx).max(maxy - miny) as f32;
        let lod = ((du.max(dv) / span.max(1.0)).max(1.0)).log2();

        // per-vertex perspective-correct uv helpers: uv/z and 1/z
        let iv: [[f32; 2]; 3] = [[tt.uv[0][0] / sp[0].2, tt.uv[0][1] / sp[0].2],
                                 [tt.uv[1][0] / sp[1].2, tt.uv[1][1] / sp[1].2],
                                 [tt.uv[2][0] / sp[2].2, tt.uv[2][1] / sp[2].2]];
        let iz: [f32; 3] = [1.0 / sp[0].2, 1.0 / sp[1].2, 1.0 / sp[2].2];
        let inv = 1.0 / area2;
        let x0 = minx.max(0); let x1 = maxx.min(w as i32 - 1);
        let y0 = miny.max(0); let y1 = maxy.min(h as i32 - 1);

        for py in y0..=y1 {
            let fy = py as f32 + 0.5;
            for px in x0..=x1 {
                let fx = px as f32 + 0.5;
                let w0 = (sp[2].0 - sp[1].0) * (fy - sp[1].1) - (sp[2].1 - sp[1].1) * (fx - sp[1].0);
                let w1 = (sp[0].0 - sp[2].0) * (fy - sp[2].1) - (sp[0].1 - sp[2].1) * (fx - sp[2].0);
                let w2 = (sp[1].0 - sp[0].0) * (fy - sp[0].1) - (sp[1].1 - sp[0].1) * (fx - sp[0].0);
                if area2 > 0.0 {
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 { continue; }
                } else if w0 > 0.0 || w1 > 0.0 || w2 > 0.0 { continue; }
                let iw = (w0 * iz[0] + w1 * iz[1] + w2 * iz[2]) * inv;
                if iw <= 0.0 { continue; }
                let z = 1.0 / iw;
                let idx = py as usize * w + px as usize;
                if z >= zbuf[idx] { continue; }
                let den = w0 * iz[0] + w1 * iz[1] + w2 * iz[2];
                let u = (w0 * iv[0][0] + w1 * iv[1][0] + w2 * iv[2][0]) / den;
                let v = (w0 * iv[0][1] + w1 * iv[1][1] + w2 * iv[2][1]) / den;
                let p = tex.sample(lod, u, v);
                let mut r = ((p >> 16 & 0xff) as f32 * shade * (1.0 - fog) + fr).min(255.0);
                let mut g = ((p >> 8 & 0xff) as f32 * shade * (1.0 - fog) + fg).min(255.0);
                let mut b = ((p & 0xff) as f32 * shade * (1.0 - fog) + fbz).min(255.0);
                if tt.normal[1] > 0.5 {
                    // lacquer-like sheen over the board print
                    let s = sheen(tt.normal, fx, fy, &cv, f, hw, hh, light, 0.09);
                    r = (r + s * 220.0).min(255.0);
                    g = (g + s * 220.0).min(255.0);
                    b = (b + s * 230.0).min(255.0);
                }
                zbuf[idx] = z;
                fb[idx] = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            }
        }
    }
}
