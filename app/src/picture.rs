//! The big picture of the sound: choosing a part with the mouse, the time line, the small overview and the level pictures.

use crate::sound::{spectrum, Sound};
use crate::theme::{mono, reg, Palette, WaveColors};
use crate::widgets::fader;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui};
use std::ops::Range;

/// What is shown and chosen, in samples.
#[derive(Clone, Default)]
pub struct Look {
    pub from: f64,
    pub to: f64,
    pub select: Range<usize>,
    pub cursor: usize,
    /// Which end of the selection the mouse is moving.
    grab: Option<Grab>,
    /// Where the right mouse button was pressed.
    menu_at: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    /// The other end stays here.
    End(usize),
    /// The frame in the small overview. The number: how far its edge (or start) is from the mouse, in samples.
    Frame(Part, f64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Left,
    Right,
    Middle,
}

/// What the mouse at `x` takes hold of, if the frame goes from `l` to `r`. None: beside the frame.
fn part(x: f32, l: f32, r: f32) -> Option<Part> {
    // In a narrow frame the middle stays free for moving it; outside, there is always room to take an edge.
    let inside = ((r - l) / 3.0).clamp(0.0, 7.0);
    if x >= l - 7.0 && x <= l + inside && x - l <= r - x {
        Some(Part::Left)
    } else if x >= r - inside && x <= r + 7.0 {
        Some(Part::Right)
    } else if x > l && x < r {
        Some(Part::Middle)
    } else {
        None
    }
}

impl Look {
    pub fn all(len: usize) -> Look {
        Look { from: 0.0, to: len as f64, select: 0..0, cursor: 0, grab: None, menu_at: 0 }
    }
    pub fn show(&mut self, from: f64, width: f64, len: usize) {
        let width = width.clamp(64f64.min(len as f64), len.max(1) as f64);
        self.from = from.clamp(0.0, len as f64 - width);
        self.to = self.from + width;
    }
    /// One edge of the view goes to `at`, the other one stays.
    fn pull(&mut self, left: bool, at: f64, len: usize) {
        let least = 64f64.min(len as f64);
        let (from, to) = if left { (at.clamp(0.0, (self.to - least).max(0.0)), self.to) } else { (self.from, at.clamp((self.from + least).min(len as f64), len as f64)) };
        self.show(from, to - from, len);
    }
    /// The chosen part starts here; its end stays, or is the end of the sound.
    pub fn start_here(&mut self, at: usize, len: usize) {
        let end = if self.select.end > at { self.select.end } else { len };
        self.select = at..end;
    }
    pub fn end_here(&mut self, at: usize) {
        let start = if !self.select.is_empty() && self.select.start < at { self.select.start } else { 0 };
        self.select = start..at;
    }
    /// `by` below 1 shows more detail; `at` stays where it is on the screen.
    pub fn zoom(&mut self, by: f64, at: f64, len: usize) {
        let w = self.to - self.from;
        let k = (at - self.from) / w.max(1.0);
        let new = (w * by).clamp(64f64.min(len as f64), len.max(1) as f64);
        self.show(at - k * new, new, len);
    }
}

pub fn clock(s: f64, digits: usize) -> String {
    let m = (s / 60.0).floor();
    let rest = s - m * 60.0;
    if digits == 0 { format!("{m:.0}:{rest:02.0}") } else { format!("{m:.0}:{rest:0w$.digits$}", w = digits + 3) }
}

/// Smooth change of colour from top to bottom.
fn shade(q: &egui::Painter, r: Rect, top: Color32, bottom: Color32) {
    let mut m = Mesh::default();
    for (y, c) in [(r.top(), top), (r.bottom(), bottom)] {
        m.colored_vertex(pos2(r.left(), y), c);
        m.colored_vertex(pos2(r.right(), y), c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    q.add(Shape::mesh(m));
}

fn channel(q: &egui::Painter, rect: Rect, s: &Sound, c: usize, look: &Look, full: Color32, dim: Color32) {
    let ppp = q.ctx().pixels_per_point();
    let n = (rect.width() * ppp) as usize;
    let per = (look.to - look.from) / n.max(1) as f64;
    let (mid, half) = (rect.center().y, rect.height() * 0.47);
    let chosen = |i: f64| !look.select.is_empty() && i >= look.select.start as f64 && i < look.select.end as f64;
    let any = !look.select.is_empty();
    if per < 2.0 {
        // So close that single samples are visible: one line through them.
        let pts: Vec<Pos2> = (look.from as usize..(look.to as usize + 2).min(s.len()))
            .map(|i| pos2(rect.left() + ((i as f64 - look.from) / (look.to - look.from)) as f32 * rect.width(), mid - s.ch[c].data[i] * half)).collect();
        if pts.len() < 200 {
            for p in &pts {
                q.circle_filled(*p, 2.0, full);
            }
        }
        q.add(Shape::line(pts, Stroke::new(1.3_f32, full)));
        return;
    }
    let mut m = Mesh::default();
    for x in 0..n {
        let at = look.from + x as f64 * per;
        let Some((l, h)) = s.ch[c].range(at as usize..((at + per) as usize + 1)) else { continue };
        let color = if chosen(at) || !any { full } else { dim };
        // Darker towards the middle line, like light on a round body.
        let core = color.lerp_to_gamma(Color32::BLACK, 0.30);
        let (x0, x1) = (rect.left() + x as f32 / ppp, rect.left() + (x + 1) as f32 / ppp);
        let (yt, yb) = (mid - h * half, (mid - l * half).max(mid - h * half + 1.0 / ppp));
        let y0 = mid.clamp(yt, yb);
        let b = m.vertices.len() as u32;
        for (y, c) in [(yt, color), (y0, core), (yb, color)] {
            m.colored_vertex(pos2(x0, y), c);
            m.colored_vertex(pos2(x1, y), c);
        }
        for t in [[0, 1, 2], [1, 2, 3], [2, 3, 4], [3, 4, 5]] {
            m.add_triangle(b + t[0], b + t[1], b + t[2]);
        }
    }
    q.add(Shape::mesh(m));
}

fn ruler(q: &egui::Painter, rect: Rect, s: &Sound, look: &Look, w: &WaveColors, grid: Option<Rect>) {
    let secs = (look.to - look.from) / s.rate as f64;
    let want = secs / (rect.width() as f64 / 78.0);
    let step = [0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0].into_iter().find(|v| *v >= want).unwrap_or(1800.0);
    let digits = if step >= 1.0 { 0 } else { (-(step as f64).log10()).ceil() as usize };
    let from = look.from / s.rate as f64;
    let x = |t: f64| rect.left() + ((t - from) / secs) as f32 * rect.width();
    let mut i = (from / step * 5.0).ceil() as i64;
    while i as f64 * step / 5.0 <= from + secs {
        let at = x(i as f64 * step / 5.0);
        let main = i % 5 == 0;
        q.line_segment([pos2(at, rect.top()), pos2(at, rect.top() + if main { 7.0 } else { 3.0 })], Stroke::new(1.0_f32, w.text));
        if main {
            if at < rect.right() - 24.0 {
                q.text(pos2(at + 3.0, rect.top() + 5.0), Align2::LEFT_TOP, clock(i as f64 * step / 5.0, digits), mono(11.0), w.text);
            }
            if let Some(g) = grid {
                q.line_segment([pos2(at, g.top()), pos2(at, g.bottom())], Stroke::new(1.0_f32, w.grid));
            }
        }
        i += 1;
    }
}

/// Colours of a channel, chosen and not chosen. A sound with one channel is green.
fn colors(c: usize, n: usize, w: &WaveColors) -> (Color32, Color32) {
    match (c, n) {
        (0, 1) => (w.mono, w.mono.lerp_to_gamma(w.bg, 0.55)),
        (0, _) => (w.left, w.left_dim),
        _ => (w.right, w.right_dim),
    }
}

/// The `{` and `}` handles on both ends of the chosen part.
fn handle(q: &egui::Painter, x: f32, y: f32, left: bool, w: &WaveColors) {
    let r = Rect::from_center_size(pos2(x + if left { 7.0 } else { -7.0 }, y), vec2(14.0, 44.0));
    q.rect_filled(r, 4.0, w.handle.gamma_multiply(0.75));
    q.text(r.center() - vec2(0.0, 1.0), Align2::CENTER_CENTER, if left { "{" } else { "}" }, mono(20.0), Color32::WHITE);
}

pub fn show(ui: &mut Ui, s: &Sound, look: &mut Look, playing: bool, w: &WaveColors, full: bool) -> bool {
    let all = ui.available_rect_before_wrap();
    ui.allocate_rect(all, Sense::hover());
    let q = ui.painter_at(all);
    q.rect_filled(all, 0.0, w.bg);
    let left = if full { 40.0 } else { 26.0 };
    let over_h = (all.height() * 0.16).clamp(24.0, 72.0);
    let wave = Rect::from_min_max(all.min + vec2(left, 2.0), pos2(all.right() - 2.0, all.bottom() - over_h - 42.0));
    let time = Rect::from_min_max(pos2(wave.left(), wave.bottom()), pos2(wave.right(), wave.bottom() + 22.0));
    let over = Rect::from_min_max(pos2(wave.left(), time.bottom() + 2.0), pos2(wave.right(), all.bottom() - 2.0));
    let len = s.len();
    if len == 0 {
        q.text(all.center(), Align2::CENTER_CENTER, "This sound is empty.", reg(15.0), w.text);
        return false;
    }
    // Mouse first, so that the picture shows the new state at once.
    let held = frame(ui, over, look, len);
    let r = ui.interact(wave, ui.id().with("wave"), Sense::click_and_drag());
    let view = (look.from, look.to);
    let screen = |i: usize| wave.left() + ((i as f64 - view.0) / (view.1 - view.0)) as f32 * wave.width();
    let sel = look.select.clone();
    let (sx, ex) = (screen(sel.start), screen(sel.end));
    // Near a handle: the other end, which stays where it is.
    let near = |x: f32| {
        if sel.is_empty() { None } else if (x - sx).abs() < 12.0 { Some(sel.end) } else if (x - ex).abs() < 12.0 { Some(sel.start) } else { None }
    };
    let sample = |x: f32| (view.0 + ((x - wave.left()) / wave.width()).clamp(0.0, 1.0) as f64 * (view.1 - view.0)).round().clamp(0.0, len as f64) as usize;
    if let Some(h) = r.hover_pos() {
        ui.ctx().set_cursor_icon(if near(h.x).is_some() { CursorIcon::ResizeHorizontal } else { CursorIcon::Text });
        let (scroll, side, ctrl) = ui.input(|i| (i.smooth_scroll_delta.y, i.smooth_scroll_delta.x, i.zoom_delta()));
        if ctrl != 1.0 {
            look.zoom(1.0 / ctrl as f64, sample(h.x) as f64, len);
        } else if scroll != 0.0 {
            look.zoom((-scroll as f64 * 0.004).exp(), sample(h.x) as f64, len);
        } else if side != 0.0 {
            let width = look.to - look.from;
            look.show(look.from - side as f64 / wave.width() as f64 * width, width, len);
        }
    }
    if r.drag_started() && let Some(at) = ui.input(|i| i.pointer.press_origin()) {
        look.grab = Some(Grab::End(near(at.x).unwrap_or(sample(at.x))));
    }
    if r.dragged() && let (Some(Grab::End(other)), Some(at)) = (look.grab, r.interact_pointer_pos()) {
        let here = sample(at.x);
        look.select = here.min(other)..here.max(other);
        if !playing {
            look.cursor = look.select.start;
        }
    }
    if r.drag_stopped() {
        look.grab = None;
    }
    if r.double_clicked() {
        look.select = 0..len;
    } else if r.clicked() && let Some(at) = r.interact_pointer_pos() {
        look.select = 0..0;
        look.cursor = sample(at.x);
    }

    if r.secondary_clicked() && let Some(at) = r.interact_pointer_pos() {
        look.menu_at = sample(at.x);
    }
    let mut play_here = false;
    r.context_menu(|ui| {
        let at = look.menu_at;
        if ui.button("{   Start here").clicked() {
            look.start_here(at, len);
        }
        if ui.button("}   End here").clicked() {
            look.end_here(at);
        }
        ui.separator();
        if ui.button(format!("{}  Play from here", crate::icons::PLAY)).clicked() {
            look.cursor = at;
            play_here = true;
        }
        ui.separator();
        if ui.button(format!("{}  Select everything", crate::icons::SELECT_ALL)).clicked() {
            look.select = 0..len;
        }
        if ui.add_enabled(!look.select.is_empty(), egui::Button::new(format!("{}  Select nothing", crate::icons::X))).clicked() {
            look.select = 0..0;
        }
    });

    let x_of = |i: f64| wave.left() + ((i - look.from) / (look.to - look.from)) as f32 * wave.width();
    let cut = q.with_clip_rect(wave);
    if !look.select.is_empty() {
        let r = Rect::from_x_y_ranges(x_of(look.select.start as f64)..=x_of(look.select.end as f64), wave.y_range());
        cut.rect_filled(r, 0.0, w.select);
    }
    ruler(&q, time, s, look, w, Some(wave));
    let n = s.ch.len().max(1);
    for c in 0..n {
        let h = wave.height() / n as f32;
        let band = Rect::from_min_size(wave.min + vec2(0.0, h * c as f32), vec2(wave.width(), h));
        for i in -4i32..=4 {
            let y = band.center().y - i as f32 / 5.0 * band.height() * 0.47 * 1.0;
            cut.line_segment([pos2(band.left(), y), pos2(band.right(), y)], Stroke::new(1.0_f32, if i == 0 { w.grid.lerp_to_gamma(w.text, 0.35) } else { w.grid }));
            if full && band.height() > 90.0 && i % 2 == 0 {
                q.text(pos2(band.left() - 5.0, y), Align2::RIGHT_CENTER, format!("{:.1}", i as f32 / 5.0), mono(9.5), w.text.gamma_multiply(0.75));
            }
        }
        let (f, d) = colors(c, n, w);
        channel(&cut, band, s, c, look, f, d);
        if c > 0 {
            q.line_segment([band.left_top(), band.right_top()], Stroke::new(1.5_f32, w.text.gamma_multiply(0.5)));
        }
        if n == 2 {
            q.text(pos2(all.left() + 5.0, band.top() + 8.0), Align2::LEFT_TOP, if c == 0 { "L" } else { "R" }, reg(12.0), f);
        }
    }
    if !look.select.is_empty() {
        for (i, left) in [(look.select.start, true), (look.select.end, false)] {
            let x = x_of(i as f64);
            cut.line_segment([pos2(x, wave.top()), pos2(x, wave.bottom())], Stroke::new(1.5_f32, w.handle));
            handle(&cut, x, wave.center().y, left, w);
        }
    }
    for (i, m) in s.marks.iter().enumerate() {
        let x = x_of(m.at as f64);
        if wave.x_range().contains(x) {
            cut.line_segment([pos2(x, wave.top()), pos2(x, wave.bottom())], Stroke::new(1.0_f32, w.handle.gamma_multiply(0.8)));
            let mut name: String = m.name.chars().take(28).collect();
            if name.len() < m.name.len() { name.push('…') }
            let text = cut.layout_no_wrap(if name.is_empty() { format!("{}", i + 1) } else { name }, if m.name.is_empty() { mono(10.0) } else { reg(11.0) }, Color32::WHITE);
            let flag = Rect::from_min_size(pos2(x, wave.bottom() - 15.0), vec2(text.size().x + 8.0, 14.0));
            cut.rect_filled(flag, 2.0, w.handle);
            cut.galley(flag.center() - text.size() / 2.0, text, Color32::WHITE);
        }
    }
    let x = x_of(look.cursor as f64);
    cut.line_segment([pos2(x, wave.top()), pos2(x, wave.bottom())], Stroke::new(1.5_f32, if playing { w.play } else { Color32::from_rgb(255, 214, 0) }));
    if playing {
        cut.add(Shape::convex_polygon(vec![pos2(x - 6.0, wave.center().y - 8.0), pos2(x - 6.0, wave.center().y + 8.0), pos2(x + 9.0, wave.center().y)], w.play, Stroke::NONE));
    } else {
        cut.add(Shape::convex_polygon(vec![pos2(x - 7.0, wave.top()), pos2(x + 7.0, wave.top()), pos2(x, wave.top() + 9.0)], Color32::from_rgb(255, 214, 0), Stroke::NONE));
    }

    // Overview: the whole sound; the lit window is what the big picture shows.
    let whole = Look { select: look.select.clone(), ..Look::all(len) };
    let ox = |i: f64| over.left() + (i / len as f64) as f32 * over.width();
    let oq = q.with_clip_rect(over);
    oq.rect_filled(over, 0.0, w.bg);
    if !look.select.is_empty() {
        oq.rect_filled(Rect::from_x_y_ranges(ox(look.select.start as f64)..=ox(look.select.end as f64), over.y_range()), 0.0, w.select);
    }
    for c in 0..n {
        let h = over.height() / n as f32;
        let (f, d) = colors(c, n, w);
        channel(&oq, Rect::from_min_size(over.min + vec2(0.0, h * c as f32), vec2(over.width(), h)), s, c, &whole, f, d);
    }
    let win = Rect::from_x_y_ranges(ox(look.from)..=ox(look.to), over.y_range());
    if win.width() < over.width() - 1.0 {
        for r in [Rect::from_min_max(over.min, win.left_bottom()), Rect::from_min_max(win.right_top(), over.max)] {
            oq.rect_filled(r, 0.0, w.bg.gamma_multiply(0.62));
        }
        oq.rect_stroke(win, 2.0, Stroke::new(1.5_f32, w.handle), egui::StrokeKind::Inside);
    }
    // A grip on both edges; the one under the mouse is brighter.
    let tall = (over.height() * 0.5).min(26.0);
    for (x, side) in [(win.left() + 2.5, Part::Left), (win.right() - 2.5, Part::Right)] {
        if win.width() >= 12.0 || held == Some(side) {
            let on = held == Some(side);
            let g = Rect::from_center_size(pos2(x, over.center().y), vec2(if on { 7.0 } else { 5.0 }, tall));
            oq.rect_filled(g, 2.5, if on { w.play } else { w.handle });
        }
    }
    oq.line_segment([pos2(ox(look.cursor as f64), over.top()), pos2(ox(look.cursor as f64), over.bottom())], Stroke::new(1.0_f32, w.play));
    q.rect_stroke(over, 0.0, Stroke::new(1.0_f32, w.grid), egui::StrokeKind::Outside);
    play_here
}

/// The mouse in the small overview: an edge of the frame changes what the big picture shows, the middle moves it, a click
/// beside the frame brings it there. Returns what the mouse is on or holds.
fn frame(ui: &mut Ui, over: Rect, look: &mut Look, len: usize) -> Option<Part> {
    let r = ui.interact(over, ui.id().with("over"), Sense::click_and_drag());
    let x = |i: f64| over.left() + (i / len as f64) as f32 * over.width();
    let sample = |p: f32| (p - over.left()) as f64 / over.width() as f64 * len as f64;
    let on = |p: f32, look: &Look| part(p, x(look.from), x(look.to));
    if r.drag_started() && let Some(o) = ui.input(|i| i.pointer.press_origin()) {
        let p = on(o.x, look).unwrap_or(Part::Middle);
        let width = look.to - look.from;
        if on(o.x, look).is_none() {
            look.show(sample(o.x) - width / 2.0, width, len);
        }
        look.grab = Some(Grab::Frame(p, if p == Part::Right { look.to } else { look.from } - sample(o.x)));
    }
    let held = match look.grab { Some(Grab::Frame(p, off)) => Some((p, off)), _ => None };
    if let (true, Some((p, off)), Some(at)) = (r.dragged(), held, r.interact_pointer_pos()) {
        let to = sample(at.x) + off;
        match p {
            Part::Middle => look.show(to, look.to - look.from, len),
            _ => look.pull(p == Part::Left, to, len),
        }
    } else if r.clicked() && let Some(at) = r.interact_pointer_pos() && on(at.x, look).is_none_or(|p| p == Part::Middle) {
        let width = look.to - look.from;
        look.show(sample(at.x) - width / 2.0, width, len);
    }
    if r.drag_stopped() {
        look.grab = None;
    }
    let now = if r.dragged() { held.map(|h| h.0) } else { r.hover_pos().and_then(|h| on(h.x, look)) };
    let all = look.to - look.from >= len as f64 - 1.0;
    match now {
        Some(Part::Left | Part::Right) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
        Some(Part::Middle) if !all => ui.ctx().set_cursor_icon(if r.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab }),
        _ => {}
    }
    now
}

/// The whole sound with coloured pieces, for cutting it apart. Edges can be dragged, a click puts the line. Returns the piece that was clicked.
#[allow(clippy::too_many_arguments)]
pub fn pieces(ui: &mut Ui, all: Rect, s: &Sound, look: &mut Look, list: &mut [(Range<usize>, bool)], chosen: usize, drag: &mut Option<(usize, bool)>, play: Option<usize>, w: &WaveColors) -> Option<usize> {
    let q = ui.painter_at(all);
    q.rect_filled(all, 4.0, w.bg);
    let len = s.len();
    if len == 0 {
        return None;
    }
    let wave = Rect::from_min_max(all.min, pos2(all.right(), all.bottom() - 22.0));
    let (from, wide) = (look.from, look.to - look.from);
    let x = |i: usize| wave.left() + ((i as f64 - from) / wide) as f32 * wave.width();
    let sample = |p: f32| (from + ((p - wave.left()) / wave.width()).clamp(0.0, 1.0) as f64 * wide).clamp(0.0, len as f64) as usize;
    let r = ui.interact(wave, ui.id().with("cut picture"), Sense::click_and_drag());
    // The nearest edge; where two pieces touch, the side the mouse is on decides.
    let near = |p: f32, list: &[(Range<usize>, bool)]| list.iter().enumerate().flat_map(|(i, l)| [(i, true, x(l.0.start)), (i, false, x(l.0.end))]).map(|(i, start, e)| (i, start, (e - p).abs() + if (p >= e) == start { 0.0 } else { 0.5 })).filter(|e| e.2 < 7.0).min_by(|a, b| a.2.total_cmp(&b.2)).map(|e| (e.0, e.1));
    if r.hover_pos().is_some_and(|h| near(h.x, list).is_some()) || drag.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if r.drag_started() && let Some(o) = ui.input(|i| i.pointer.press_origin()) {
        *drag = near(o.x, list);
    }
    let mut hit = None;
    if r.dragged() && let Some(at) = r.interact_pointer_pos() {
        let here = sample(at.x);
        if let Some((i, start)) = *drag {
            // It does not run into its neighbour, and a tenth of a second always stays.
            let least = s.rate as usize / 10;
            let (low, high) = (if i > 0 { list[i - 1].0.end } else { 0 }, list.get(i + 1).map_or(len, |n| n.0.start));
            let l = &mut list[i].0;
            if start { l.start = here.min(l.end.saturating_sub(least)).max(low) } else { l.end = here.max(l.start + least).min(high) }
            look.cursor = if start { l.start } else { l.end };
            hit = Some(i);
        } else {
            look.cursor = here;
        }
    }
    if r.drag_stopped() {
        *drag = None;
    }
    if r.clicked() && let Some(at) = r.interact_pointer_pos() {
        look.cursor = sample(at.x);
        hit = list.iter().position(|l| l.0.contains(&look.cursor));
    }
    let cut = q.with_clip_rect(wave);
    let tint = |i: usize| if i % 2 == 0 { Color32::from_rgb(40, 120, 255) } else { Color32::from_rgb(20, 190, 110) };
    for (i, (l, keep)) in list.iter().enumerate() {
        let b = Rect::from_x_y_ranges(x(l.start)..=x(l.end), wave.y_range());
        cut.rect_filled(b, 0.0, tint(i).gamma_multiply(if !keep { 0.08 } else if i == chosen { 0.5 } else { 0.28 }));
    }
    let n = s.ch.len().min(2);
    for c in 0..n {
        let h = wave.height() / n as f32;
        let (f, d) = colors(c, n, w);
        channel(&cut, Rect::from_min_size(wave.min + vec2(0.0, h * c as f32), vec2(wave.width(), h)), s, c, &Look { select: 0..0, ..look.clone() }, f, d);
    }
    ruler(&q, Rect::from_min_max(wave.left_bottom(), all.max), s, look, w, None);
    for (i, (l, keep)) in list.iter().enumerate() {
        for e in [l.start, l.end] {
            cut.line_segment([pos2(x(e), wave.top()), pos2(x(e), wave.bottom())], Stroke::new(if i == chosen { 2.5_f32 } else { 1.5 }, tint(i)));
        }
        let left = x(l.start).max(wave.left());
        if x(l.end) - left > 16.0 {
            let t = format!("{}", i + 1);
            let flag = Rect::from_min_size(pos2(left + 2.0, wave.top() + 2.0), vec2(8.0 + 7.0 * t.len() as f32, 15.0));
            cut.rect_filled(flag, 3.0, if *keep { tint(i) } else { Color32::GRAY });
            cut.text(flag.center(), Align2::CENTER_CENTER, t, mono(11.0), Color32::WHITE);
        }
    }
    for (at, c) in [(Some(look.cursor), Color32::from_rgb(255, 214, 0)), (play, w.play)] {
        if let Some(at) = at {
            cut.line_segment([pos2(x(at), wave.top()), pos2(x(at), wave.bottom())], Stroke::new(2.0_f32, c));
        }
    }
    hit
}

/// Green to red bar, two channels, with a mark at the last highest point.
pub fn level_bar(ui: &mut Ui, rect: Rect, levels: [f32; 2], peaks: [f32; 2], p: &Palette) {
    let q = ui.painter_at(rect);
    q.rect_filled(rect, 3.0, Color32::BLACK);
    let k = |v: f32| ((20.0 * v.max(1e-5).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
    let stops = [(0.0, Color32::from_rgb(0, 190, 20)), (0.55, Color32::from_rgb(150, 220, 0)), (0.75, Color32::from_rgb(255, 230, 0)), (0.9, Color32::from_rgb(255, 120, 0)), (1.0, Color32::from_rgb(230, 0, 0))];
    let h = rect.height() / 2.0;
    for c in 0..2 {
        let row = Rect::from_min_size(rect.min + vec2(0.0, h * c as f32), vec2(rect.width(), h)).shrink2(vec2(2.0, 1.0));
        for (lit, to) in [(false, 1.0), (true, k(levels[c]))] {
            let mut m = Mesh::default();
            let clip = Rect::from_min_max(row.min, pos2(row.left() + row.width() * to, row.bottom()));
            for (at, color) in stops {
                let color = if lit { color } else { color.gamma_multiply(0.16) };
                let b = m.vertices.len() as u32;
                m.colored_vertex(pos2(row.left() + row.width() * at, row.top()), color);
                m.colored_vertex(pos2(row.left() + row.width() * at, row.bottom()), color);
                if b > 0 {
                    m.add_triangle(b - 2, b - 1, b);
                    m.add_triangle(b - 1, b, b + 1);
                }
            }
            q.with_clip_rect(clip).add(Shape::mesh(m));
        }
        let x = row.left() + row.width() * k(peaks[c]);
        if peaks[c] > 0.002 {
            q.line_segment([pos2(x, row.top()), pos2(x, row.bottom())], Stroke::new(2.0_f32, Color32::WHITE));
        }
    }
    q.rect_stroke(rect, 3.0, Stroke::new(1.0_f32, p.border_strong), egui::StrokeKind::Inside);
}

/// Pictures beside the needle meters: id, name.
pub const VISUALS: [(&str, &str); 3] = [("bars", "Bass to treble"), ("scope", "Wave"), ("water", "Colour trail")];

#[derive(Default)]
pub struct Visual {
    bars: Vec<f32>,
    trail: std::collections::VecDeque<Vec<f32>>,
}

const BARS: usize = 28;

impl Visual {
    pub fn feed(&mut self, data: Option<&[f32]>, rate: u32, dt: f32) {
        self.bars.resize(BARS, -90.0);
        let new = data.map(|d| spectrum(d, rate, BARS));
        for i in 0..BARS {
            let to = new.as_ref().map_or(-90.0, |n| n[i]);
            self.bars[i] = to.max(self.bars[i] - 45.0 * dt).max(-90.0);
        }
        if let Some(n) = new {
            self.trail.push_back(n);
            if self.trail.len() > 90 {
                self.trail.pop_front();
            }
        }
    }
    pub fn moving(&self) -> bool {
        self.bars.iter().any(|b| *b > -89.0)
    }
    pub fn show(&self, ui: &mut Ui, rect: Rect, kind: &str, data: Option<&[f32]>, p: &Palette) {
        let q = ui.painter_at(rect);
        q.rect_filled(rect, 4.0, Color32::BLACK);
        let r = rect.shrink(6.0);
        let k = |db: f32| ((db + 72.0) / 72.0).clamp(0.0, 1.0);
        match kind {
            "scope" => {
                q.line_segment([r.left_center(), r.right_center()], Stroke::new(1.0_f32, Color32::from_gray(60)));
                if let Some(d) = data.filter(|d| !d.is_empty()) {
                    let n = d.len().min(1024);
                    let pts = (0..n).map(|i| pos2(r.left() + i as f32 / n as f32 * r.width(), r.center().y - d[i] * r.height() * 0.48)).collect();
                    q.add(Shape::line(pts, Stroke::new(1.5_f32, Color32::from_rgb(80, 255, 130))));
                }
            }
            "water" => {
                let w = r.width() / 90.0;
                let h = r.height() / BARS as f32;
                for (x, col) in self.trail.iter().enumerate() {
                    for (i, v) in col.iter().enumerate() {
                        let k = k(*v);
                        let c = egui::ecolor::Hsva::new(0.72 - 0.72 * k, 1.0, k.sqrt(), 1.0);
                        q.rect_filled(Rect::from_min_size(pos2(r.left() + x as f32 * w, r.bottom() - (i + 1) as f32 * h), vec2(w + 0.5, h + 0.5)), 0.0, c);
                    }
                }
            }
            _ => {
                for i in 1..6 {
                    let y = r.top() + r.height() * i as f32 / 6.0;
                    q.line_segment([pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0_f32, Color32::from_gray(34)));
                }
                let foot = r.bottom() - 13.0;
                let w = r.width() / BARS as f32;
                for (i, v) in self.bars.iter().enumerate() {
                    let h = k(*v) * (foot - r.top());
                    let b = Rect::from_min_max(pos2(r.left() + i as f32 * w + 1.0, foot - h), pos2(r.left() + (i + 1) as f32 * w - 1.0, foot));
                    shade(&q, b, p.accent.lerp_to_gamma(Color32::WHITE, 0.45), p.accent.lerp_to_gamma(Color32::BLACK, 0.45));
                }
                for (i, t) in [(0.0, "bass"), (0.5, "middle"), (1.0, "treble")] {
                    let a = if i == 0.0 { Align2::LEFT_BOTTOM } else if i == 1.0 { Align2::RIGHT_BOTTOM } else { Align2::CENTER_BOTTOM };
                    q.text(pos2(r.left() + r.width() * i, r.bottom() + 2.0), a, t, reg(10.0), Color32::from_gray(170));
                }
            }
        }
        q.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, p.border_strong), egui::StrokeKind::Inside);
    }
}

/// Volume, balance and speed.
pub fn faders(ui: &mut Ui, p: &Palette, volume: &mut f32, balance: &mut f32, speed: &mut f32, width: f32) {
    let t = format!("Volume {:.0} %", *volume * 100.0);
    fader(ui, p, volume, 0.0, 1.5, 1.0, width, t);
    let t = if *balance == 0.0 { "Balance: middle".into() } else { format!("Balance {:.0} % {}", balance.abs() * 100.0, if *balance < 0.0 { "left" } else { "right" }) };
    fader(ui, p, balance, -1.0, 1.0, 0.0, width, t);
    let t = format!("Speed {speed:.2} x");
    fader(ui, p, speed, 0.25, 2.0, 1.0, width, t);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn start_and_end_here() {
        let mut l = Look::all(100);
        l.start_here(30, 100);
        assert_eq!(l.select, 30..100);
        l.end_here(60);
        assert_eq!(l.select, 30..60);
        // The start behind the end, and the end before the start.
        l.start_here(80, 100);
        assert_eq!(l.select, 80..100);
        l.end_here(20);
        assert_eq!(l.select, 0..20);
    }

    /// Presses the mouse at `a` in the overview and pulls it to `b` (shares of its width). Returns the mouse cursor before pressing.
    fn pull(look: &mut Look, a: f32, b: f32) -> CursorIcon {
        let s = Sound::new(1000, vec![vec![0.1; 100_000]]);
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx, &crate::theme::palette("dark"), 1.0, 1.0);
        let w = crate::theme::wave("");
        let mut cursor = CursorIcon::Default;
        // The overview as the picture lays it out in this window: 40 from the left, 2 from the right, near the bottom.
        let at = |k: f32| pos2(40.0 + k * 958.0, 580.0);
        let b_ = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let (a, b) = (at(a), at(b));
        let steps = [vec![], vec![egui::Event::PointerMoved(a)], vec![], vec![b_(a, true)], vec![egui::Event::PointerMoved(a.lerp(b, 0.5))], vec![egui::Event::PointerMoved(b)], vec![], vec![b_(b, false)], vec![]];
        for (i, events) in steps.into_iter().enumerate() {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0))), time: Some(i as f64 * 0.3), events, focused: true, ..Default::default() };
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx, |ui| { show(ui, &s, look, false, &w, true); });
            });
            if i == 2 { cursor = out.platform_output.cursor_icon }
        }
        cursor
    }
    #[test]
    fn the_frame_is_pulled_at_its_edges() {
        let near = |a: f64, b: f64| assert!((a - b).abs() < 250.0, "{a} instead of {b}");
        let start = || Look { from: 40_000.0, to: 60_000.0, ..Look::all(100_000) };
        // Left edge out and in, right edge out and in: the other one stays.
        for (a, b, from, to) in [(0.4, 0.2, 20_000.0, 60_000.0), (0.4, 0.5, 50_000.0, 60_000.0), (0.6, 0.9, 40_000.0, 90_000.0), (0.6, 0.5, 40_000.0, 50_000.0)] {
            let mut l = start();
            assert_eq!(pull(&mut l, a, b), CursorIcon::ResizeHorizontal);
            near(l.from, from);
            near(l.to, to);
            assert!(l.grab.is_none() && l.select.is_empty());
        }
        // Beyond the other edge and beyond the sound: it stops there.
        let mut l = start();
        pull(&mut l, 0.4, 0.95);
        assert_eq!((l.from, l.to), (59_936.0, 60_000.0));
        let mut l = start();
        pull(&mut l, 0.6, 1.02);
        assert_eq!((l.from, l.to), (40_000.0, 100_000.0));
        // The middle moves the frame, without a jump, and the width stays.
        let mut l = start();
        assert_eq!(pull(&mut l, 0.55, 0.65), CursorIcon::Grab);
        near(l.from, 50_000.0);
        assert!((l.to - l.from - 20_000.0).abs() < 0.01);
        // Everything is shown: the edge of the overview can be pulled in.
        let mut l = Look::all(100_000);
        assert_eq!(pull(&mut l, 0.0, 0.3), CursorIcon::ResizeHorizontal);
        near(l.from, 30_000.0);
        assert_eq!(l.to, 100_000.0);
    }
    #[test]
    fn a_narrow_frame_has_both_edges_and_a_middle() {
        for wide in [0.5f32, 2.0, 6.0, 15.0, 300.0] {
            let (l, r) = (100.0, 100.0 + wide);
            assert_eq!(part(l - 4.0, l, r), Some(Part::Left));
            assert_eq!(part(r + 4.0, l, r), Some(Part::Right));
            assert_eq!(part(l - 9.0, l, r), None);
            assert_eq!(part(r + 9.0, l, r), None);
            if wide > 5.0 { assert_eq!(part((l + r) / 2.0, l, r), Some(Part::Middle)) }
        }
    }
}
