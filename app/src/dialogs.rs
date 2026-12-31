//! The windows on top: effect, save, record, settings, about.

use crate::app::{ok_button, ready, App, Dialog};
use crate::effects;
use crate::files::Format;
use crate::record::{Kind, Recorder};
use std::sync::atomic::Ordering::Relaxed;
use crate::theme::{self, mono, reg, semibold, Palette};
use crate::widgets::row;
use crate::{icons, meter, picture, toolbar, NAME};
use eframe::egui::{self, vec2, Align, Layout, RichText, Ui};

/// Name, what it is, what for, and how it is made; None: not yet.
pub const FORMATS: [(&str, &str, &str, Option<(Format, &str)>); 7] = [
    ("MP3", "Small, plays everywhere", "The best choice for sending or a phone", Some((Format::Mp3, "mp3"))),
    ("WAV", "Full quality, large", "Best while you are still working on it", Some((Format::Wav, "wav"))),
    ("FLAC", "Full quality, about half the size", "Best for keeping music", Some((Format::Flac, "flac"))),
    ("AIFF", "Full quality, large", "For older Mac programs", Some((Format::Aiff, "aiff"))),
    ("M4A", "Small, for Apple devices", "Not ready yet", None),
    ("OGG", "Small and free", "Not ready yet", None),
    ("OPUS", "Smallest, for speech", "Not ready yet", None),
];

fn window(ctx: &egui::Context, p: &Palette, icon: &str, title: &str, width: f32, body: impl FnOnce(&mut Ui)) -> bool {
    let room = ctx.content_rect();
    let r = egui::Modal::new(egui::Id::new("dialog")).frame(egui::Frame::new().fill(p.card).stroke(egui::Stroke::new(1.0_f32, p.border_strong)).corner_radius(10.0).inner_margin(16.0)).show(ctx, |ui| {
        ui.set_width(width.min(room.width() - 60.0));
        ui.label(RichText::new(format!("{icon}  {title}")).font(semibold(18.0)));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(room.height() - 130.0).min_scrolled_height(room.height() - 130.0).show(ui, body);
    });
    r.should_close()
}

pub fn show(a: &mut App, ctx: &egui::Context, p: &Palette) {
    if let Some(j) = &a.job {
        let done = j.progress.done.load(Relaxed);
        egui::Modal::new(egui::Id::new("job")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(&j.what).font(semibold(16.0)));
            ui.add_space(6.0);
            if (1..=1000).contains(&done) {
                ui.add(egui::ProgressBar::new(done as f32 / 1000.0).show_percentage());
            } else {
                ui.horizontal(|ui| { ui.spinner(); ui.label("Please wait…") });
            }
            ui.add_space(6.0);
            if done > 0 && ui.button("Stop").clicked() {
                j.progress.cancel.store(true, Relaxed);
            }
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
        return;
    }
    let mut d = std::mem::take(&mut a.dialog);
    let mut keep = true;
    let mut next_save = false;
    if !matches!(d, Dialog::Record) {
        a.rec = None;
    }
    let outside = match &mut d {
        Dialog::None => return,
        Dialog::Effect { kind, values, after } => {
            let e = effects::get(*kind);
            let title = if a.set.full { e.studio } else { e.name };
            window(ctx, p, e.icon, title, 520.0, |ui| {
                ui.label(RichText::new(e.what).font(reg(13.5)).color(p.text_muted));
                ui.add_space(8.0);
                if e.ai {
                    ui.label("This needs a small AI model. It is an optional download, and it is switched off until you allow it in Settings.");
                    ui.add_space(6.0);
                    ui.checkbox(&mut a.set.ai, "Allow AI tools");
                    ui.label(RichText::new("The download itself comes in a later version.").color(p.caution));
                } else {
                    if !e.presets.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            for (name, v) in e.presets {
                                if ui.add(egui::Button::selectable(values == v, RichText::new(*name).font(semibold(13.0))).min_size(vec2(0.0, 30.0))).clicked() {
                                    *values = v.to_vec();
                                }
                            }
                        });
                        ui.add_space(8.0);
                    }
                    egui::Grid::new("knobs").num_columns(2).spacing(vec2(16.0, 10.0)).show(ui, |ui| {
                        for (k, v) in e.knobs.iter().zip(values.iter_mut()) {
                            ui.add(egui::Label::new(RichText::new(if a.set.full { k.studio } else { k.name }).font(semibold(13.0))).extend()).on_hover_text(if a.set.full { k.name } else { k.studio });
                            ui.spacing_mut().slider_width = 230.0;
                            ui.add(egui::Slider::new(v, k.from..=k.to).suffix(format!(" {}", k.unit)).max_decimals(1).trailing_fill(true));
                            ui.end_row();
                        }
                    });
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if !e.ai {
                        ui.label("Listen:");
                        for (v, t) in [(false, "Before"), (true, "After")] {
                            if ui.selectable_label(*after == v, format!("{}  {t}", icons::HEADPHONES)).clicked() {
                                *after = v;
                                a.note = "Listening before and after comes in the next step.".into();
                            }
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !e.ai {
                            let on = ready(*kind) && !a.docs.is_empty();
                            if ok_button(ui, p, on, "Do it") {
                                a.apply(*kind, values);
                                keep = false;
                            }
                        }
                        if ui.button(if e.ai { "Close" } else { "Cancel" }).clicked() {
                            keep = false;
                        }
                    });
                });
                if !e.ai && !ready(*kind) {
                    ui.label(RichText::new("This one is only a picture so far; it starts working in a next step.").color(p.caution));
                }
            })
        }
        Dialog::Save => window(ctx, p, icons::SAVE, "Save", 540.0, |ui| {
            ui.label(RichText::new("What is it for?").color(p.text_muted));
            for (i, (n, what, best, how)) in FORMATS.iter().enumerate() {
                let mark = if a.format == i { icons::CHECK_CIRCLE } else { icons::FILE_MUSIC };
                if row(ui, p, mark, if a.format == i { p.good } else { p.text_muted }, &format!("{n}: {what}"), best, how.is_some()).clicked() {
                    a.format = i;
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ok_button(ui, p, FORMATS[a.format].3.is_some() && !a.docs.is_empty(), "Save…") && let Some((f, end)) = FORMATS[a.format].3 {
                        a.ask_save(ctx, f, end);
                        keep = false;
                    }
                    if ui.button("Cancel").clicked() { keep = false }
                });
            });
        }),
        Dialog::Record => {
            let test = a.testing();
            let r = a.rec.get_or_insert_with(|| if test { Recorder::demo() } else { Recorder::new() });
            r.step(if test { 0.0 } else { ctx.input(|i| i.stable_dt).min(0.1) });
            ctx.request_repaint();
            let mut done = false;
            let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            // A click beside the window does not close this one: too easy to lose the choice.
            let closed = esc & window(ctx, p, icons::MIC, "Record", 620.0, |ui| record(ui, p, r, &mut keep, &mut done));
            let running = r.since.is_some();
            if done {
                a.recorded(ctx);
                keep = false;
            } else if !running && (closed || !keep) {
                a.rec = None;
            }
            closed && !running
        }
        Dialog::Toolbar { row } => window(ctx, p, icons::PENCIL, "Customise the toolbar", 560.0, |ui| bar(a, ui, p, row, &mut keep)),
        Dialog::Leave { quit } => window(ctx, p, icons::WARNING, "Not saved yet", 460.0, |ui| {
            let names: Vec<&str> = if *quit { a.docs.iter().filter(|d| d.changed).map(|d| d.name.as_str()).collect() } else { vec![&a.docs[a.now].name] };
            ui.label(format!("Your changes are lost if you close now: {}", names.join(", ")));
            ui.add_space(10.0);
            let (mut save, mut drop) = (false, false);
            ui.horizontal(|ui| {
                drop = ui.button(RichText::new("Close without saving").color(p.bad)).clicked();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    save = !*quit && ok_button(ui, p, true, "Save…");
                    if ui.button(if *quit { "Go back and save" } else { "Cancel" }).clicked() { keep = false }
                });
            });
            if drop {
                a.leave(ctx, *quit);
                keep = false;
            }
            next_save = save;
        }),
        Dialog::About => window(ctx, p, icons::INFO, NAME, 460.0, |ui| {
            ui.label(format!("Version {}. Free software under the GNU GPL, version 3.", env!("CARGO_PKG_VERSION")));
            ui.label("Everything happens on this computer. Nothing is sent away.");
            ui.add_space(6.0);
            ui.label(RichText::new("Letters: Inter, Atkinson Hyperlegible and JetBrains Mono (SIL Open Font License). Icons: Tabler Icons (MIT).").color(p.text_muted));
            ui.add_space(8.0);
            ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("Close").clicked() { keep = false }));
        }),
        Dialog::Settings => window(ctx, p, icons::SETTINGS, "Settings", 600.0, |ui| settings(a, ui, p, &mut keep)),
    };
    if next_save {
        a.dialog = Dialog::Save;
    } else if keep && !outside {
        a.dialog = d;
    }
}

/// Which buttons, and in what order.
fn bar(a: &mut App, ui: &mut Ui, p: &Palette, row: &mut usize, keep: &mut bool) {
    ui.label("For the full view. Tick what you want to see. Drag a line up or down, or use the arrows, to change the order.");
    ui.horizontal(|ui| {
        ui.selectable_value(row, 0, RichText::new("Tools").font(semibold(13.0)));
        ui.selectable_value(row, 1, RichText::new("Effects").font(semibold(13.0)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Close").clicked() {
                *keep = false;
            }
            if ui.button("Back to the usual ones").clicked() {
                if *row == 0 { a.set.tools.clear() } else { a.set.effects.clear() }
            }
        });
    });
    let own = if *row == 0 { &a.set.tools } else { &a.set.effects };
    let mut v = if own.is_empty() { toolbar::usual(*row) } else { own.clone() };
    let before = v.clone();
    ui.separator();
    let (mut shift, mut out) = (None, None);
    egui::ScrollArea::vertical().id_salt("bar").max_height(ui.ctx().content_rect().height() - 330.0).min_scrolled_height(120.0).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (i, id) in v.iter().enumerate() {
            let (icon, name) = toolbar::show(*row, id);
            let r = ui.horizontal(|ui| {
                ui.set_min_width(ui.available_width());
                let mut on = true;
                if ui.checkbox(&mut on, "").on_hover_text("Take it off the toolbar").changed() {
                    out = Some(i);
                }
                if crate::widgets::icon(ui, p, icons::UP, p.text_muted, 20.0, i > 0, "Up").clicked() {
                    shift = Some((i, i - 1));
                }
                if crate::widgets::icon(ui, p, icons::DOWN, p.text_muted, 20.0, i + 1 < v.len(), "Down").clicked() {
                    shift = Some((i, i + 2));
                }
                ui.dnd_drag_source(egui::Id::new(("bar", *row, i)), i, |ui| {
                    let t = if id == toolbar::GAP { "· · ·  gap  · · ·".to_string() } else { format!("{icon}  {name}") };
                    ui.add(egui::Label::new(RichText::new(t).font(reg(13.5)).color(if id == toolbar::GAP { p.text_faint } else { p.text })).selectable(false));
                });
            }).response;
            // A line shows where the dragged button would go.
            let r = ui.interact(r.rect, egui::Id::new(("bar row", *row, i)), egui::Sense::hover());
            if let Some(at) = ui.input(|i| i.pointer.hover_pos()) && r.dnd_hover_payload::<usize>().is_some() {
                let low = at.y > r.rect.center().y;
                ui.painter().hline(r.rect.x_range(), if low { r.rect.bottom() } else { r.rect.top() }, egui::Stroke::new(2.0_f32, p.accent));
                if let Some(from) = r.dnd_release_payload::<usize>() {
                    shift = Some((*from, if low { i + 1 } else { i }));
                }
            }
        }
    });
    ui.separator();
    ui.label(RichText::new("Not on the toolbar").font(semibold(13.0)));
    let mut add = None;
    ui.horizontal_wrapped(|ui| {
        for id in toolbar::every(*row).into_iter().filter(|id| !v.contains(id)).chain([toolbar::GAP.to_string()]) {
            let (icon, name) = toolbar::show(*row, &id);
            if ui.button(format!("{}  {icon} {name}", icons::PLUS)).clicked() {
                add = Some(id);
            }
        }
    });
    if let Some((from, to)) = shift {
        toolbar::shift(&mut v, from, to);
    }
    if let Some(i) = out && v.len() > 1 {
        v.remove(i);
    }
    v.extend(add);
    if v != before {
        if *row == 0 { a.set.tools = v } else { a.set.effects = v }
    }
}

/// Which sound to record: every source with its loudness right now.
fn record(ui: &mut Ui, p: &Palette, r: &mut Recorder, keep: &mut bool, done: &mut bool) {
    let running = r.since;
    if running.is_none() {
        ui.label("What do you want to record? The bar that moves is the one with sound. You can tick more than one.");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if let Some(t) = r.finding {
                ui.spinner();
                ui.label(RichText::new(format!("Play the sound or speak now… {:.0}", (5.0 - t.elapsed().as_secs_f32()).max(0.0).ceil())).font(semibold(14.0)));
            } else {
                if ui.button(format!("{}  Find it for me", icons::EAR)).on_hover_text("Listens for five seconds and ticks the source with sound").clicked() {
                    r.find();
                }
                if ui.button("Look for devices again").on_hover_text("After plugging something in").clicked() {
                    r.scan();
                }
            }
        });
        if !r.found.is_empty() {
            ui.label(RichText::new(&r.found).color(p.caution));
        }
    }
    let groups: [(&str, &str, fn(&Kind) -> bool); 3] = [
        ("One program: browser, game, player", icons::MUSIC, |k| matches!(k, Kind::Program(_))),
        ("Everything the computer plays", icons::LOUDER, |k| *k == Kind::Speakers),
        ("Microphones and line in", icons::MIC, |k| *k == Kind::Mic),
    ];
    for (title, icon, is) in groups {
        let any = r.list.iter().any(|s| is(&s.kind));
        if running.is_some() && !r.list.iter().any(|s| is(&s.kind) && s.chosen) || !any && !cfg!(windows) && icon == icons::MUSIC {
            continue;
        }
        ui.add_space(6.0);
        ui.label(RichText::new(format!("{icon}  {title}")).font(semibold(13.5)).color(p.accent));
        if !any {
            ui.label(RichText::new(if icon == icons::MUSIC { "No program plays sound at the moment. Start it, and it appears here." } else { "None found." }).color(p.text_muted));
        }
        for s in r.list.iter_mut().filter(|s| is(&s.kind) && (running.is_none() || s.chosen)) {
            ui.horizontal(|ui| {
                let on = running.is_none() && s.problem.is_none();
                ui.add_enabled_ui(on, |ui| ui.allocate_ui_with_layout(vec2(330.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(330.0);
                    ui.add(egui::Checkbox::new(&mut s.chosen, RichText::new(&s.name).font(semibold(13.0))));
                })).response.on_hover_text(&s.sub);
                if let Some(e) = &s.problem {
                    ui.add(egui::Label::new(RichText::new(e).font(reg(11.5)).color(p.caution)).wrap());
                } else {
                    let (b, _) = ui.allocate_exact_size(vec2(150.0, 12.0), egui::Sense::hover());
                    picture::level_bar(ui, b, [s.level; 2], [0.0; 2], p);
                    if s.level >= 0.99 {
                        ui.label(RichText::new("too loud").color(p.bad));
                    } else if s.quiet < 1.5 {
                        ui.label(RichText::new("sound here").color(p.good));
                    }
                }
            });
        }
    }
    ui.add_space(8.0);
    let n = r.list.iter().filter(|s| s.chosen && s.problem.is_none()).count();
    let has = |f: fn(&Kind) -> bool| r.list.iter().any(|s| s.chosen && f(&s.kind));
    if running.is_none() && n > 1 {
        ui.radio_value(&mut r.separate, false, "Mix everything into one sound");
        ui.radio_value(&mut r.separate, true, "Keep a separate sound for each source");
    }
    let (program, speakers, mic) = (has(|k| matches!(k, Kind::Program(_))), has(|k| *k == Kind::Speakers), has(|k| *k == Kind::Mic));
    let hint = if program && speakers && !r.separate { "The program is in \"everything\" already: it will be in the recording twice." }
        else if mic && (program || speakers) { "Use headphones, or the microphone hears the speakers as well." } else { "" };
    if !hint.is_empty() {
        ui.label(RichText::new(hint).color(p.caution));
    }
    ui.horizontal(|ui| {
        let t = running.map_or(0.0, |t| t.elapsed().as_secs_f64());
        if running.is_some() {
            if ui.add(egui::Button::new(RichText::new(format!("{}  Stop", icons::STOP)).font(semibold(18.0)).color(egui::Color32::WHITE)).fill(p.bad).min_size(vec2(150.0, 46.0))).clicked() {
                *done = true;
            }
        } else if ui.add_enabled(n > 0, egui::Button::new(RichText::new(format!("{}  Record", icons::RECORD)).font(semibold(18.0)).color(p.bad)).min_size(vec2(150.0, 46.0))).clicked() {
            r.start();
        }
        ui.label(RichText::new(format!("{:0>7}", picture::clock(t, 1))).font(mono(24.0)));
        if running.is_none() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("Close").clicked() { *keep = false });
        }
    });
    ui.label(RichText::new("The microphones listen only while this window is open. Nothing is kept until you press Record.").font(reg(11.5)).color(p.text_muted));
}

fn settings(a: &mut App, ui: &mut Ui, p: &Palette, keep: &mut bool) {
    let s = &mut a.set;
    let title = |ui: &mut Ui, t: &str| { ui.add_space(8.0); ui.label(RichText::new(t).font(semibold(14.0)).color(p.accent)) };
    title(ui, "Colours");
    ui.horizontal_wrapped(|ui| {
        for (id, name) in theme::THEMES {
            let (c, w) = (theme::palette(id), theme::wave(id));
            let (r, q) = ui.allocate_exact_size(vec2(92.0, 58.0), egui::Sense::click());
            let on = s.theme == id;
            let g = ui.painter();
            g.rect(r, 6.0, c.panel, egui::Stroke::new(if on { 2.5_f32 } else { 1.0 }, if on { p.accent } else { p.border_strong }), egui::StrokeKind::Inside);
            let b = egui::Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(80.0, 28.0));
            g.rect_filled(b, 2.0, w.bg);
            g.rect_filled(egui::Rect::from_min_size(b.min + vec2(24.0, 0.0), vec2(36.0, 28.0)), 0.0, w.select);
            for i in 0..38 {
                let h = 2.0 + 5.0 * ((i as f32 * 0.9).sin() * (i as f32 * 0.31).cos()).abs();
                let inside = (12..30).contains(&i);
                for (y, l, d) in [(8.0, w.left, w.left_dim), (20.0, w.right, w.right_dim)] {
                    let x = b.left() + 2.0 + i as f32 * 2.0;
                    g.line_segment([egui::pos2(x, b.top() + y - h), egui::pos2(x, b.top() + y + h)], egui::Stroke::new(1.4_f32, if inside { l } else { d }));
                }
            }
            g.text(egui::pos2(r.center().x, r.bottom() - 11.0), egui::Align2::CENTER_CENTER, name, reg(11.0), c.text);
            if q.clicked() { s.theme = id.into() }
        }
    });
    title(ui, "Letters");
    ui.horizontal_wrapped(|ui| {
        for (id, name, what) in theme::FACES {
            if ui.add(egui::Button::selectable(s.face == id, RichText::new(name).font(theme::sample(id, 15.0))).min_size(vec2(120.0, 32.0))).on_hover_text(what).clicked() {
                s.face = id.into();
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Text size");
        for (v, t) in [(0.9, "Small"), (1.0, "Normal"), (1.2, "Large"), (1.4, "Very large")] {
            if ui.selectable_label((s.letters - v).abs() < 0.01, t).clicked() { s.letters = v }
        }
        ui.add_space(14.0);
        ui.label("Whole window");
        for v in [0.85, 1.0, 1.15, 1.3, 1.5] {
            if ui.selectable_label((s.zoom - v).abs() < 0.01, format!("{:.0} %", v * 100.0)).clicked() { s.zoom = v }
        }
    });
    title(ui, "Needle meters");
    ui.horizontal_wrapped(|ui| {
        for (id, name) in meter::LAMPS {
            if ui.selectable_label(s.lamp == id, name).clicked() { s.lamp = id.into() }
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Picture beside them");
        for (id, name) in picture::VISUALS {
            if ui.selectable_label(s.visual == id, name).clicked() { s.visual = id.into() }
        }
    });
    title(ui, "How much to show");
    ui.radio_value(&mut s.full, false, "Simple: a few big buttons in plain words");
    ui.radio_value(&mut s.full, true, "Full: every tool, with studio names");
    title(ui, "AI tools");
    ui.checkbox(&mut s.ai, "Allow AI tools (optional downloads; they run on this computer only)");
    ui.add_space(8.0);
    ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("Close").clicked() { *keep = false }));
}
