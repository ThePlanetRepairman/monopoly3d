// render.rs - tiny software 3D engine: camera, meshes, z-buffered rasterizer.

pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy)]
pub struct Tri {
    pub v: [[f32; 3]; 3],
    pub color: Rgb,
    pub normal: [f32; 3],
    /// emissive flag: 1.0 = drawn unlit at full colour (LED / neon / glow
    /// cores). The software rasterizer has no bloom pass, so glow is faked
    /// with unlit cores plus stepped falloff halos around them.
    pub em: f32,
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


    /// Bilinear sample WITHIN one mip level. The old nearest-in-mip sampling
    /// aliased badly: thin printed lines shimmered and broke up as the board
    /// moved ("lines are very distorted"). Four taps + two lerps per channel.
    #[inline]
    fn sample_mip_lin(&self, m: usize, u: f32, v: f32) -> u32 {
        let (mw, mh, d) = &self.mips[m];
        let mw = *mw;
        let mh = *mh;
        let fw = u * mw as f32 - 0.5;
        let fh = v * mh as f32 - 0.5;
        let x0 = fw.floor() as isize;
        let y0 = fh.floor() as isize;
        let tx = (fw - x0 as f32) * 256.0;
        let ty = (fh - y0 as f32) * 256.0;
        let cx0 = (x0.clamp(0, mw as isize - 1)) as usize;
        let cx1 = ((x0 + 1).clamp(0, mw as isize - 1)) as usize;
        let cy0 = (y0.clamp(0, mh as isize - 1)) as usize;
        let cy1 = ((y0 + 1).clamp(0, mh as isize - 1)) as usize;
        let p00 = d[cy0 * mw + cx0];
        let p10 = d[cy0 * mw + cx1];
        let p01 = d[cy1 * mw + cx0];
        let p11 = d[cy1 * mw + cx1];
        let lerp = |a: u32, b: u32, t: f32| -> u32 {
            let d = ((b as i32 - a as i32) as f32 * t) as i32;
            (a as i32 + d) as u32
        };
        let ti = tx as f32 / 256.0;
        let tj = ty as f32 / 256.0;
        let r = lerp(lerp(p00 >> 16 & 0xff, p10 >> 16 & 0xff, ti),
                     lerp(p01 >> 16 & 0xff, p11 >> 16 & 0xff, ti), tj);
        let g = lerp(lerp(p00 >> 8 & 0xff, p10 >> 8 & 0xff, ti),
                     lerp(p01 >> 8 & 0xff, p11 >> 8 & 0xff, ti), tj);
        let b = lerp(lerp(p00 & 0xff, p10 & 0xff, ti),
                     lerp(p01 & 0xff, p11 & 0xff, ti), tj);
        (r << 16) | (g << 8) | b
    }

    /// Trilinear sample: bilinear within each of the two surrounding mip
    /// levels, then blend. Nearest-mip sampling made the board print visibly
    /// soft (one mip step = 2x less detail); blending keeps small printed
    /// text readable while rotating.
    fn sample(&self, lod: f32, u: f32, v: f32) -> u32 {
        let l = lod.max(0.0);
        let m0 = (l.floor() as usize).min(self.mips.len() - 1);
        let m1 = (m0 + 1).min(self.mips.len() - 1);
        let t = l - l.floor();
        if t < 0.02 || m0 == m1 {
            return self.sample_mip_lin(m0, u, v);
        }
        let a = self.sample_mip_lin(m0, u, v);
        let b = self.sample_mip_lin(m1, u, v);
        let ti = (t * 256.0) as i32;
        let lr = |x: u32, y: u32| {
            let d = ((y as i32 - x as i32) * ti) >> 8;
            (x as i32 + d) as u32
        };
        let r = lr(a >> 16 & 0xff, b >> 16 & 0xff);
        let g = lr(a >> 8 & 0xff, b >> 8 & 0xff);
        let bl = lr(a & 0xff, b & 0xff);
        (r << 16) | (g << 8) | bl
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
        self.tris.push(Tri { v, color, normal, em: 0.0 });
    }

    /// Unlit (emissive) quad: the rasterizer skips lighting and sheen for it,
    /// so it reads as a light source rather than a shaded surface.
    pub fn quad_em(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3],
                   color: Rgb, normal: [f32; 3]) {
        self.tris.push(Tri { v: [a, b, c], color, normal, em: 1.0 });
        self.tris.push(Tri { v: [a, c, d], color, normal, em: 1.0 });
    }

    pub fn quad(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], color: Rgb, normal: [f32; 3]) {
        self.push([a, b, c], color, normal);
        self.push([a, c, d], color, normal);
    }

    /// Axis-aligned box from (x0,z0) to (x1,z1), y from y0 to y1.
    pub fn box_(&mut self, x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32, color: Rgb, shade_sides: bool) {
        let (r, g, b) = color;
        let top = (r, g, b);
        let side = if shade_sides { ((r as u16 * 3 / 4) as u8, (g as u16 * 3 / 4) as u8, (b as u16 * 3 / 4) as u8) } else { color };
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

    /// Flat rounded rectangle (stadium / rounded-corner) lying on the XZ plane
    /// at height `y`, facing up. `r` is the corner radius; it is clamped to
    /// half the shortest side, so `r >= min(w,h)/2` yields a full stadium
    /// (capsule). Used for the neon rim segments so they read as soft glowing
    /// tubes instead of sharp rectangles. Convex fan from the centre, so the
    /// outline must be walked in perimeter order.
    /// Stadium outline (perimeter points + centre) shared by the rounded
    /// rect / tube builders. `r` is clamped to half the shortest side, so
    /// `r >= min(w,h)/2` yields a full stadium (capsule).
    fn stadium(x0: f32, z0: f32, x1: f32, z1: f32, r: f32) -> Option<(Vec<[f32; 2]>, f32, f32)> {
        let w = x1 - x0;
        let h = z1 - z0;
        if w <= 0.0 || h <= 0.0 { return None; }
        let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let cx = (x0 + x1) * 0.5;
        let cz = (z0 + z1) * 0.5;
        const SEG: usize = 5;
        let hp = std::f32::consts::FRAC_PI_2;
        let mut pts: Vec<[f32; 2]> = Vec::with_capacity(4 * (SEG + 1));
        // Four corner arcs walked in perimeter order: TR, BR, BL, TL.
        let corners: [(f32, f32, f32, f32); 4] = [
            (x1 - r, z0 + r, -hp, 0.0),
            (x1 - r, z1 - r, 0.0, hp),
            (x0 + r, z1 - r, hp, std::f32::consts::PI),
            (x0 + r, z0 + r, std::f32::consts::PI, 1.5 * hp),
        ];
        for (ccx, ccz, a0, a1) in corners {
            for s in 0..=SEG {
                let a = a0 + (a1 - a0) * s as f32 / SEG as f32;
                pts.push([ccx + r * a.cos(), ccz + r * a.sin()]);
            }
        }
        Some((pts, cx, cz))
    }

    /// Flat rounded rectangle (stadium / rounded-corner) lying on the XZ plane
    /// at height `y`, facing up. Used for the neon rim segments so they read
    /// as soft glowing tubes instead of sharp rectangles.
    pub fn rounded_rect(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y: f32, r: f32, color: Rgb) {
        self.rect_impl(x0, z0, x1, z1, y, r, color, false);
    }

    /// Emissive variant of `rounded_rect`: drawn unlit at full colour.
    pub fn rounded_rect_em(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y: f32, r: f32, color: Rgb) {
        self.rect_impl(x0, z0, x1, z1, y, r, color, true);
    }

    fn rect_impl(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y: f32, r: f32, color: Rgb, em: bool) {
        let (pts, cx, cz) = match Self::stadium(x0, z0, x1, z1, r) { Some(v) => v, None => return };
        let emf = if em { 1.0 } else { 0.0 };
        let n = pts.len();
        // convex fan from the centre, so the outline must be in perimeter order
        for k in 0..n {
            let p0 = pts[k];
            let p1 = pts[(k + 1) % n];
            self.tris.push(Tri {
                v: [[cx, y, cz], [p0[0], y, p0[1]], [p1[0], y, p1[1]]],
                color, normal: [0.0, 1.0, 0.0], em: emf,
            });
        }
    }

    /// Raised rounded tube (stadium prism): a flat stadium top at `y1` with
    /// vertical sides down to `y0`. Reads as a physical neon tube sitting on
    /// the board; the shaded sides give a bright white top definition even on
    /// a light surface. `r` is the top corner radius (clamped to half the short
    /// side, so a full stadium/capsule).
    pub fn rounded_tube(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y0: f32, y1: f32, r: f32, color: Rgb) {
        self.tube_impl(x0, z0, x1, z1, y0, y1, r, color, false);
    }

    /// Emissive variant of `rounded_tube`: drawn unlit at full colour.
    pub fn rounded_tube_em(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y0: f32, y1: f32, r: f32, color: Rgb) {
        self.tube_impl(x0, z0, x1, z1, y0, y1, r, color, true);
    }

    fn tube_impl(&mut self, x0: f32, z0: f32, x1: f32, z1: f32, y0: f32, y1: f32, r: f32, color: Rgb, em: bool) {
        if y1 <= y0 { return; }
        let (pts, cx, cz) = match Self::stadium(x0, z0, x1, z1, r) { Some(v) => v, None => return };
        let emf = if em { 1.0 } else { 0.0 };
        let n = pts.len();
        // top cap (fan) at y1, facing up
        for k in 0..n {
            let p0 = pts[k];
            let p1 = pts[(k + 1) % n];
            self.tris.push(Tri {
                v: [[cx, y1, cz], [p0[0], y1, p0[1]], [p1[0], y1, p1[1]]],
                color, normal: [0.0, 1.0, 0.0], em: emf,
            });
        }
        // sides: vertical quads from y0 to y1 with outward horizontal normals
        for k in 0..n {
            let p0 = pts[k];
            let p1 = pts[(k + 1) % n];
            let dx = p1[0] - p0[0];
            let dz = p1[1] - p0[1];
            let mx = (p0[0] + p1[0]) * 0.5 - cx;
            let mz = (p0[1] + p1[1]) * 0.5 - cz;
            let (mut nx, mut nz) = (-dz, dx);
            if nx * mx + nz * mz < 0.0 { nx = -nx; nz = -nz; }
            let len = (nx * nx + nz * nz).sqrt();
            if len < 1e-9 { continue; }
            nx /= len; nz /= len;
            let nrm = [nx, 0.0, nz];
            self.tris.push(Tri { v: [[p0[0], y0, p0[1]], [p1[0], y0, p1[1]], [p1[0], y1, p1[1]]], color, normal: nrm, em: emf });
            self.tris.push(Tri { v: [[p0[0], y0, p0[1]], [p1[0], y1, p1[1]], [p0[0], y1, p0[1]]], color, normal: nrm, em: emf });
        }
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
    Some((w as f32 * 0.5 - VIEW_SHIFT_X + dot(d, right) * iz * hh,
         hh - dot(d, up) * iz * hh, z))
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

/// The right-hand UI panel covers the last ~340 px. The 3D view is panned
/// left so the board's centre lands in the centre of the *visible* scene
/// (screen centre 640 vs visible-band centre ~470 at the 1280-wide canvas).
/// Applied at every projection site - rasterizer and project() - so board,
/// labels and sheen stay aligned. The sky (stars/clouds) is unaffected.
pub const VIEW_SHIFT_X: f32 = 170.0;

/// Seconds since first use - the sky clock (cloud drift, star twinkle).
///
/// Native targets read a std `Instant`. wasm32-unknown-unknown has NO std
/// clock: `Instant::now()` panics with "time not implemented on this
/// platform". That trap killed the browser client's tick loop on the very
/// first frame the night sky landed in it (v0.8.7) - status said "ready"
/// but nothing was ever drawn: a black canvas. On wasm we use the wall-clock
/// milliseconds the shell feeds in via `feed_wall_ms` (counting from page
/// load); the MONO_T dev-shot hook is native-only.
fn sky_time() -> f32 {
    #[cfg(target_arch = "wasm32")]
    {
        crate::wall_ms() as f32 / 1000.0
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // dev-shot hook: MONO_T shifts the sky clock so cloud drift can be
        // compared between two runs without waiting real minutes
        static OFFSET: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let off = *OFFSET.get_or_init(|| {
            std::env::var("MONO_T").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0)
        });
        thread_local! {
            static T0: std::time::Instant = std::time::Instant::now();
        }
        T0.with(|t0| t0.elapsed().as_secs_f32() + off)
    }
}

/// Drifting moonlit clouds: four clusters of soft elliptical puffs sliding
/// left-to-right across the sky, silver-lit on their top edge fading into
/// blue-grey underneath. Purely decorative, drawn right after the background
/// blit; the table and board overdraw them. Positions wrap with margin so
/// puffs slide in and out smoothly.
const CLOUDS: [(f32, f32, f32, [(f32, f32, f32); 4]); 4] = [
    (100.0, 90.0, 6.5,
     [(0.0, 0.0, 95.0), (70.0, 14.0, 70.0), (-72.0, 18.0, 62.0), (24.0, -26.0, 58.0)]),
    (520.0, 46.0, 4.0,
     [(0.0, 0.0, 78.0), (58.0, 10.0, 56.0), (-56.0, 12.0, 50.0), (10.0, -20.0, 44.0)]),
    (900.0, 130.0, 8.0,
     [(0.0, 0.0, 88.0), (66.0, 12.0, 62.0), (-64.0, 16.0, 58.0), (30.0, -22.0, 50.0)]),
    (1180.0, 70.0, 5.2,
     [(0.0, 0.0, 70.0), (52.0, 8.0, 50.0), (-50.0, 12.0, 46.0), (16.0, -18.0, 40.0)]),
];

fn draw_clouds(fb: &mut [u32], w: usize, h: usize, t: f32) {
    let span = w as f32 + 600.0;
    for &(x0, y, speed, ref blobs) in &CLOUDS {
        let cx0 = (x0 + t * speed) % span - 300.0;
        for &(bx, by, br) in blobs {
            let cx = cx0 + bx;
            let cy = y + by;
            let r = br.max(1.0);
            let x0i = ((cx - r).floor().max(0.0)) as i32;
            let x1i = ((cx + r).ceil().min(w as f32)) as i32;
            let y0i = ((cy - r).floor().max(0.0)) as i32;
            let y1i = ((cy + r).ceil().min(h as f32)) as i32;
            if x1i <= x0i || y1i <= y0i { continue; }
            for py in y0i..y1i {
                let ny = (py as f32 + 0.5 - cy) / r;
                // moonlit factor: bright at the puff's top edge, dim below
                let moon = (0.5 - ny * 0.55).clamp(0.0, 1.0);
                let cr = 34.0 + moon * 116.0;
                let cg = 40.0 + moon * 128.0;
                let cb = 62.0 + moon * 136.0;
                for px in x0i..x1i {
                    let nx = (px as f32 + 0.5 - cx) / r;
                    let d2 = nx * nx + ny * ny;
                    if d2 >= 1.0 { continue; }
                    let fall = 1.0 - d2;
                    let a = fall * fall * 0.42;
                    let i = (py as usize) * w + px as usize;
                    let p = fb[i];
                    let pr = ((p >> 16) & 255) as f32;
                    let pg = ((p >> 8) & 255) as f32;
                    let pb = (p & 255) as f32;
                    fb[i] = (((pr + (cr - pr) * a) as u32) << 16)
                        | (((pg + (cg - pg) * a) as u32) << 8)
                        | ((pb + (cb - pb) * a) as u32);
                }
            }
        }
    }
}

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
    // s^18 by repeated squaring: powf() per pixel dominated the frame time
    // in this software rasterizer (85 ms/frame at 1280x800 before this).
    let s2 = s * s;
    let s4 = s2 * s2;
    let s8 = s4 * s4;
    (s8 * s8 * s2) * strength
}

thread_local! {
    static BG: std::cell::RefCell<(usize, usize, Vec<u32>)> =
        std::cell::RefCell::new((0, 0, Vec::new()));
}

/// Backdrop behind the 3D scene: a deep indigo vertical gradient with a soft
/// spotlight glow above the board and a gentle corner vignette. Cached per
/// (w, h) - the per-pixel math runs once per resize, the blit is a memcpy.
fn background(w: usize, h: usize) -> &'static [u32] {
    BG.with(|c| {
        let mut b = c.borrow_mut();
        if b.0 != w || b.1 != h || b.2.len() != w * h {
            let wf = w as f32;
            let hf = h as f32;
            // glow centre: above and slightly behind the board
            let gx = wf * 0.5 - VIEW_SHIFT_X;
            let gy = hf * 0.30;
            let grx = wf * 0.62;
            let gry = hf * 0.62;
            let mut v = vec![0u32; w * h];
            for y in 0..h {
                let ty = y as f32 / hf;
                // vertical gradient: near-black indigo at the top to a
                // slightly lighter slate at the table line
                let base_r = 9.0 + 26.0 * ty;
                let base_g = 11.0 + 32.0 * ty;
                let base_b = 30.0 + 52.0 * ty;
                for x in 0..w {
                    // soft elliptical spotlight glow (additive, warm-cool)
                    let dx = (x as f32 - gx) / grx;
                    let dy = (y as f32 - gy) / gry;
                    let d2 = dx * dx + dy * dy;
                    let glow = (1.0 - d2).max(0.0);
                    let glow = glow * glow * 30.0;
                    // corner vignette: darken towards the screen corners
                    let cx = (x as f32 / wf - 0.5) * 2.0;
                    let cy = (y as f32 / hf - 0.5) * 2.0;
                    let vig = 1.0 - 0.28 * ((cx * cx + cy * cy) * 0.5).powf(1.6).min(1.0);
                    let r = ((base_r + glow * 1.05) * vig).min(255.0) as u32;
                    let g = ((base_g + glow * 1.0) * vig).min(255.0) as u32;
                    let bl = ((base_b + glow * 0.85) * vig).min(255.0) as u32;
                    v[y * w + x] = (r << 16) | (g << 8) | bl;
                }
            }
            // sprinkled stars: deterministic scatter over the upper sky,
            // a few brighter ones with a tiny cross glint. Baked once with
            // the gradient (resize-only cost); the blit stays a memcpy.
            let mut hs: u64 = 0x9E3779B97F4A7C15;
            let mut next = || {
                hs ^= hs << 13; hs ^= hs >> 7; hs ^= hs << 17;
                hs
            };
            for i in 0..170 {
                let sx = (next() % (w as u64)) as usize;
                let sy = (next() % (hf * 0.55) as u64) as usize;
                let bright = 70 + (next() % 170) as u32;
                v[sy * w + sx] = (bright << 16) | (bright << 8) | bright;
                if i % 14 == 0 && bright > 150 {
                    for &(ox, oy) in &[(1, 0), (2, 0), (0, 1), (0, 2), (0, -1), (0, -2)] {
                        let gx2 = sx as i64 + ox;
                        let gy2 = sy as i64 + oy;
                        if gx2 >= 0 && gx2 < w as i64 && gy2 >= 0 && gy2 < h as i64 {
                            let dim = bright / 2;
                            v[gy2 as usize * w + gx2 as usize] =
                                (dim << 16) | (dim << 8) | dim;
                        }
                    }
                }
            }
            *b = (w, h, v);
        }
        // The cache never removes entries (same pattern as scene.rs board
        // textures): hand out a long-lived ref into the thread-local vec.
        // W/H are compile-time constants, so the rebuild branch never fires
        // after the first frame and the ref stays valid for the thread.
        let v: &'static Vec<u32> = unsafe { &*(std::ptr::addr_of!(b.2) as *const Vec<u32>) };
        &v[..]
    })
}

pub fn render(fb: &mut [u32], zbuf: &mut [f32], cam: &Camera, scene: &Scene, texes: &[Texture], w: usize, h: usize) {
    // backdrop: cached gradient + spotlight glow + vignette (rebuilt only on resize)
    fb.copy_from_slice(background(w, h));
    draw_clouds(fb, w, h, sky_time());
    for z in zbuf.iter_mut() { *z = f32::MAX; }

    let fwd = norm(sub(cam.target, cam.eye));
    let right = norm(cross(fwd, [0.0, 1.0, 0.0]));
    let up = cross(right, fwd);
    let cv = CamV { right, up, fwd, eye: cam.eye };

    let f = 1.0 / (cam.fov * 0.5).tan();
    let hw = w as f32 * 0.5 - VIEW_SHIFT_X;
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
        // emissive tris (em > 0) are light sources: no key/fill shading,
        // no sheen - they keep their colour at full brightness
        let shade = if tri.em > 0.0 { 1.0 } else { 0.46 + 0.54 * lam };
        // glossy surfaces (table top, board rim) get a faint sheen
        let sheen_s = if tri.em > 0.0 || tri.normal[1] <= 0.5 { 0.0 } else { 0.22 };
        // no distance fog: the old haze washed the far half of the board
        // toward navy and made it look like a dirty window over the print
        let col = ((tri.color.0 as f32 * shade).min(255.0) as u32) << 16
            | ((tri.color.1 as f32 * shade).min(255.0) as u32) << 8
            | ((tri.color.2 as f32 * shade).min(255.0) as u32);

        let inv = 1.0 / area2;
        let x0 = minx.max(0); let x1 = maxx.min(w as i32 - 1);
        let y0 = miny.max(0); let y1 = maxy.min(h as i32 - 1);

        // Edge-function coefficients hoisted out of the pixel loop. Within a
        // row w_k decreases by exactly e_ky per pixel step, so the inner loop
        // is three adds instead of six muls + three subs per edge.
        let (e0x, e0y, q0x, q0y) = (sp[2].0 - sp[1].0, sp[2].1 - sp[1].1, sp[1].0, sp[1].1);
        let (e1x, e1y, q1x, q1y) = (sp[0].0 - sp[2].0, sp[0].1 - sp[2].1, sp[2].0, sp[2].1);
        let (e2x, e2y, q2x, q2y) = (sp[1].0 - sp[0].0, sp[1].1 - sp[0].1, sp[0].0, sp[0].1);
        let iz0 = 1.0 / sp[0].2; let iz1 = 1.0 / sp[1].2; let iz2 = 1.0 / sp[2].2;

        for py in y0..=y1 {
            let fy = py as f32 + 0.5;
            let dy0 = fy - q0y; let dy1 = fy - q1y; let dy2 = fy - q2y;
            let dx = x0 as f32 + 0.5;
            let mut w0 = e0x * dy0 - e0y * (dx - q0x);
            let mut w1 = e1x * dy1 - e1y * (dx - q1x);
            let mut w2 = e2x * dy2 - e2y * (dx - q2x);
            let mut fx = dx;
            let row = py as usize * w;
            for px in x0..=x1 {
                if area2 > 0.0 {
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 { w0 -= e0y; w1 -= e1y; w2 -= e2y; fx += 1.0; continue; }
                } else if w0 > 0.0 || w1 > 0.0 || w2 > 0.0 { w0 -= e0y; w1 -= e1y; w2 -= e2y; fx += 1.0; continue; }
                // perspective-correct depth
                let iw = (w0 * iz0 + w1 * iz1 + w2 * iz2) * inv;
                let z = 1.0 / iw;
                let idx = row + px as usize;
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
                w0 -= e0y; w1 -= e1y; w2 -= e2y; fx += 1.0;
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
        // (fog removed - see the solid pass above)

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

        // Same hoisted/incremental edge functions as the solid pass.
        let (e0x, e0y, q0x, q0y) = (sp[2].0 - sp[1].0, sp[2].1 - sp[1].1, sp[1].0, sp[1].1);
        let (e1x, e1y, q1x, q1y) = (sp[0].0 - sp[2].0, sp[0].1 - sp[2].1, sp[2].0, sp[2].1);
        let (e2x, e2y, q2x, q2y) = (sp[1].0 - sp[0].0, sp[1].1 - sp[0].1, sp[0].0, sp[0].1);
        let sheen_t = tt.normal[1] > 0.5;

        for py in y0..=y1 {
            let fy = py as f32 + 0.5;
            let dy0 = fy - q0y; let dy1 = fy - q1y; let dy2 = fy - q2y;
            let dx = x0 as f32 + 0.5;
            let mut w0 = e0x * dy0 - e0y * (dx - q0x);
            let mut w1 = e1x * dy1 - e1y * (dx - q1x);
            let mut w2 = e2x * dy2 - e2y * (dx - q2x);
            let mut fx = dx;
            let row = py as usize * w;
            for px in x0..=x1 {
                if area2 > 0.0 {
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 { w0 -= e0y; w1 -= e1y; w2 -= e2y; fx += 1.0; continue; }
                } else if w0 > 0.0 || w1 > 0.0 || w2 > 0.0 { w0 -= e0y; w1 -= e1y; w2 -= e2y; fx += 1.0; continue; }
                let den = w0 * iz[0] + w1 * iz[1] + w2 * iz[2];
                // NOTE: the validity test is iw = den/area2, NOT den itself -
                // back-facing (negative-winding) triangles have den < 0 AND
                // area2 < 0, so iw > 0 and they are perfectly visible. Testing
                // den <= 0 here blanked the whole board print.
                let iw = den * inv;
                if iw <= 0.0 { w0 -= e0y; w1 -= e1y; w2 -= e2y; fx += 1.0; continue; }
                let z = 1.0 / iw;
                let idx = row + px as usize;
                if z < zbuf[idx] {
                    let rden = 1.0 / den;
                    let u = (w0 * iv[0][0] + w1 * iv[1][0] + w2 * iv[2][0]) * rden;
                    let v = (w0 * iv[0][1] + w1 * iv[1][1] + w2 * iv[2][1]) * rden;
                    let p = tex.sample(lod, u, v);
                    let mut r = ((p >> 16 & 0xff) as f32 * shade).min(255.0);
                    let mut g = ((p >> 8 & 0xff) as f32 * shade).min(255.0);
                    let mut b = ((p & 0xff) as f32 * shade).min(255.0);
                    if sheen_t {
                        // lacquer-like sheen over the board print
                        let s = sheen(tt.normal, fx, fy, &cv, f, hw, hh, light, 0.09);
                        r = (r + s * 220.0).min(255.0);
                        g = (g + s * 220.0).min(255.0);
                        b = (b + s * 230.0).min(255.0);
                    }
                    zbuf[idx] = z;
                    fb[idx] = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
                }
                w0 -= e0y; w1 -= e1y; w2 -= e2y; fx += 1.0;
            }
        }
    }
}

/// Cheap edge-aware anti-alias pass. A pixel is blended with the average of
/// its four neighbours only where local contrast is high (geometry
/// silhouettes against a different surface), so flat areas and printed text
/// stay crisp while stair-step edges soften. Runs between the 3D render and
/// the UI overlay, so UI text is never touched.
pub fn post_aa(fb: &mut [u32], w: usize, h: usize) {
    use std::cell::RefCell;
    thread_local! {
        static SNAP: RefCell<Vec<u32>> = RefCell::new(Vec::new());
    }
    SNAP.with(|s| {
        let mut snap = s.borrow_mut();
        if snap.len() != fb.len() {
            snap.resize(fb.len(), 0);
        }
        snap.copy_from_slice(fb);
        const TH: u32 = 60; // mean channel difference that counts as an edge
        const BLEND: f32 = 0.5;
        for y in 1..h - 1 {
            let row = y * w;
            for x in 1..w - 1 {
                let i = row + x;
                let c = snap[i];
                let cr = (c >> 16) & 255;
                let cg = (c >> 8) & 255;
                let cb = c & 255;
                let mut dmax = 0u32;
                let mut sr = 0u32;
                let mut sg = 0u32;
                let mut sb = 0u32;
                for &j in &[i + 1, i - 1, i + w, i - w] {
                    let n = snap[j];
                    let nr = (n >> 16) & 255;
                    let ng = (n >> 8) & 255;
                    let nb = n & 255;
                    let d = (cr.abs_diff(nr) + cg.abs_diff(ng) + cb.abs_diff(nb)) / 3;
                    if d > dmax {
                        dmax = d;
                    }
                    sr += nr;
                    sg += ng;
                    sb += nb;
                }
                if dmax > TH {
                    let ar = sr / 4;
                    let ag = sg / 4;
                    let ab = sb / 4;
                    let mc = |a: u32, b: u32| (a as f32 + (b as f32 - a as f32) * BLEND) as u32;
                    fb[i] = (mc(cr, ar) << 16) | (mc(cg, ag) << 8) | mc(cb, ab);
                }
            }
        }
    });
}
