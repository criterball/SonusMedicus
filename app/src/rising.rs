//! The picture of a recording while it grows: always all of it, fitted to the width.

use crate::theme::{mono, reg, semibold, Palette, WaveColors};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Stroke};

/// At most so many steps are kept; then two become one. So hours need no more room than minutes.
const MOST: usize = 8192;

/// Lowest and highest of left and right, for every step of time.
#[derive(Default, Clone)]
pub struct Rising {
    steps: Vec<[[f32; 2]; 2]>,
    /// A step is a hundredth of a second, doubled so many times.
    doubled: u32,
    frames: usize,
    pub stereo: bool,
}

impl Rising {
    pub fn frames(&self) -> usize {
        self.frames
    }
    /// What has come since the last time.
    pub fn more(&mut self, ch: &[&[f32]], rate: u32) {
        let (Some(l), r) = (ch.first(), ch.last()) else { return };
        self.stereo = ch.len() > 1;
        for (l, r) in l.iter().zip(r.unwrap().iter()) {
            let at = self.frames as u64 * 100 / rate.max(1) as u64;
            self.frames += 1;
            let mut i = (at >> self.doubled) as usize;
            if i >= MOST {
                self.steps = self.steps.chunks(2).map(|c| c.iter().skip(1).fold(c[0], |a, b| [0, 1].map(|k| [a[k][0].min(b[k][0]), a[k][1].max(b[k][1])]))).collect();
                self.doubled += 1;
                i /= 2;
            }
            if i >= self.steps.len() {
                self.steps.resize(i + 1, [[0.0; 2]; 2]);
            }
            for (s, v) in self.steps[i].iter_mut().zip([*l, *r]) {
                *s = [s[0].min(v), s[1].max(v)];
            }
        }
    }
    /// Lowest and highest between two moments in seconds.
    fn between(&self, a: f64, b: f64) -> [[f32; 2]; 2] {
        let k = 100.0 / (1u64 << self.doubled) as f64;
        let from = (a * k) as usize;
        let to = ((b * k).ceil() as usize).max(from + 1).min(self.steps.len());
        self.steps.get(from..to).unwrap_or(&[]).iter().fold([[0.0; 2]; 2], |m, s| [0, 1].map(|c| [m[c][0].min(s[c][0]), m[c][1].max(s[c][1])]))
    }
}

/// `list`: every recorded source with its level. `says`: what to read while there is nothing to see.
#[allow(clippy::too_many_arguments)]
pub fn show(q: &egui::Painter, area: Rect, list: &[(&Rising, f32)], seconds: f64, marks: &[f64], says: &str, paused: bool, p: &Palette, w: &WaveColors) {
    q.rect(area, 8.0, w.bg, Stroke::new(1.0_f32, p.border_strong), egui::StrokeKind::Inside);
    let top = 20.0;
    let r = Rect::from_min_max(area.min + vec2(10.0, top), area.max - vec2(10.0, 6.0));
    let two = list.iter().any(|l| l.0.stereo);
    let lanes = if two { 2 } else { 1 };
    let high = r.height() / lanes as f32;
    for c in 0..lanes {
        let y = r.top() + high * (c as f32 + 0.5);
        q.hline(r.x_range(), y, Stroke::new(1.0_f32, w.grid));
    }
    if seconds <= 0.0 {
        q.text(r.center(), Align2::CENTER_CENTER, says, semibold(14.0), p.text_muted);
        return;
    }
    // The first seconds do not jump about.
    let span = seconds.max(5.0);
    // One line for each dot of the screen.
    let step = 1.0 / q.pixels_per_point();
    let count = (r.width() / step) as usize;
    let end = (seconds / span * count as f64).ceil() as usize;
    for i in 0..end.min(count) {
        let (a, b) = (i as f64 / count as f64 * span, (i + 1) as f64 / count as f64 * span);
        // Several sources together: their strengths add up, not their highest points.
        let (mut sum, mut full) = ([[0f32; 2]; 2], [false; 2]);
        for (l, gain) in list {
            let m = l.between(a, b);
            for c in 0..2 {
                full[c] |= m[c][0] <= -0.995 || m[c][1] >= 0.995;
                (0..2).for_each(|k| sum[c][k] += (m[c][k] * gain).powi(2));
            }
        }
        let x = r.left() + (i as f32 + 0.5) * step;
        for c in 0..lanes {
            let y = r.top() + high * (c as f32 + 0.5);
            let [lo, hi] = sum[c].map(|v| v.sqrt().min(1.0) * high * 0.47);
            let color = if full[c] { p.caution } else if !two { w.mono } else if c == 0 { w.left } else { w.right };
            q.vline(x, (y - hi.max(0.5))..=(y + lo.max(0.5)), Stroke::new(step, color));
        }
    }
    let at = |t: f64| r.left() + (t / span) as f32 * r.width();
    for (i, m) in marks.iter().enumerate() {
        q.vline(at(*m), r.y_range(), Stroke::new(1.0_f32, w.handle));
        q.text(pos2(at(*m) + 3.0, r.top()), Align2::LEFT_TOP, i + 1, reg(10.5), w.handle);
    }
    let now = if paused { p.caution } else { p.bad };
    q.vline(at(seconds).min(r.right()), r.y_range(), Stroke::new(1.5_f32, now));
    q.circle_filled(pos2(area.left() + 16.0, area.top() + 11.0), 4.0, now);
    q.text(pos2(area.left() + 26.0, area.top() + 11.0), Align2::LEFT_CENTER, if paused { "Paused: the whole recording so far" } else { "The whole recording so far" }, reg(12.0), p.text);
    // Times along the top, no closer than they can be read.
    let gap = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0].into_iter().find(|g| g / span * r.width() as f64 > 70.0).unwrap_or(3600.0);
    let mut t = gap;
    while t < span {
        if at(t) > area.left() + 250.0 && at(t) < r.right() - 20.0 {
            q.text(pos2(at(t), area.top() + 11.0), Align2::CENTER_CENTER, crate::picture::clock(t, 0), mono(10.5), w.text);
            q.vline(at(t), (r.top() - 3.0)..=r.top(), Stroke::new(1.0_f32, Color32::GRAY));
        }
        t += gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grows_and_keeps_every_peak() {
        let mut w = Rising::default();
        // Ten minutes in uneven pieces: quiet, with one loud moment at 7:30.
        let (rate, mut at) = (8000u32, 0usize);
        let all: Vec<f32> = (0..rate as usize * 600).map(|i| if (3_600_000..3_600_040).contains(&i) { -0.9 } else { 0.1 }).collect();
        for n in [1, 79, 80, 441, 4000].into_iter().cycle() {
            let b = (at + n).min(all.len());
            w.more(&[&all[at..b]], rate);
            at = b;
            if at == all.len() { break }
        }
        assert!(w.frames() == all.len() && w.steps.len() <= MOST && w.steps.len() > MOST / 4 && !w.stereo);
        let m = w.between(449.0, 451.0)[0];
        assert!((m[0] + 0.9).abs() < 1e-6 && (m[1] - 0.1).abs() < 1e-6);
        assert_eq!(w.between(300.0, 301.0)[0], [0.0, 0.1]);
        assert_eq!(w.between(700.0, 701.0), [[0.0; 2]; 2]);
    }
}
