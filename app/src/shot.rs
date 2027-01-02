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

#[cfg(test)]
mod tests {
    use super::*;

    /// With the mouse, as a user does it: move the edge of a piece, cut one in two, join them again.
    #[test]
    fn splitting_by_mouse() {
        let b = |x: f32, y: f32, pressed| vec![egui::Event::PointerMoved(Pos2::new(x, y)), egui::Event::PointerButton { pos: Pos2::new(x, y), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
        let to = |x: f32, y: f32| vec![egui::Event::PointerMoved(Pos2::new(x, y))];
        let run = |ev| {
            let o = StartOptions { demo: true, full: Some(false), letters: Some(1.0), dialog: "split".into(), test: true, ..Default::default() };
            let (_, a) = draw(o, [1280.0, 900.0], 1.0, ev);
            let crate::app::Dialog::Split(s) = a.dialog else { panic!("the window is gone") };
            s.list.iter().map(|p| (p.at.start as f32 / s.sound.rate as f32, p.at.end as f32 / s.sound.rate as f32)).collect::<Vec<_>>()
        };
        let old = run(vec![]);
        // A second is about 15.6 points wide: 62 points to the left, 4 seconds; but it stops at its neighbour.
        let drag = run(vec![to(455.0, 220.0), b(455.0, 220.0, true), to(440.0, 220.0), to(430.0, 220.0), b(430.0, 220.0, false), vec![]]);
        assert!((old[1].0 - drag[1].0 - 1.6).abs() < 0.15 && old[1].1 == drag[1].1, "{old:?} {drag:?}");
        let far = run(vec![to(455.0, 220.0), b(455.0, 220.0, true), to(440.0, 220.0), to(300.0, 220.0), b(300.0, 220.0, false), vec![]]);
        assert_eq!(far[1].0, old[0].1);
        // Click into the first piece, then the button for cutting; afterwards the same place is no longer inside a piece.
        let cut = [click([256.0, 220.0]), click([785.0, 150.0])].concat();
        let two = run(cut.clone());
        assert_eq!(two.len(), 4);
        assert!((two[0].1 - 10.0).abs() < 0.2 && two[0].1 == two[1].0);
        // A click beside the window does not throw the work away.
        assert_eq!(run([cut, click([20.0, 500.0])].concat()).len(), 4);
    }

    /// Every window and page, simple and full, small and big letters, down to the smallest window: it must draw.
    #[test]
    fn every_page_draws() {
        std::thread::scope(|s| {
            for dialog in ["", "welcome", "settings", "save", "about", "effect:Equalizer", "effect:Hiss", "effect:SplitParts", "record", "recording", "toolbar", "raw", "tags", "marks", "rescue", "record-options", "split"] {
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

    /// In the list of songs the same button starts and stops.
    #[test]
    fn listening_to_a_song_starts_and_stops() {
        use crate::app::Dialog;
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, StartOptions { demo: true, full: Some(false), letters: Some(1.0), dialog: "split".into(), test: true, ..Default::default() });
        let mut run = |events: Vec<Vec<egui::Event>>| {
            for ev in events {
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0))), events: ev, max_texture_side: Some(8192), focused: true, ..Default::default() };
                let _ = ctx.run(raw, |ctx| a.frame(ctx));
            }
            let Dialog::Split(s) = &a.dialog else { panic!("the window is gone") };
            s.heard.map(|h| (h.0, h.1))
        };
        assert_eq!(run(vec![vec![]; 6]), None);
        let place = |last: bool| ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(("listen at", last)))).expect("no button").center();
        assert_eq!(run(click(place(false).into())), Some((Some(1), false)));
        assert_eq!(run(click(place(true).into())), Some((Some(1), true)));
        assert_eq!(run(click(place(true).into())), None);
        assert_eq!(run(click(place(false).into())), Some((Some(1), false)));
        assert_eq!(run(click(place(false).into())), None);
    }

    /// A number typed for the first song, and three digits, show up in the file names.
    #[test]
    fn first_number_is_typed() {
        use crate::app::Dialog;
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, StartOptions { demo: true, full: Some(false), letters: Some(1.0), dialog: "split".into(), test: true, ..Default::default() });
        let mut run = |events: Vec<Vec<egui::Event>>| {
            for ev in events {
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 1000.0))), events: ev, max_texture_side: Some(8192), focused: true, ..Default::default() };
                let _ = ctx.run(raw, |ctx| a.frame(ctx));
            }
            let Dialog::Split(s) = &a.dialog else { panic!("the window is gone") };
            crate::split::file_names(&a.set.split, &s.labels())
        };
        assert!(run(vec![vec![]; 6])[0].starts_with("01 - "));
        let place = |n: &str| ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(n))).expect("not there").center();
        let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        run(click(place("first number").into()));
        run(vec![vec![], vec![egui::Event::Text("12".into())], vec![key(egui::Key::Enter, true)], vec![key(egui::Key::Enter, false)], vec![]]);
        let l = run(click(place("three digits").into()));
        assert!(l[0].starts_with("012 - ") && l[2].starts_with("014 - "), "{l:?}");
    }

    /// Every window has an X at its top right that goes back to the main page; a running recording must be stopped first.
    #[test]
    fn every_window_has_an_x() {
        use crate::app::Dialog;
        for (dialog, goes) in [("record", true), ("recording", false), ("split", true), ("marks", true), ("save", true), ("settings", true), ("convert", true), ("tags", true), ("about", true), ("effect:Hiss", true)] {
            let ctx = egui::Context::default();
            let mut a = App::new(&ctx, StartOptions { demo: true, full: Some(false), letters: Some(1.0), dialog: dialog.into(), test: true, ..Default::default() });
            let mut run = |events: Vec<Vec<egui::Event>>| for ev in events {
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0))), events: ev, max_texture_side: Some(8192), focused: true, ..Default::default() };
                let _ = ctx.run(raw, |ctx| a.frame(ctx));
            };
            run(vec![vec![]; 6]);
            let at: Rect = ctx.data(|d| d.get_temp(egui::Id::new("cross at"))).expect("no X");
            assert!(at.width() > 20.0 && at.center().x > 640.0 && at.max.x < 1280.0 && at.min.y > 0.0, "{dialog}: {at:?}");
            run(click(at.center().into()));
            assert_eq!(matches!(a.dialog, Dialog::None), goes, "{dialog}");
        }
    }
}
