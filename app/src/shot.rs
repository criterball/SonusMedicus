//! Draws a page into a PNG with our own renderer: no window, no screen, no graphics card, no mouse.

use crate::app::{App, StartOptions};
use crate::softraster::{paint, Canvas, Textures};
use eframe::egui::{self, Pos2, Rect, Vec2, ViewportId};

pub fn draw(start: StartOptions, size: [f32; 2], scale: f32, events: Vec<Vec<egui::Event>>) -> (Canvas, App) {
    let ctx = egui::Context::default();
        let mut app = App::new(&ctx, start);
    let mut canvas = Canvas::new((size[0] * scale) as usize, (size[1] * scale) as usize);
    let mut tex = Textures::default();
    // Some frames to settle the layout (the interface size counts from the second one), then the events one by one.
    let n = events.len() + 6;
    let mut events = events.into_iter();
    for i in 0..n {
        let ev = if i >= 4 { events.next().unwrap_or_default() } else { vec![] };
        let zoom = ctx.zoom_factor();
        let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::from(size) / zoom)), time: Some(i as f64 * 0.05), events: ev, max_texture_side: Some(8192), focused: true, ..Default::default() };
        raw.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let out = ctx.run(raw, |ctx| app.frame(ctx));
        tex.set(&out.textures_delta);
        if i + 1 == n {
            paint(&mut canvas, &tex, &ctx.tessellate(out.shapes, out.pixels_per_point), out.pixels_per_point);
        }
        tex.free(&out.textures_delta);
    }
    (canvas, app)
}

/// The mouse goes there, is pressed and let go; each in its own frame. Inside this program only.
pub fn click(at: [f32; 2]) -> Vec<Vec<egui::Event>> {
    let pos = Pos2::from(at);
    let b = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    vec![vec![egui::Event::PointerMoved(pos)], vec![b(true)], vec![b(false)], vec![]]
}

pub fn take(start: StartOptions, file: &str, size: [f32; 2], scale: f32, events: Vec<Vec<egui::Event>>) -> Result<(), String> {
    let (c, _) = draw(start, size, scale, events);
    let px: Vec<u8> = c.px.iter().flat_map(|v| [(v >> 16) as u8, (v >> 8) as u8, *v as u8]).collect();
    image::RgbImage::from_raw(c.w as u32, c.h as u32, px).ok_or("picture size")?.save(file).map_err(|e| e.to_string())
}

/// The icon: a needle meter with a sound below. `icon_256.png` and `app.ico` with every size Windows asks for.
pub fn icon(folder: &str) -> Result<(), String> {
    use eframe::egui::{pos2, Color32, Shape, Stroke};
    const N: f32 = 1024.0;
    let ctx = egui::Context::default();
    let mut tex = Textures::default();
    let mut c = Canvas::new(N as usize, N as usize);
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(N))), ..Default::default() };
    let out = ctx.run(raw, |ctx| {
        let g = ctx.layer_painter(egui::LayerId::background());
        let all = Rect::from_min_size(Pos2::ZERO, Vec2::splat(N));
        g.rect_filled(all, 0.0, Color32::from_rgb(16, 20, 30));
        let face = Rect::from_min_max(pos2(70.0, 70.0), pos2(954.0, 640.0));
        g.rect_filled(face, 90.0, Color32::from_rgb(246, 226, 178));
        let g = g.with_clip_rect(face);
        let mid = pos2(512.0, 760.0);
        let at = |turn: f32, r: f32| mid + Vec2::angled((turn - 90.0).to_radians()) * r;
        let arc = |a: f32, b: f32, w: f32, c: Color32| Shape::line((0..=60).map(|i| at(a + (b - a) * i as f32 / 60.0, 520.0)).collect(), Stroke::new(w, c));
        g.add(arc(-46.0, 16.0, 40.0, Color32::from_rgb(38, 32, 28)));
        g.add(arc(16.0, 46.0, 78.0, Color32::from_rgb(214, 28, 28)));
        g.line_segment([mid, at(7.0, 600.0)], Stroke::new(44.0_f32, Color32::from_rgb(20, 16, 14)));
        let g = ctx.layer_painter(egui::LayerId::background());
        for (i, h) in [70.0, 120.0, 210.0, 130.0, 240.0, 170.0, 230.0, 110.0, 60.0].into_iter().enumerate() {
            g.rect_filled(Rect::from_center_size(pos2(120.0 + 98.0 * i as f32, 810.0), Vec2::new(50.0, h)), 25.0, Color32::from_rgb(86, 170, 255));
        }
    });
    tex.set(&out.textures_delta);
    paint(&mut c, &tex, &ctx.tessellate(out.shapes, 1.0), 1.0);
    // Round corners, see-through outside.
    let img = image::RgbaImage::from_fn(N as u32, N as u32, |x, y| {
        let [r, g, b] = c.get(x as usize, y as usize);
        let d = |v: u32| ((v as f32 + 0.5 - N / 2.0).abs() - (N / 2.0 - 190.0)).max(0.0);
        image::Rgba([r, g, b, ((190.5 - d(x).hypot(d(y))).clamp(0.0, 1.0) * 255.0) as u8])
    });
    let mut pngs = vec![];
    for s in [16u32, 20, 24, 32, 40, 48, 64, 256] {
        let small = image::imageops::resize(&img, s, s, image::imageops::FilterType::Triangle);
        let mut b = std::io::Cursor::new(vec![]);
        small.write_to(&mut b, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        pngs.push((s, b.into_inner()));
    }
    let mut ico = vec![0, 0, 1, 0, pngs.len() as u8, 0];
    let mut from = 6 + 16 * pngs.len();
    for (s, b) in &pngs {
        ico.extend([*s as u8, *s as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((b.len() as u32).to_le_bytes());
        ico.extend((from as u32).to_le_bytes());
        from += b.len();
    }
    pngs.iter().for_each(|p| ico.extend(&p.1));
    std::fs::write(format!("{folder}/icon_256.png"), &pngs.last().unwrap().1).and_then(|_| std::fs::write(format!("{folder}/app.ico"), ico)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every window and page, simple and full, small and big letters, down to the smallest window: it must draw.
    #[test]
    fn every_page_draws() {
        std::thread::scope(|s| {
            for dialog in ["", "settings", "save", "about", "effect:Equalizer", "effect:Hiss", "effect:SplitParts", "record", "toolbar"] {
                s.spawn(move || {
                    for (full, letters, size) in [(false, 1.0, [1280.0, 800.0]), (true, 1.4, [860.0, 600.0])] {
                        for start in [true, false] {
                            let o = StartOptions { demo: !start, full: Some(full), letters: Some(letters), dialog: dialog.into(), test: true, ..Default::default() };
                            let (c, _) = draw(o, size, 1.0, vec![]);
                            assert!(c.px.iter().collect::<std::collections::HashSet<_>>().len() > 20, "empty page: {dialog}");
                        }
                    }
                });
            }
        });
    }
}
