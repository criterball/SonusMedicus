//! Software renderer for egui: draws egui's triangle meshes into a pixel buffer on the CPU.
//! Used when neither Direct3D 12 nor OpenGL 2+ is available (ReactOS, Windows 7 without a graphics driver, …).
//!
//! egui hands over triangles whose vertices carry a position (points), a texture coordinate and a premultiplied
//! sRGB colour; the texture (font atlas, icons) is premultiplied too. Output pixel = vertex colour × texture sample,
//! blended "premultiplied over" the canvas in gamma space, the same maths egui's GPU back-ends use.
//! Our own code, shared with our other tools.

use eframe::egui::epaint::{ClippedPrimitive, ImageData, Primitive, textures::TextureFilter, textures::TexturesDelta};
use eframe::egui::{self, Color32, TextureId};
use std::collections::HashMap;

/// Pixels as 0x00RRGGBB (little-endian bytes B, G, R, 0: what a 32-bit Windows DIB expects).
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

#[allow(dead_code)]
impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![0; w * h] }
    }
    pub fn resize(&mut self, w: usize, h: usize) {
        if self.w != w || self.h != h {
            self.w = w;
            self.h = h;
            self.px = vec![0; w * h];
        }
    }
    pub fn clear(&mut self, c: Color32) {
        let v = (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32;
        self.px.fill(v);
    }
    #[cfg(test)]
    pub fn get(&self, x: usize, y: usize) -> [u8; 3] {
        let v = self.px[y * self.w + x];
        [(v >> 16) as u8, (v >> 8) as u8, v as u8]
    }
}

struct Tex {
    w: usize,
    h: usize,
    /// Premultiplied RGBA.
    px: Vec<[u8; 4]>,
    linear: bool,
}

#[derive(Default)]
pub struct Textures {
    map: HashMap<TextureId, Tex>,
}

impl Textures {
    /// Apply new / changed textures (call before painting).
    pub fn set(&mut self, delta: &TexturesDelta) {
        for (id, d) in &delta.set {
            let ImageData::Color(img) = &d.image;
            let (w, h) = (img.size[0], img.size[1]);
            let src: Vec<[u8; 4]> = img.pixels.iter().map(|c| c.to_array()).collect();
            let linear = d.options.magnification == TextureFilter::Linear;
            match d.pos {
                None => {
                    self.map.insert(*id, Tex { w, h, px: src, linear });
                }
                Some([x0, y0]) => {
                    if let Some(t) = self.map.get_mut(id) {
                        for y in 0..h {
                            for x in 0..w {
                                let (tx, ty) = (x0 + x, y0 + y);
                                if tx < t.w && ty < t.h {
                                    t.px[ty * t.w + tx] = src[y * w + x];
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    /// Free textures egui no longer needs (call after painting).
    pub fn free(&mut self, delta: &TexturesDelta) {
        for id in &delta.free {
            self.map.remove(id);
        }
    }
}

#[inline]
fn mul8(a: u32, b: u32) -> u32 {
    // a*b/255 rounded
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

#[inline]
fn blend(dst: &mut u32, s: [u32; 4]) {
    let a = s[3];
    if a == 0 && s[0] == 0 && s[1] == 0 && s[2] == 0 {
        return;
    }
    if a == 255 {
        *dst = s[0] << 16 | s[1] << 8 | s[2];
        return;
    }
    let inv = 255 - a;
    let d = *dst;
    let r = (s[0] + mul8((d >> 16) & 255, inv)).min(255);
    let g = (s[1] + mul8((d >> 8) & 255, inv)).min(255);
    let b = (s[2] + mul8(d & 255, inv)).min(255);
    *dst = r << 16 | g << 8 | b;
}

impl Tex {
    #[inline]
    fn nearest(&self, u: f32, v: f32) -> [u32; 4] {
        let x = ((u * self.w as f32) as isize).clamp(0, self.w as isize - 1) as usize;
        let y = ((v * self.h as f32) as isize).clamp(0, self.h as isize - 1) as usize;
        let p = self.px[y * self.w + x];
        [p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32]
    }
    #[inline]
    fn sample(&self, u: f32, v: f32) -> [u32; 4] {
        if !self.linear {
            return self.nearest(u, v);
        }
        let fx = u * self.w as f32 - 0.5;
        let fy = v * self.h as f32 - 0.5;
        let x0 = fx.floor();
        let y0 = fy.floor();
        let (ax, ay) = (fx - x0, fy - y0);
        let cl = |v: f32, n: usize| (v as isize).clamp(0, n as isize - 1) as usize;
        let (xa, xb) = (cl(x0, self.w), cl(x0 + 1.0, self.w));
        let (ya, yb) = (cl(y0, self.h), cl(y0 + 1.0, self.h));
        let p = |x: usize, y: usize| self.px[y * self.w + x];
        let (p00, p10, p01, p11) = (p(xa, ya), p(xb, ya), p(xa, yb), p(xb, yb));
        let mut out = [0u32; 4];
        for c in 0..4 {
            let top = p00[c] as f32 * (1.0 - ax) + p10[c] as f32 * ax;
            let bot = p01[c] as f32 * (1.0 - ax) + p11[c] as f32 * ax;
            out[c] = (top * (1.0 - ay) + bot * ay + 0.5) as u32;
        }
        out
    }
}

#[inline]
fn modulate(c: [u32; 4], t: [u32; 4]) -> [u32; 4] {
    [mul8(c[0], t[0]), mul8(c[1], t[1]), mul8(c[2], t[2]), mul8(c[3], t[3])]
}

/// Draw all primitives (meshes; paint callbacks are not used by FileFerry and are skipped).
pub fn paint(canvas: &mut Canvas, tex: &Textures, prims: &[ClippedPrimitive], ppp: f32) {
    for p in prims {
        let Primitive::Mesh(mesh) = &p.primitive else { continue };
        let Some(t) = tex.map.get(&mesh.texture_id) else { continue };
        // Scissor like the GPU back-ends: clip rect in pixels, rounded.
        let cx0 = ((p.clip_rect.min.x * ppp).round().max(0.0) as usize).min(canvas.w);
        let cy0 = ((p.clip_rect.min.y * ppp).round().max(0.0) as usize).min(canvas.h);
        let cx1 = ((p.clip_rect.max.x * ppp).round().max(0.0) as usize).min(canvas.w);
        let cy1 = ((p.clip_rect.max.y * ppp).round().max(0.0) as usize).min(canvas.h);
        if cx0 >= cx1 || cy0 >= cy1 {
            continue;
        }
        for tri in mesh.indices.chunks_exact(3) {
            let v = [&mesh.vertices[tri[0] as usize], &mesh.vertices[tri[1] as usize], &mesh.vertices[tri[2] as usize]];
            triangle(canvas, t, v, ppp, (cx0, cy0, cx1, cy1));
        }
    }
}

fn triangle(canvas: &mut Canvas, t: &Tex, v: [&egui::epaint::Vertex; 3], ppp: f32, clip: (usize, usize, usize, usize)) {
    let p: [(f32, f32); 3] = [
        (v[0].pos.x * ppp, v[0].pos.y * ppp),
        (v[1].pos.x * ppp, v[1].pos.y * ppp),
        (v[2].pos.x * ppp, v[2].pos.y * ppp),
    ];
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
    if area.abs() < 1e-6 {
        return;
    }
    // Make the winding positive so "inside" = all edge values >= 0.
    let (p, v) = if area < 0.0 { ([p[0], p[2], p[1]], [v[0], v[2], v[1]]) } else { (p, v) };

    // Corners on a 1/256 pixel grid and whole-number edge tests: neighbouring triangles share an edge exactly, so
    // there are no gaps (thin dark lines) and no pixel is drawn twice.
    let q = p.map(|(x, y)| ((x.clamp(-1e6, 1e6) * 256.0).round() as i64, (y.clamp(-1e6, 1e6) * 256.0).round() as i64));
    let (ys, ye) = (q.iter().map(|q| q.1).min().unwrap_or(0), q.iter().map(|q| q.1).max().unwrap_or(0));
    let miny = (ys.div_euclid(256)).clamp(clip.1 as i64, clip.3 as i64) as usize;
    let maxy = (ye.div_euclid(256) + 1).clamp(clip.1 as i64, clip.3 as i64) as usize;
    // Edge i is opposite corner i. E(x,y) = a*x + b*y + c, 0 or more = inside. Top-left rule: a shared edge belongs
    // to exactly one of its triangles.
    let edge: [(i64, i64, i64); 3] = std::array::from_fn(|i| {
        let (s, e) = (q[(i + 1) % 3], q[(i + 2) % 3]);
        let (a, b) = (s.1 - e.1, e.0 - s.0);
        let top_left = (a == 0 && b < 0) || a > 0;
        (a, b, s.0 * e.1 - s.1 * e.0 - if top_left { 0 } else { 1 })
    });
    let area_i = (q[1].0 - q[0].0) * (q[2].1 - q[0].1) - (q[1].1 - q[0].1) * (q[2].0 - q[0].0);
    if area_i <= 0 {
        return;
    }

    let col = |c: Color32| [c.r() as u32, c.g() as u32, c.b() as u32, c.a() as u32];
    let c = [col(v[0].color), col(v[1].color), col(v[2].color)];
    let same_uv = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
    let flat = same_uv && c[0] == c[1] && c[1] == c[2];
    let solid = if flat { Some(modulate(c[0], t.sample(v[0].uv.x, v[0].uv.y))) } else { None };
    if solid.is_some_and(|s| s == [0, 0, 0, 0]) {
        return;
    }
    let inv = 1.0 / area_i as f64;

    for y in miny..maxy {
        let py = y as i64 * 256 + 128;
        // First and last pixel of this row, straight from the three edges.
        let (mut x0, mut x1) = (clip.0 as i64, clip.2 as i64);
        let w0 = edge.map(|(a, b, c)| a * 128 + b * py + c);
        for (w, (a, _, _)) in w0.iter().zip(&edge) {
            let step = a * 256;
            match step.signum() {
                1 => x0 = x0.max((-w + step - 1).div_euclid(step)),
                -1 => x1 = x1.min(w.div_euclid(-step) + 1),
                _ if *w < 0 => x1 = x0,
                _ => {}
            }
        }
        if x0 >= x1 {
            continue;
        }
        let row = &mut canvas.px[y * canvas.w + x0 as usize..y * canvas.w + x1 as usize];
        if let Some(s) = solid {
            if s[3] == 255 {
                row.fill(s[0] << 16 | s[1] << 8 | s[2]);
            } else {
                row.iter_mut().for_each(|d| blend(d, s));
            }
            continue;
        }
        let at = |i: usize| ((w0[i] + edge[i].0 * 256 * x0) as f64 * inv) as f32;
        let mut b = [at(0), at(1), at(2)];
        let db = [0, 1, 2].map(|i| (edge[i].0 as f64 * 256.0 * inv) as f32);
        let one = same_uv.then(|| t.sample(v[0].uv.x, v[0].uv.y));
        for d in row {
            let mut cc = [0u32; 4];
            for k in 0..4 {
                cc[k] = (c[0][k] as f32 * b[0] + c[1][k] as f32 * b[1] + c[2][k] as f32 * b[2] + 0.5).clamp(0.0, 255.0) as u32;
            }
            let ts = one.unwrap_or_else(|| {
                let u = v[0].uv.x * b[0] + v[1].uv.x * b[1] + v[2].uv.x * b[2];
                let vv = v[0].uv.y * b[0] + v[1].uv.y * b[1] + v[2].uv.y * b[2];
                t.sample(u, vv)
            });
            blend(d, modulate(cc, ts));
            b[0] += db[0];
            b[1] += db[1];
            b[2] += db[2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, Rect, epaint::Mesh};

    fn white_tex() -> Textures {
        let mut t = Textures::default();
        t.map.insert(TextureId::default(), Tex { w: 1, h: 1, px: vec![[255; 4]], linear: false });
        t
    }

    fn prim(mesh: Mesh, clip: Rect) -> ClippedPrimitive {
        ClippedPrimitive { clip_rect: clip, primitive: Primitive::Mesh(mesh) }
    }

    #[test]
    fn rect_fills_exactly_and_shared_edge_drawn_once() {
        let mut c = Canvas::new(20, 20);
        c.clear(Color32::BLACK);
        let mut m = Mesh::default();
        // Half-transparent white over black: any pixel drawn twice would come out brighter.
        m.add_colored_rect(Rect::from_min_max(Pos2::new(2.0, 3.0), Pos2::new(12.0, 9.0)), Color32::from_white_alpha(128));
        paint(&mut c, &white_tex(), &[prim(m, Rect::EVERYTHING)], 1.0);
        for y in 0..20 {
            for x in 0..20 {
                let inside = (2..12).contains(&x) && (3..9).contains(&y);
                let want = if inside { 128 } else { 0 };
                assert_eq!(c.get(x, y), [want; 3], "pixel {x},{y}");
            }
        }
    }

    /// A fan of thin triangles with awkward corners: every pixel inside is drawn exactly once.
    #[test]
    fn no_gaps_between_neighbours() {
        let mut c = Canvas::new(200, 200);
        c.clear(Color32::BLACK);
        let mut m = Mesh::default();
        let half = Color32::from_white_alpha(100);
        m.colored_vertex(Pos2::new(100.03, 99.97), half);
        for i in 0..61 {
            let a = i as f32 / 61.0 * std::f32::consts::TAU;
            m.colored_vertex(Pos2::new(100.0 + 93.7 * a.cos(), 100.0 + 93.7 * a.sin()), half);
        }
        for i in 0..61 {
            m.add_triangle(0, 1 + i, 1 + (i + 1) % 61);
        }
        paint(&mut c, &white_tex(), &[prim(m, Rect::EVERYTHING)], 1.0);
        for y in 0..200usize {
            for x in 0..200usize {
                let r = (x as f32 + 0.5 - 100.0).hypot(y as f32 + 0.5 - 100.0);
                if r < 93.0 {
                    assert_eq!(c.get(x, y), [100; 3], "pixel {x},{y}");
                } else if r > 94.0 {
                    assert_eq!(c.get(x, y), [0; 3], "pixel {x},{y}");
                }
            }
        }
    }

    #[test]
    fn clip_and_scale() {
        let mut c = Canvas::new(20, 20);
        c.clear(Color32::BLACK);
        let mut m = Mesh::default();
        m.add_colored_rect(Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(10.0, 10.0)), Color32::RED);
        // ppp 2: the rect covers 20x20 px, the clip (in points) keeps only 0..5 x 0..10 → 10x20 px.
        paint(&mut c, &white_tex(), &[prim(m, Rect::from_min_max(Pos2::ZERO, Pos2::new(5.0, 10.0)))], 2.0);
        assert_eq!(c.get(9, 19), [255, 0, 0]);
        assert_eq!(c.get(10, 0), [0, 0, 0]);
    }

    #[test]
    fn gradient_interpolates_and_texture_modulates() {
        let mut c = Canvas::new(4, 1);
        c.clear(Color32::BLACK);
        let mut t = Textures::default();
        // 2x1 texture: left half white, right half transparent.
        t.map.insert(TextureId::default(), Tex { w: 2, h: 1, px: vec![[255; 4], [0; 4]], linear: false });
        let mut m = Mesh::default();
        let r = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(4.0, 1.0));
        m.add_rect_with_uv(r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_rgb(0, 200, 0));
        paint(&mut c, &t, &[prim(m, Rect::EVERYTHING)], 1.0);
        assert_eq!(c.get(0, 0), [0, 200, 0]);
        assert_eq!(c.get(1, 0), [0, 200, 0]);
        assert_eq!(c.get(2, 0), [0, 0, 0]);
        assert_eq!(c.get(3, 0), [0, 0, 0]);
    }
}
