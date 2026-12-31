//! A needle meter like on a good tape machine: a lit dial behind glass, a needle with weight, a peak lamp.
//! The dial and the glass are worked out dot by dot once per size; only needle, shadow and lamp are drawn each time.

use crate::theme::Palette;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Mesh, Pos2, Rect, Shape, Stroke, TextureHandle, Ui};

/// Lamp colours: id, name.
pub const LAMPS: [(&str, &str); 4] = [("warm", "Warm lamp"), ("ice", "Ice blue"), ("green", "Night green"), ("amber", "Amber dark")];

struct Lamp {
    /// Dial in full light and in the corners.
    light: [f32; 3],
    shade: [f32; 3],
    ink: Color32,
    red: Color32,
    needle: Color32,
}

fn lamp(id: &str) -> Lamp {
    let c = Color32::from_rgb;
    match id {
        "ice" => Lamp { light: [150.0, 222.0, 255.0], shade: [8.0, 52.0, 112.0], ink: c(4, 18, 42), red: c(190, 20, 44), needle: c(10, 12, 18) },
        "green" => Lamp { light: [196.0, 246.0, 170.0], shade: [22.0, 70.0, 34.0], ink: c(8, 30, 12), red: c(176, 30, 16), needle: c(12, 14, 10) },
        "amber" => Lamp { light: [74.0, 36.0, 10.0], shade: [14.0, 7.0, 3.0], ink: c(255, 176, 66), red: c(255, 78, 48), needle: c(255, 122, 40) },
        _ => Lamp { light: [255.0, 240.0, 200.0], shade: [150.0, 98.0, 44.0], ink: c(28, 22, 18), red: c(190, 26, 20), needle: c(18, 14, 12) },
    }
}

/// The needle: a small weight on a spring, 300 ms to its place and a touch over it, as the standard for these meters asks.
#[derive(Clone, Copy, Default)]
pub struct Needle {
    pub at: f32,
    speed: f32,
    pub peak: f32,
}

impl Needle {
    /// `level`: average level, 1.0 = full scale; `top`: highest sample.
    pub fn step(&mut self, level: f32, top: f32, dt: f32) {
        // 0 VU is 14 dB below full scale here, so normal music sits near 0.
        let want = (level * 5.0 / VU3).min(1.12);
        let (w, damp) = (13.5, 0.81);
        for _ in 0..8 {
            let dt = dt.min(0.1) / 8.0;
            self.speed += (w * w * (want - self.at) - 2.0 * damp * w * self.speed) * dt;
            self.at = (self.at + self.speed * dt).clamp(-0.02, 1.08);
        }
        self.peak = if top >= 0.98 { 1.0 } else { (self.peak - dt * 1.6).max(0.0) };
    }
    pub fn moving(&self) -> bool {
        self.at.abs() > 0.002 || self.speed.abs() > 0.002 || self.peak > 0.0
    }
}

/// +3 VU as a factor: the right end of the scale.
const VU3: f32 = 1.4125;
const MARKS: [(f32, &str); 11] = [(-20.0, "20"), (-10.0, "10"), (-7.0, "7"), (-5.0, "5"), (-3.0, "3"), (-2.0, "2"), (-1.0, "1"), (0.0, "0"), (1.0, "1"), (2.0, "2"), (3.0, "3")];

fn place(vu: f32) -> f32 {
    10f32.powf(vu / 20.0) / VU3
}

#[derive(Default)]
pub struct Dial {
    key: (usize, usize, String),
    face: Option<TextureHandle>,
    glass: Option<TextureHandle>,
}

fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k.clamp(0.0, 1.0)
}
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let k = ((x - a) / (b - a)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}
/// Distance to the edge of a rounded box (negative inside).
fn round_box(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (qx, qy) = ((x - w / 2.0).abs() - w / 2.0 + r, (y - h / 2.0).abs() - h / 2.0 + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn face_picture(w: usize, h: usize, l: &Lamp) -> egui::ColorImage {
    let (wf, hf) = (w as f32, h as f32);
    let rim = hf * 0.055;
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (xf, yf) = (x as f32 + 0.5, y as f32 + 0.5);
            let out = round_box(xf, yf, wf, hf, hf * 0.06);
            let d = round_box(xf - rim, yf - rim, wf - 2.0 * rim, hf - 2.0 * rim, hf * 0.03);
            let (u, v) = (xf / wf, yf / hf);
            let grain = ((x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177) >> 24;
            let grain = grain as f32 / 255.0 - 0.5;
            let mut c = if d < 0.0 {
                // Two small bulbs under the upper edge; their light falls down over the paper.
                let bulb = |bx: f32| (-(((u - bx) * 2.1).powi(2) + ((v + 0.02) * 1.35).powi(2)) * 1.5).exp();
                let light = (0.14 + 0.72 * (bulb(0.27) + bulb(0.73))).min(1.12);
                // The deep frame throws a soft shadow on the paper.
                let depth = smooth(0.0, hf * 0.11, -d);
                let light = light * (0.42 + 0.58 * depth);
                [0, 1, 2].map(|i| mix(l.shade[i], l.light[i], light) + grain * 3.0 + (light - 1.0).max(0.0) * 60.0)
            } else {
                // The frame: dark moulded plastic, lit from above, with a bright inner edge at the bottom.
                let slope = 1.0 - (d / rim).clamp(0.0, 1.0);
                let up = smooth(0.0, 0.08, v) * (1.0 - smooth(0.9, 1.0, v));
                let edge = (1.0 - (d / 1.6).clamp(0.0, 1.0)) * smooth(0.5, 1.0, v) * 46.0;
                let g = 20.0 + 26.0 * (1.0 - v) * (1.0 - slope) + 14.0 * (1.0 - up) + edge + grain * 4.0;
                [g, g, g * 1.04]
            };
            // Printed line where the lower cover plate meets the paper.
            let plate = 0.855 + 0.0 * u;
            if d < 0.0 && v > plate {
                let k = smooth(plate, plate + 0.012, v);
                let g = 24.0 + 26.0 * (1.0 - smooth(plate, plate + 0.05, v)) + grain * 4.0;
                c = c.map(|a| mix(a * 0.55, g, k));
            }
            let a = (0.5 - out).clamp(0.0, 1.0);
            px.push(Color32::from_rgba_unmultiplied(c[0].clamp(0.0, 255.0) as u8, c[1].clamp(0.0, 255.0) as u8, c[2].clamp(0.0, 255.0) as u8, (a * 255.0) as u8));
        }
    }
    egui::ColorImage::new([w, h], px)
}

fn glass_picture(w: usize, h: usize) -> egui::ColorImage {
    let (wf, hf) = (w as f32, h as f32);
    let rim = hf * 0.055;
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (xf, yf) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = round_box(xf - rim, yf - rim, wf - 2.0 * rim, hf - 2.0 * rim, hf * 0.03);
            let (u, v) = (xf / wf, yf / hf);
            // A window mirrored in the glass: a slanted soft band, and a thin gleam along the upper edge.
            let s = u + v * 0.42;
            let band = smooth(0.10, 0.13, s) * (1.0 - smooth(0.40, 0.44, s)) + 0.55 * smooth(0.47, 0.49, s) * (1.0 - smooth(0.54, 0.56, s));
            let gleam = (-((yf - rim * 1.5) / (hf * 0.012)).powi(2)).exp() * smooth(0.04, 0.3, u) * (1.0 - smooth(0.6, 0.96, u));
            let a = if d < -1.0 { band * 0.085 * (1.0 - v * 0.8) + gleam * 0.30 } else { 0.0 };
            px.push(Color32::from_white_alpha((a * 255.0) as u8));
        }
    }
    egui::ColorImage::new([w, h], px)
}

pub fn show(ui: &mut Ui, rect: Rect, dial: &mut Dial, n: &Needle, name: &str, lamp_id: &str, p: &Palette) {
    let ppp = ui.ctx().pixels_per_point();
    let key = ((rect.width() * ppp).max(8.0) as usize, (rect.height() * ppp).max(8.0) as usize, lamp_id.to_string());
    let l = lamp(lamp_id);
    if dial.key != key {
        let o = egui::TextureOptions::LINEAR;
        dial.face = Some(ui.ctx().load_texture("dial", face_picture(key.0, key.1, &l), o));
        dial.glass = Some(ui.ctx().load_texture("glass", glass_picture(key.0, key.1), o));
        dial.key = key;
    }
    let q = ui.painter_at(rect);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if let Some(t) = &dial.face {
        q.image(t.id(), rect, uv, Color32::WHITE);
    }
    let h = rect.height();
    // The needle turns on a point below the visible dial.
    let pivot = pos2(rect.center().x, rect.top() + h * 1.10);
    let radius = (h * 0.80).min(rect.width() * 0.62);
    let half = ((rect.width() * 0.385) / radius).min(0.98).asin().min(0.86);
    let point = |k: f32, r: f32| {
        let a = -half + 2.0 * half * k;
        pos2(pivot.x + a.sin() * r, pivot.y - a.cos() * r)
    };
    let inner = rect.shrink(h * 0.055);
    let q = q.with_clip_rect(inner);
    let arc = |from: f32, to: f32, r: f32, s: Stroke| {
        q.add(Shape::line((0..=40).map(|i| point(from + (to - from) * i as f32 / 40.0, r)).collect::<Vec<Pos2>>(), s));
    };
    let thin = (h * 0.007).max(0.8);
    let zero = place(0.0);
    arc(0.0, zero, radius, Stroke::new(thin * 1.3, l.ink));
    arc(zero, 1.0, radius + thin * 2.0, Stroke::new(thin * 5.0, l.red));
    let font = |s: f32| FontId::new(s, FontFamily::Name("semibold".into()));
    for (vu, text) in MARKS {
        let k = place(vu);
        let c = if vu > 0.0 { l.red } else { l.ink };
        q.line_segment([point(k, radius - thin), point(k, radius + h * 0.055)], Stroke::new(thin * 1.6, c));
        q.text(point(k, radius + h * 0.105), Align2::CENTER_CENTER, text, font(h * 0.072), c);
    }
    // Percent scale under the arc.
    for i in 0..=10 {
        let k = zero * i as f32 / 10.0;
        let long = i % 5 == 0;
        q.line_segment([point(k, radius - thin), point(k, radius - h * if long { 0.045 } else { 0.026 })], Stroke::new(thin, l.ink));
        if i % 2 == 0 && i > 0 {
            q.text(point(k, radius - h * 0.085), Align2::CENTER_CENTER, format!("{}", i * 10), font(h * 0.043), l.ink.gamma_multiply(0.8));
        }
    }
    q.text(pos2(rect.center().x, rect.top() + h * 0.60), Align2::CENTER_CENTER, "VU", font(h * 0.13), l.ink);
    q.text(pos2(inner.left() + h * 0.07, rect.top() + h * 0.775), Align2::LEFT_CENTER, name, font(h * 0.062), l.ink.gamma_multiply(0.9));
    // Needle and its soft shadow, which falls further away from the light the higher the needle stands.
    let blade = |off: egui::Vec2, wide: f32, c: Color32| {
        let (tip, foot) = (point(n.at, radius + h * 0.035) + off, point(n.at, radius * 0.30) + off);
        let side = (tip - foot).normalized().rot90();
        q.add(Shape::convex_polygon(vec![tip - side * wide * 0.45, tip + side * wide * 0.45, foot + side * wide, foot - side * wide], c, Stroke::NONE));
    };
    for i in 0..4 {
        blade(vec2(h * 0.016, h * 0.026), thin * (1.0 + i as f32 * 0.7), Color32::from_black_alpha(20));
    }
    blade(vec2(0.0, 0.0), thin * 1.15, l.needle);
    // Cover plate over the turning point.
    let plate = Rect::from_min_max(pos2(inner.left(), rect.top() + h * 0.86), inner.max);
    let mut m = Mesh::default();
    for (i, y) in [plate.top(), plate.bottom()].into_iter().enumerate() {
        let c = if i == 0 { Color32::from_rgb(52, 52, 55) } else { Color32::from_rgb(16, 16, 18) };
        m.colored_vertex(pos2(plate.left(), y), c);
        m.colored_vertex(pos2(plate.right(), y), c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    q.add(Shape::mesh(m));
    q.line_segment([plate.left_top(), plate.right_top()], Stroke::new(thin, Color32::from_rgb(96, 96, 100)));
    // Peak lamp: dark red glass that lights up and throws a glow.
    let at = pos2(inner.right() - h * 0.12, rect.top() + h * 0.775);
    let r = h * 0.026;
    for i in (1..=6).rev() {
        q.circle_filled(at, r * (1.0 + i as f32 * 0.75), Color32::from_rgba_unmultiplied(255, 40, 20, (26.0 * n.peak) as u8));
    }
    q.circle_filled(at, r * 1.35, Color32::from_rgb(26, 20, 18));
    q.circle_filled(at, r, Color32::from_rgb(mix(74.0, 255.0, n.peak) as u8, mix(10.0, 70.0, n.peak) as u8, mix(10.0, 44.0, n.peak) as u8));
    q.circle_filled(at - vec2(r * 0.3, r * 0.35), r * 0.28, Color32::from_white_alpha(120));
    q.text(at + vec2(-r * 2.4, 0.0), Align2::RIGHT_CENTER, "PEAK", font(h * 0.045), l.ink);
    if let Some(t) = &dial.glass {
        ui.painter_at(rect).image(t.id(), rect, uv, Color32::WHITE);
    }
    let _ = p;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn needle_follows_the_standard() {
        let mut n = Needle::default();
        let (mut at_300, mut top) = (0.0, 0f32);
        for i in 0..100 {
            n.step(0.2, 0.2, 0.01);
            top = top.max(n.at);
            if i == 29 {
                at_300 = n.at;
            }
        }
        let zero = place(0.0);
        assert!((at_300 / zero - 0.99).abs() < 0.03, "after 300 ms: {}", at_300 / zero);
        assert!((1.005..1.025).contains(&(top / zero)), "over: {}", top / zero);
        assert!((n.at / zero - 1.0).abs() < 0.005);
    }
}
