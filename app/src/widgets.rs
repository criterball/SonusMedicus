//! Buttons and small parts used on every page.

use crate::theme::{letters, reg, semibold, Palette};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

fn back(ui: &Ui, rect: Rect, r: &Response, on: bool, p: &Palette, flat: bool) {
    let q = ui.painter();
    if !on {
        return;
    }
    if r.is_pointer_button_down_on() {
        q.rect(rect, 5.0, p.accent_soft, Stroke::new(1.0_f32, p.accent), StrokeKind::Inside);
    } else if r.hovered() || r.has_focus() {
        q.rect(rect, 5.0, p.raised, Stroke::new(1.0_f32, p.accent), StrokeKind::Inside);
    } else if !flat {
        q.rect(rect, 5.0, p.card, Stroke::new(1.0_f32, p.border), StrokeKind::Inside);
    }
}

/// Icon above its name.
pub fn tool(ui: &mut Ui, p: &Palette, icon: &str, label: &str, color: Color32, on: bool, big: bool, hint: &str) -> Response {
    let size = if big { vec2(82.0, 66.0) } else { vec2(54.0, 50.0) } * vec2(letters().max(1.0), letters().max(1.0));
    let (rect, r) = ui.allocate_exact_size(size, if on { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, label));
    back(ui, rect, &r, on, p, !big);
    let dim = |c: Color32| if on { c } else { c.gamma_multiply(0.32) };
    let q = ui.painter();
    q.text(pos2(rect.center().x, rect.top() + size.y * 0.37), Align2::CENTER_CENTER, icon, reg(if big { 27.0 } else { 21.0 }), dim(color));
    q.text(pos2(rect.center().x, rect.bottom() - size.y * 0.18), Align2::CENTER_CENTER, label, reg(if big { 12.5 } else { 10.5 }), dim(p.text));
    r.on_hover_text(crate::system::words(hint))
}

/// Only an icon; its name shows when the mouse rests on it.
pub fn icon(ui: &mut Ui, p: &Palette, icon: &str, color: Color32, size: f32, on: bool, hint: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size * letters().max(1.0)), if on { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, hint));
    back(ui, rect, &r, on, p, true);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, reg(size * 0.62), if on { color } else { color.gamma_multiply(0.32) });
    r.on_hover_text(crate::system::words(hint))
}

/// A wide row: icon, name and one line of explanation.
pub fn row(ui: &mut Ui, p: &Palette, icon: &str, color: Color32, title: &str, sub: &str, on: bool) -> Response {
    let k = letters();
    let h = if sub.is_empty() { 32.0 } else { 46.0 } * k;
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), if on { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, title));
    back(ui, rect, &r, on, p, false);
    let dim = |c: Color32| if on { c } else { c.gamma_multiply(0.4) };
    let q = ui.painter_at(rect);
    q.text(pos2(rect.left() + 22.0 * k, rect.center().y), Align2::CENTER_CENTER, icon, reg(20.0), dim(color));
    let x = rect.left() + 42.0 * k;
    if sub.is_empty() {
        q.text(pos2(x, rect.center().y), Align2::LEFT_CENTER, title, reg(13.0), dim(p.text));
    } else {
        q.text(pos2(x, rect.top() + 15.0 * k), Align2::LEFT_CENTER, title, semibold(13.0), dim(p.text));
        q.text(pos2(x, rect.top() + 32.0 * k), Align2::LEFT_CENTER, sub, reg(11.0), dim(p.text_muted));
    }
    r
}

pub fn primary(p: &Palette, text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(text).color(p.on_accent).font(semibold(13.5))).fill(p.accent).min_size(vec2(96.0, 32.0))
}

/// A mixing desk fader lying on its side. Double click: back to the middle value.
pub fn fader(ui: &mut Ui, p: &Palette, v: &mut f32, from: f32, to: f32, normal: f32, width: f32, text: String) {
    let (rect, mut r) = ui.allocate_exact_size(vec2(width, 38.0 * letters().max(1.0)), Sense::click_and_drag());
    let rail = Rect::from_min_size(rect.min + vec2(4.0, 6.0), vec2(rect.width() - 8.0, 9.0));
    let k = |v: f32| (v - from) / (to - from);
    if let Some(at) = r.interact_pointer_pos() && r.dragged() {
        *v = from + ((at.x - rail.left()) / rail.width()).clamp(0.0, 1.0) * (to - from);
        // The normal value is easy to hit.
        if (k(*v) - k(normal)).abs() < 0.025 {
            *v = normal;
        }
        r.mark_changed();
    }
    if r.double_clicked() {
        *v = normal;
    }
    let q = ui.painter();
    q.rect(rail, 4.0, Color32::from_rgb(6, 6, 8), Stroke::new(1.0_f32, p.border_strong), StrokeKind::Outside);
    let x = rail.left() + rail.width() * k(*v);
    let nx = rail.left() + rail.width() * k(normal);
    q.rect_filled(Rect::from_x_y_ranges(egui::Rangef::new(x.min(nx), x.max(nx)), rail.y_range()).shrink2(vec2(0.0, 3.0)), 1.0, p.accent);
    q.line_segment([pos2(nx, rail.top() - 3.0), pos2(nx, rail.bottom() + 3.0)], Stroke::new(1.0_f32, p.text_faint));
    let cap = Rect::from_center_size(pos2(x, rail.center().y), vec2(13.0, 19.0));
    q.rect_filled(cap.translate(vec2(1.0, 2.0)), 3.0, Color32::from_black_alpha(110));
    for (i, g) in [196u8, 168, 138, 112].into_iter().enumerate() {
        let y = cap.top() + i as f32 * cap.height() / 4.0;
        q.rect_filled(Rect::from_min_size(pos2(cap.left(), y), vec2(cap.width(), cap.height() / 4.0)), if i == 0 || i == 3 { 2.0 } else { 0.0 }, Color32::from_gray(g));
    }
    q.line_segment([pos2(x, cap.top() + 2.0), pos2(x, cap.bottom() - 2.0)], Stroke::new(1.5_f32, if r.hovered() || r.dragged() { p.accent } else { Color32::from_gray(30) }));
    q.text(pos2(rect.center().x, rect.bottom()), Align2::CENTER_BOTTOM, text, reg(11.0), p.text_muted);
}
