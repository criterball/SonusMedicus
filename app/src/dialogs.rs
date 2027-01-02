//! The windows on top: effect, save, record, settings, about.

use crate::app::{ok_button, App, Dialog};
use crate::effects;
use crate::old::KINDS;
use crate::save::{Format, Options, M4A_RATES, MP3_RATES, OPUS_RATES, RATES};
use crate::record::{Kind, Recorder};
use std::sync::atomic::Ordering::Relaxed;
use crate::theme::{self, mono, reg, semibold, Palette};
use crate::widgets::row;
use crate::{icons, meter, picture, rising, toolbar, NAME};
use eframe::egui::{self, vec2, Align, Layout, RichText, Ui};

/// What every AI download must keep to.
const AI_PROMISE: &str = "Nothing is downloaded by itself. You first see how big it is and where it comes from, then the progress. It is kept in this program's own folder (SonusMedicusData) and nowhere else.";

/// Kind, ending, name, what it is, what for.
pub const FORMATS: [(Format, &str, &str, &str, &str); 7] = [
    (Format::Mp3, "mp3", "MP3", "small, plays everywhere", "The best choice for sending or a phone"),
    (Format::Wav, "wav", "WAV", "full quality, large", "Best while you are still working on it"),
    (Format::Flac, "flac", "FLAC", "full quality, smaller", "Best for keeping music"),
    (Format::M4a, "m4a", "M4A", "small, for Apple devices", "A little better than MP3 at the same size"),
    (Format::Ogg, "ogg", "OGG", "small and free", "For games and free programs"),
    (Format::Opus, "opus", "OPUS", "smallest", "For speech and the internet"),
    (Format::Aiff, "aiff", "AIFF", "full quality, large", "For older Mac programs"),
];

/// One line of options: a name and a list to choose from.
fn pick<T: PartialEq + Copy>(ui: &mut Ui, name: &str, hint: &str, v: &mut T, list: &[(T, String)]) {
    ui.label(RichText::new(name).font(semibold(13.0))).on_hover_text(hint);
    let now = list.iter().find(|x| x.0 == *v).map_or(String::new(), |x| x.1.clone());
    egui::ComboBox::from_id_salt(name).selected_text(now).width(235.0).height(330.0).show_ui(ui, |ui| for (x, t) in list {
        ui.selectable_value(v, *x, t);
    });
    ui.end_row();
}

/// `s`: the sound that will be saved; None: many different ones.
fn save_options(ui: &mut Ui, p: &Palette, o: &mut Options, s: Option<&crate::sound::Sound>) {
    let named = |l: &[(u32, &str)]| l.iter().map(|x| (x.0, x.1.to_string())).collect::<Vec<_>>();
    let kbps = |l: &[u32]| l.iter().map(|x| (*x, format!("{x} kbit/s"))).collect::<Vec<_>>();
    egui::Grid::new("save options").striped(false).num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
        let bits = [(16, "16 bit, as on a CD"), (24, "24 bit, for studios")];
        match o.format {
            Format::Mp3 => {
                pick(ui, "Size", "Constant: every second is the same size. Variable: difficult moments get more.", &mut o.mp3_variable, &[(false, "Constant".into()), (true, "Variable".into())]);
                if o.mp3_variable {
                    let l = [(0, "Best, about 245 kbit/s"), (1, "About 225 kbit/s"), (2, "Very good, about 190 kbit/s"), (3, "About 175 kbit/s"), (4, "Good, about 165 kbit/s"), (5, "About 130 kbit/s"), (6, "About 115 kbit/s"), (7, "About 100 kbit/s"), (8, "About 85 kbit/s"), (9, "Smallest, about 65 kbit/s")];
                    pick(ui, "Quality", "", &mut o.mp3_quality, &named(&l));
                } else {
                    let l: Vec<_> = MP3_RATES.iter().map(|r| (*r, format!("{r} kbit/s{}", match r { 320 => ", best", 256 => ", excellent", 192 => ", very good", 128 => ", small", 64 => ", speech", _ => "" }))).collect();
                    pick(ui, "Quality", "More kbit/s: better sound, larger file", &mut o.mp3_rate, &l);
                }
                pick(ui, "Stereo", "Joint: left and right share what they have in common; better in nearly every case.", &mut o.mp3_joint, &[(true, "Joint (usual)".into()), (false, "Left and right apart".into())]);
            }
            Format::Wav => pick(ui, "Fineness", "", &mut o.wav_bits, &named(&[(8, "8 bit, for very old programs"), bits[0], bits[1], (32, "32 bit float, for more editing")])),
            Format::Flac => {
                pick(ui, "Fineness", "", &mut o.flac_bits, &named(&bits));
                pick(ui, "Work", "The sound is exactly the same either way.", &mut o.flac_effort, &named(&[(1, "Small file"), (0, "Quick, a bit larger")]));
            }
            Format::Aiff => pick(ui, "Fineness", "", &mut o.aiff_bits, &named(&bits)),
            Format::M4a => pick(ui, "Quality", "", &mut o.m4a_rate, &kbps(&M4A_RATES)),
            Format::Ogg => {
                ui.label(RichText::new("Quality").font(semibold(13.0))).on_hover_text("-1 is the smallest, 10 the best; 6 is very good");
                ui.spacing_mut().slider_width = 180.0;
                ui.add(egui::Slider::new(&mut o.ogg_quality, -1.0..=10.0).max_decimals(1).trailing_fill(true));
                ui.end_row();
            }
            Format::Opus => {
                pick(ui, "Quality", "96 is very good for music, 32 for speech", &mut o.opus_rate, &kbps(&OPUS_RATES));
                pick(ui, "Made for", "", &mut o.opus_for, &named(&[(0, "Music and everything"), (1, "Speech"), (2, "Shortest delay")]));
                pick(ui, "Size", "", &mut o.opus_way, &named(&[(0, "Variable (usual)"), (1, "Nearly even"), (2, "Even")]));
            }
        }
        let real = o.final_rate(s.map_or(44100, |s| s.rate));
        let mut l = vec![(0, s.map_or("As it is".into(), |s| format!("As it is ({} Hz)", Options { rate: 0, ..o.clone() }.final_rate(s.rate))))];
        l.extend(RATES.iter().filter(|r| o.can(**r)).map(|r| (*r, format!("{r} Hz{}", match r { 8000 => ", telephone", 44100 => ", CD", 48000 => ", film", _ => "" }))));
        if o.rate != 0 && !o.can(o.rate) {
            l.push((o.rate, format!("{} Hz becomes {real} Hz", o.rate)));
        }
        pick(ui, "Sample rate", "How many times a second the sound is measured", &mut o.rate, &l);
        pick(ui, "Channels", "", &mut o.channels, &[(0, s.map_or("As it is".into(), |s| format!("As it is ({})", match s.ch.len() { 1 => "mono".into(), 2 => "stereo".into(), n => format!("{n}") }))), (1, "Mono: one for both ears".into()), (2, "Stereo: left and right".into())]);
    });
    let few = match o.format { Format::Wav => o.wav_bits < 24, Format::Flac => o.flac_bits < 24, Format::Aiff => o.aiff_bits < 24, _ => false };
    if few {
        ui.checkbox(&mut o.dither, "Smooth the steps (dither)").on_hover_text("Very soft noise instead of a scratchy sound in quiet places. A sound that already has this fineness is not touched.");
    }
    if let Some(s) = s && s.ch.len() > 2 && o.final_channels(s.ch.len()) < s.ch.len() {
        ui.label(RichText::new(format!("{} channels are mixed into {}.", s.ch.len(), o.final_channels(s.ch.len()))).color(p.caution));
    }
    ui.add_space(6.0);
    if let Some(b) = s.map(|s| o.size(s) as f64) {
        ui.label(RichText::new(if b >= 1e6 { format!("About {:.1} MB", b / 1e6) } else { format!("About {:.0} KB", (b / 1e3).max(1.0)) }).font(mono(13.0)));
    }
    if ui.button("Back to the usual options").clicked() {
        *o = Options { format: o.format, ..Options::default() };
    }
}

fn window(ctx: &egui::Context, p: &Palette, icon: &str, title: &str, width: f32, body: impl FnOnce(&mut Ui)) -> bool {
    window_above(ctx, p, icon, title, width, 0.0, Some(true), body)
}

/// Whether the X of the window was pressed just now.
fn crossed(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("crossed"))).is_some()
}

/// The same, leaving so much free at the bottom of the program. `cross`: the X at the top; None: there is none, false: not now.
#[allow(clippy::too_many_arguments)]
fn window_above(ctx: &egui::Context, p: &Palette, icon: &str, title: &str, width: f32, free: f32, cross: Option<bool>, body: impl FnOnce(&mut Ui)) -> bool {
    let room = ctx.content_rect();
    let id = egui::Id::new("dialog");
    let high = room.height() - free - if free > 0.0 { 100.0 } else { 130.0 };
    let place = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, -free / 2.0));
    let r = egui::Modal::new(id).area(place).frame(egui::Frame::new().fill(p.card).stroke(egui::Stroke::new(1.0_f32, p.border_strong)).corner_radius(10.0).inner_margin(16.0)).show(ctx, |ui| {
        ui.set_width(width.min(room.width() - 60.0));
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{icon}  {title}")).font(semibold(18.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| if let Some(on) = cross {
                let r = crate::widgets::icon(ui, p, icons::X, p.text, 28.0, on, if on { "Close this window" } else { "Press Stop first" });
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("cross at"), r.rect));
                if r.clicked() { ctx.data_mut(|d| d.insert_temp(egui::Id::new("crossed"), true)) }
            });
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(high).min_scrolled_height(high).show(ui, body);
    });
    r.should_close()
}

const RISK: &str = "Use SonusMedicus at your own risk. Data may be lost, and your computer could be damaged.";
const WHY: &str = "This app was made for its creator's own needs and wants. It had to look half decent, so it got some sexy interface tweaks to keep boring tasks somewhat interesting.";
const DUDES: &str = "So be excellent to each other, and party on, dudes!";

/// Once, before anything else. Only "I agree" leads on.
fn welcome(a: &mut App, ctx: &egui::Context, p: &Palette) {
    window_above(ctx, p, icons::WARNING, "Please read this first", 540.0, 0.0, None, |ui| {
        ui.label(RichText::new(RISK).font(semibold(14.5)).color(p.caution));
        ui.add_space(8.0);
        for t in ["It is shared as it is, without any warranty and without support, and it can contain mistakes.",
            "Keep a backup of every recording and every file that matters to you, and work on copies.",
            "Mind your ears and your speakers: start quietly, above all with effects and headphones.",
            "As far as the law allows, the maker is not responsible for lost data, damage or anything else that happens."] {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").color(p.caution));
                ui.add(egui::Label::new(t).wrap());
            });
        }
        ui.add_space(8.0);
        ui.label(RichText::new(WHY).color(p.text_muted));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("No, close the program").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ok_button(ui, p, true, "I agree, at my own risk") {
                a.welcome = false;
                a.set.agreed = true;
            });
        });
    });
}

pub fn show(a: &mut App, ctx: &egui::Context, p: &Palette) {
    if a.welcome {
        return welcome(a, ctx, p);
    }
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
            let says = j.progress.says.lock().unwrap().clone();
            if !says.is_empty() {
                ui.label(says);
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
        Dialog::Effect { kind, values } => {
            let e = effects::get(*kind);
            let title = if a.set.full { e.studio } else { e.name };
            window(ctx, p, e.icon, title, 520.0, |ui| {
                ui.label(RichText::new(e.what).font(reg(13.5)).color(p.text_muted));
                ui.add_space(8.0);
                let model = match e.kind { _ if !e.ai => None, effects::Kind::SplitParts => Some(&crate::ai::PARTS), _ => Some(&crate::ai::VOICE) };
                let ready = model.is_none_or(|m| a.set.ai && m.here());
                let listens = e.kind != effects::Kind::SplitParts;
                if let Some(m) = model.filter(|_| !ready) {
                    ui.label(format!("This needs the AI model {}, an optional download:", m.name));
                    egui::Grid::new("model").striped(false).num_columns(2).spacing(vec2(12.0, 4.0)).show(ui, |ui| {
                        for (n, v) in [("Size", if m.here() { format!("{}, already here", m.size()) } else { m.size() }), ("From", m.from.into()), ("Licence", m.licence.into()), ("Kept in", if a.testing() { format!("SonusMedicusData/ai/{}", m.file) } else { m.path().map_or(String::new(), |p| p.display().to_string()) })] {
                            ui.label(RichText::new(n).font(semibold(13.0)));
                            ui.add(egui::Label::new(v).wrap());
                            ui.end_row();
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new(AI_PROMISE).font(reg(12.0)).color(p.text_muted));
                    ui.add_space(6.0);
                    ui.checkbox(&mut a.set.ai, "Allow AI tools");
                    if !m.here() && ui.add_enabled(a.set.ai, egui::Button::new(format!("{}  Download {}", icons::DOWNLOAD, m.size())).min_size(vec2(0.0, 32.0))).clicked() {
                        a.get_model(ctx, m);
                    }
                } else if !listens {
                    if values.is_empty() { values.push(0.0) }
                    for (v, t, sub) in [(0.0, "Singer and music", "Two new sounds; together they are exactly the song"), (1.0, "Only the music", "For karaoke"), (2.0, "Only the singer", "The voice alone"), (3.0, "All four parts", "Singer, drums, bass and the other instruments")] {
                        ui.radio_value(&mut values[0], v, RichText::new(t).font(semibold(13.5))).on_hover_text(sub);
                    }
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
                    if ready && listens {
                        ui.label("Listen:");
                        for (v, t) in [(false, "Before"), (true, "After")] {
                            if ui.selectable_label(a.trial.on == Some(v), format!("{}  {t}", icons::HEADPHONES)).on_hover_text("Plays 12 seconds again and again, from the play position. Nothing is changed yet.").clicked() {
                                a.trial.note.clear();
                                a.listen(ctx, *kind, values, v);
                            }
                        }
                        if ui.add_enabled(a.trial.on.is_some(), egui::Button::new(icons::STOP)).on_hover_text("Stop listening").clicked() {
                            a.trial.quiet();
                        }
                        if let Some(v) = a.trial.on {
                            a.listen(ctx, *kind, values, v);
                            if v && a.trial.waiting() { ui.spinner(); }
                            ctx.request_repaint_after(std::time::Duration::from_millis(60));
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ready {
                            if ok_button(ui, p, !a.docs.is_empty(), "Do it") {
                                a.trial.quiet();
                                if listens { a.apply(ctx, *kind, values) } else { a.split_parts(ctx, [crate::ai::Split::SingerAndMusic, crate::ai::Split::Music, crate::ai::Split::Singer, crate::ai::Split::All][values[0] as usize]) }
                                keep = false;
                            }
                        }
                        if ui.button(if ready { "Cancel" } else { "Close" }).clicked() {
                            keep = false;
                        }
                    });
                });
                if a.trial.on.is_some() {
                    ui.add_space(4.0);
                    ui.add(egui::ProgressBar::new(a.trial.at()).desired_height(4.0));
                }
                if !a.trial.note.is_empty() {
                    ui.label(RichText::new(&a.trial.note).font(reg(12.5)).color(p.text_muted));
                }
            })
        }
        Dialog::Save => window(ctx, p, icons::SAVE, "Save", 760.0, |ui| {
            let mut o = a.set.save.clone();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() * 0.5 - 8.0).min(350.0));
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (f, _, n, what, best) in FORMATS {
                        let can = f != Format::M4a || crate::system::m4a();
                        let mark = if o.format == f { icons::CHECK_CIRCLE } else { icons::FILE_MUSIC };
                        if row(ui, p, mark, if o.format == f { p.good } else { p.text_muted }, &format!("{n}: {what}"), best, can).clicked() {
                            o.format = f;
                        }
                    }
                });
                ui.vertical(|ui| if let Some(d) = a.docs.get(a.now) {
                    ui.label(RichText::new("Options").font(semibold(15.0)));
                    ui.label(RichText::new("The usual ones are good; you need not change anything.").font(reg(11.5)).color(p.text_muted));
                    ui.add_space(4.0);
                    save_options(ui, p, &mut o, Some(&d.sound));
                });
            });
            a.set.save = o;
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ok_button(ui, p, !a.docs.is_empty(), "Save…") {
                        let end = FORMATS.iter().find(|f| f.0 == a.set.save.format).unwrap().1;
                        a.ask_save(ctx, end);
                        keep = false;
                    }
                    if ui.button("Cancel").clicked() { keep = false }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| if ui.button(format!("{}  Not finished? Save project", icons::SAVE)).on_hover_text("Full quality, with named markers and your list of songs, to go on another day").clicked() {
                        a.save_project(ctx, false);
                        keep = false;
                    });
                });
            });
        }),
        Dialog::Marks(l) => { window(ctx, p, icons::MARK, "Names of the markers", 560.0, |ui| {
            ui.label(RichText::new("The names go into the project, and into MP3, FLAC, WAV and the other kinds as well. Split into songs takes them as titles.").font(reg(12.5)).color(p.text_muted));
            ui.add_space(6.0);
            let rate = a.docs.get(a.now).map_or(44100, |d| d.sound.rate) as f64;
            let (mut away, mut go) = (None, None);
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 260.0).max(90.0)).show(ui, |ui| egui::Grid::new("marks").num_columns(4).spacing(vec2(10.0, 6.0)).show(ui, |ui| for (i, m) in l.iter_mut().enumerate() {
                ui.label(RichText::new(format!("{}", i + 1)).font(semibold(13.0)));
                if ui.button(RichText::new(picture::clock(m.at as f64 / rate, 1)).font(mono(12.5))).on_hover_text("Put the yellow line there").clicked() { go = Some(m.at) }
                ui.add(egui::TextEdit::singleline(&mut m.name).min_size(vec2(360.0, 0.0)).desired_width(360.0).hint_text(format!("Marker {}", i + 1)));
                if ui.button(icons::TRASH).on_hover_text("Take this marker away").clicked() { away = Some(i) }
                ui.end_row();
            }));
            if let Some(i) = away { l.remove(i); }
            if let (Some(at), Some(d)) = (go, a.docs.get_mut(a.now)) {
                d.look.cursor = at.min(d.sound.len());
                let width = d.look.to - d.look.from;
                if !(d.look.from..d.look.to).contains(&(at as f64)) { d.look.show(at as f64 - width / 2.0, width, d.sound.len()) }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ok_button(ui, p, !a.docs.is_empty(), "OK") {
                    a.set_marks(std::mem::take(l));
                    keep = false;
                }
                if ui.button("Cancel").clicked() { keep = false }
            }));
            });
            // A click beside the window must not throw away the typed names.
            false
        }
        Dialog::Raw { path, how } => {
            let mut go = false;
            let closed = window(ctx, p, icons::HELP, "What is this file?", 520.0, |ui| {
                ui.label(format!("{} does not look like a sound file. It can still be opened as plain samples. This is only right for some old or special files; everything else becomes loud noise.", path.file_name().unwrap_or_default().to_string_lossy()));
                ui.add_space(6.0);
                egui::Grid::new("raw").striped(false).num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
                    pick(ui, "Samples", "How each measured value is written", &mut how.kind, &KINDS.map(|k| (k.0, k.1.to_string())));
                    pick(ui, "Order", "Which half of a number comes first", &mut how.big, &[(false, "Small end first (PC)".into()), (true, "Big end first (Amiga, old Mac, Sun)".into())]);
                    pick(ui, "Sample rate", "Too high and fast? Take a smaller one.", &mut how.rate, &RATES.map(|r| (r, format!("{r} Hz"))));
                    pick(ui, "Channels", "", &mut how.channels, &[(1, "Mono".into()), (2, "Stereo".into())]);
                    ui.label(RichText::new("Leave out").font(semibold(13.0))).on_hover_text("Bytes at the beginning that are not sound");
                    ui.add(egui::DragValue::new(&mut how.skip).range(0..=1_000_000_000).suffix(" bytes"));
                    ui.end_row();
                });
                ui.label(RichText::new("The choices above are the best guess. Turn the volume down before you listen.").color(p.caution));
                ui.add_space(6.0);
                ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    go = ok_button(ui, p, a.job.is_none(), "Open");
                    if ui.button("Cancel").clicked() { keep = false }
                }));
            });
            if go {
                keep = false;
                a.open_raw(ctx, path.clone(), how.clone());
            }
            closed
        }
        Dialog::Record => {
            let test = a.testing();
            let r = a.rec.get_or_insert_with(|| if test { Recorder::demo() } else { Recorder::new() });
            r.step(if test { 0.0 } else { ctx.input(|i| i.stable_dt).min(0.1) }, &mut a.set.record);
            ctx.request_repaint();
            // It may have stopped by itself.
            let mut done = r.since.is_some() && r.ended();
            let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            // What is being recorded, along the bottom of the program.
            let all = ctx.content_rect();
            let strip = (all.height() * 0.2).clamp(110.0, 190.0);
            let area = egui::Rect::from_min_max(egui::pos2(all.left() + 10.0, all.bottom() - strip + 4.0), all.max - vec2(10.0, 8.0));
            let says = if r.waiting() { "Waiting for the first sound…" } else { "The recording appears here while it is made" };
            let q = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("rising")));
            rising::show(&q, area, &r.risings(), if r.since.is_some() { r.seconds() } else { 0.0 }, &r.marks, says, r.paused(), p, &theme::wave(&a.set.theme));
            // A click beside the window does not close this one: too easy to lose the choice.
            let closed = esc & window_above(ctx, p, icons::MIC, "Record", 780.0, strip, Some(r.since.is_none()), |ui| record(ui, p, r, &mut keep, &mut done, &mut a.set.record, &a.set.lamp, &mut a.set.visual));
            let running = r.since.is_some();
            keep &= !crossed(ctx);
            if done {
                a.recorded(ctx);
                keep = false;
            } else if !running && (closed || !keep) {
                a.rec = None;
            }
            closed && !running
        }
        Dialog::Toolbar { row } => window(ctx, p, icons::PENCIL, "Customise the toolbar", 560.0, |ui| bar(a, ui, p, row, &mut keep)),
        Dialog::Rescue(list) => {
            let (mut open, mut drop) = (false, false);
            // Only the buttons close this window: a click beside it must not hide it.
            window(ctx, p, icons::INFO, "A recording was not saved", 500.0, |ui| {
                ui.label("The program ended before these recordings were saved. They are still here:");
                ui.add_space(4.0);
                for (k, secs) in list.iter() {
                    ui.label(RichText::new(format!("{}  {}  {}", icons::MIC, picture::clock(*secs, 0), k.name)).font(semibold(13.5)));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    drop = ui.button(RichText::new("Throw away").color(p.bad)).clicked();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        open = ok_button(ui, p, true, "Open");
                        if ui.button("Ask again next time").clicked() { keep = false }
                    });
                });
            });
            if open || drop {
                keep = false;
                let l: Vec<_> = std::mem::take(list).into_iter().map(|k| k.0).collect();
                if open { a.rescue(ctx, l) } else { l.into_iter().for_each(crate::kept::Kept::delete) }
            }
            false
        }
        Dialog::Split(s) => {
            use crate::split::Want;
            let end = FORMATS.iter().find(|f| f.0 == a.set.save.format).unwrap().1;
            let (mut way, mut o) = (a.set.split.clone(), a.set.save.clone());
            let wave = theme::wave(&a.set.theme);
            let mut want = Want::Nothing;
            let (volume, silent, sound) = (a.volume(), a.testing(), s.sound.clone());
            window(ctx, p, icons::CUT, "Split into songs", 1080.0, |ui| {
                want = crate::split::show(ui, p, &wave, s, &mut way, end, volume, silent, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Kind of file:");
                        for (f, _, n, what, best) in FORMATS {
                            if ui.add_enabled(f != Format::M4a || crate::system::m4a(), egui::Button::selectable(o.format == f, n)).on_hover_text(format!("{what}. {best}")).clicked() { o.format = f }
                        }
                    });
                    egui::CollapsingHeader::new("Quality and other options").show(ui, |ui| save_options(ui, p, &mut o, Some(&sound)));
                });
            });
            (a.set.split, a.set.save) = (way, o);
            if let Some(d) = a.docs.iter_mut().find(|d| d.id == s.id) { d.keep_list(s) }
            match want {
                Want::Nothing => {}
                Want::Folder => a.ask_folder(ctx),
                Want::Save => a.save_pieces(ctx, s),
                Want::Open => { a.open_pieces(s); keep = false }
                Want::Close => keep = false,
                Want::Project => a.save_project(ctx, false),
            }
            // A click beside the window must not throw away the typed titles.
            false
        }
        Dialog::Convert(c) => {
            use crate::convert::Want;
            let (mut o, folder) = (a.set.save.clone(), a.set.convert_to.clone());
            let name = FORMATS.iter().find(|f| f.0 == o.format).unwrap().2;
            let mut want = Want::Nothing;
            window(ctx, p, icons::SWAP, "Convert files", 760.0, |ui| {
                want = crate::convert::show(ui, p, c, folder.as_deref(), name, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Make of them:");
                        for (f, _, n, what, best) in FORMATS {
                            if ui.add_enabled(f != Format::M4a || crate::system::m4a(), egui::Button::selectable(o.format == f, n)).on_hover_text(format!("{what}. {best}")).clicked() { o.format = f }
                        }
                    });
                    egui::CollapsingHeader::new("Quality and other options").show(ui, |ui| save_options(ui, p, &mut o, None));
                });
            });
            if o != a.set.save {
                a.set.save = o;
                c.again();
            }
            match want {
                Want::Nothing => {}
                Want::Files => a.ask_more(ctx, false),
                Want::AddFolder => a.ask_more(ctx, true),
                Want::Folder => a.ask_target(ctx),
                Want::Beside => if a.set.convert_to.take().is_some() { c.again() },
                Want::Go => a.convert(ctx, c.open_ones()),
                Want::Close => keep = false,
            }
            // A click beside the window must not throw away the list.
            false
        }
        Dialog::Tags(t) => window(ctx, p, icons::PENCIL, "Title and artist", 520.0, |ui| {
            ui.label(RichText::new("Players show this. Empty lines are left out.").font(reg(12.5)).color(p.text_muted));
            ui.add_space(6.0);
            egui::Grid::new("tags").striped(false).num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
                for (n, v) in [("Title", &mut t.title), ("Artist", &mut t.artist), ("Album", &mut t.album), ("Artist of the album", &mut t.album_artist), ("Composer", &mut t.composer), ("Year", &mut t.year), ("Number on the album", &mut t.track), ("Kind of music", &mut t.genre)] {
                    let l = ui.label(RichText::new(n).font(semibold(13.0)));
                    ui.add(egui::TextEdit::singleline(v).desired_width(300.0)).labelled_by(l.id);
                    ui.end_row();
                }
                let l = ui.label(RichText::new("Remark").font(semibold(13.0)));
                ui.add(egui::TextEdit::multiline(&mut t.comment).desired_rows(2).desired_width(300.0)).labelled_by(l.id);
                ui.end_row();
                ui.label(RichText::new("Cover picture").font(semibold(13.0)));
                ui.horizontal(|ui| {
                    match &t.cover {
                        Some((k, b)) => ui.label(format!("{}, {} KB", if k == "image/png" { "PNG" } else { "JPEG" }, b.len().div_ceil(1000))),
                        None => ui.label("none"),
                    };
                    if ui.button("Choose…").clicked() { a.ask_cover(ctx) }
                    if t.cover.is_some() && ui.button("Remove").clicked() { t.cover = None }
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ok_button(ui, p, !a.docs.is_empty(), "OK") {
                    a.set_tags(t.clone());
                    keep = false;
                }
                if ui.button("Cancel").clicked() { keep = false }
            }));
        }),
        Dialog::Leave { quit } => window(ctx, p, icons::WARNING, "Not saved yet", 460.0, |ui| {
            let names: Vec<&str> = if *quit { a.docs.iter().filter(|d| d.unsaved()).map(|d| d.name.as_str()).collect() } else { vec![&a.docs[a.now].name] };
            ui.label(format!("Your changes are lost if you close now: {}", names.join(", ")));
            ui.add_space(10.0);
            let (mut save, mut drop) = (false, false);
            if !*quit && ui.button(format!("{}  Not finished? Save project", icons::SAVE)).on_hover_text("Full quality, with named markers and your list of songs, to go on another day").clicked() {
                a.save_project(ctx, false);
                keep = false;
            }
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
        Dialog::About => window(ctx, p, icons::INFO, NAME, 500.0, |ui| {
            ui.label(format!("Version {}. Free software under the GNU GPL, version 3.", env!("CARGO_PKG_VERSION")));
            ui.hyperlink("https://github.com/criterball/SonusMedicus");
            ui.label("Everything happens on this computer. Nothing is sent away.");
            ui.add_space(8.0);
            ui.label(RichText::new(RISK).color(p.caution));
            ui.label("It comes without any warranty, as far as the law allows.");
            ui.add_space(8.0);
            ui.label(WHY);
            ui.label(RichText::new(DUDES).font(semibold(14.0)).color(p.accent));
            ui.add_space(8.0);
            ui.label(RichText::new("Made with Claude (Anthropic).").color(p.text_muted));
            ui.label(RichText::new("Letters: Inter, Atkinson Hyperlegible and JetBrains Mono (SIL Open Font License). Icons: Tabler Icons (MIT).").color(p.text_muted));
            ui.add_space(8.0);
            ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("Close").clicked() { keep = false }));
        }),
        Dialog::Settings => window(ctx, p, icons::SETTINGS, "Settings", 600.0, |ui| settings(a, ui, p, &mut keep)),
    };
    keep &= !crossed(ctx);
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
/// Needle meters and the moving picture, live.
fn meters(ui: &mut Ui, p: &Palette, r: &mut Recorder, lamp: &str, visual: &mut String) {
    let h = if ui.ctx().content_rect().height() > 700.0 { 132.0 } else { 96.0 };
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), egui::Sense::hover());
    let wide = (h * 1.72).min(area.width() * 0.32);
    for c in 0..2 {
        let b = egui::Rect::from_min_size(area.min + vec2(c as f32 * (wide + 5.0), 0.0), vec2(wide, h));
        meter::show(ui, b, &mut r.dials[c], &r.needles[c], ["LEFT", "RIGHT"][c], lamp, p);
    }
    let pic = egui::Rect::from_min_max(area.min + vec2(2.0 * (wide + 5.0), 0.0), area.max);
    r.visual.show(ui, pic, visual, Some(&r.view), p);
    if ui.interact(pic, ui.id().with("live picture"), egui::Sense::click()).on_hover_text("Click for another picture: bass to treble, wave, colour trail").clicked() {
        let i = picture::VISUALS.iter().position(|v| v.0 == *visual).unwrap_or(0);
        *visual = picture::VISUALS[(i + 1) % picture::VISUALS.len()].0.into();
    }
}

#[allow(clippy::too_many_arguments)]
fn record_options(ui: &mut Ui, p: &Palette, o: &mut crate::live::Options, running: bool, ears: &mut bool, volume: &mut f32, heard: &str) {
    let head = |ui: &mut Ui, t: &str| { ui.add_space(4.0); ui.label(RichText::new(t).font(semibold(13.5)).color(p.accent)) };
    ui.spacing_mut().slider_width = 170.0;
    // A switch and its number in one line.
    let line = |ui: &mut Ui, name: &str, hint: &str, v: &mut f32, usual: f32, range: std::ops::RangeInclusive<f32>, unit: &str| {
        ui.horizontal(|ui| {
            let mut on = *v > 0.0;
            ui.allocate_ui_with_layout(vec2(300.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(300.0);
                if ui.checkbox(&mut on, name).on_hover_text(hint).changed() { *v = if on { usual } else { 0.0 } }
            });
            if on { ui.add(egui::Slider::new(v, range).suffix(format!(" {unit}")).max_decimals(0).trailing_fill(true)); }
        });
    };
    head(ui, "Sound");
    line(ui, "Remove rumble (low cut)", "Footsteps, traffic, a bumped table: everything below this tone goes", &mut o.low_cut, 80.0, 20.0..=200.0, "Hz");
    line(ui, "Even out loud and quiet (compressor)", "Quiet words become louder, loud ones quieter", &mut o.even, 50.0, 5.0..=100.0, "%");
    ui.horizontal(|ui| {
        ui.checkbox(&mut o.hum, "Remove humming").on_hover_text("Only if there is any: the exact place is looked up after Stop");
        if o.hum {
            for (m, t) in [(50, "50 Hz: Europe, Asia, Australia"), (60, "60 Hz: America")] { ui.radio_value(&mut o.mains, m, t); }
        }
    });
    line(ui, "Remove noise", "Steady noise: a fan, hiss, a computer. Best after \"Learn the room noise\"; otherwise it looks for a quiet moment in the recording", &mut o.noise, 12.0, 3.0..=30.0, "dB");
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(300.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(300.0);
            ui.checkbox(&mut o.gate_on, "Quieter between words (gate)").on_hover_text("Everything below this loudness is turned down. Learning the room noise sets it");
        });
        if o.gate_on { ui.add(egui::Slider::new(&mut o.gate, -70.0..=-20.0).suffix(" dB").max_decimals(0).trailing_fill(true)); }
    });
    line(ui, "Softer s sounds (de-esser)", "For voices with a sharp s, or a microphone very near", &mut o.hissing, 50.0, 5.0..=100.0, "%");
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = 90.0;
        for (n, h, v) in [("Bass", "130 Hz and below", 0), ("Clearness", "around 2500 Hz", 1), ("Treble", "7000 Hz and above", 2)] {
            ui.label(n).on_hover_text(h);
            ui.add(egui::Slider::new(&mut o.tone[v], -12.0..=12.0).suffix(" dB").max_decimals(0)).on_hover_text(h);
        }
    });
    ui.checkbox(&mut o.limit, "Never too loud (limiter)").on_hover_text("Catches loud moments in the finished sound. It cannot repair what was too loud at the microphone already");
    line(ui, "Music softer while someone speaks (ducking)", "For a microphone together with a program or the computer's sound: the music goes down by so much while you speak", &mut o.duck, 12.0, 3.0..=30.0, "dB");
    head(ui, "Headphones");
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(300.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(300.0);
            ui.checkbox(ears, "Hear yourself").on_hover_text("Plays the ticked microphones at once. Only with headphones: with speakers it begins to howl");
        });
        if *ears { ui.add(egui::Slider::new(volume, 0.0..=100.0).suffix(" %").max_decimals(0).trailing_fill(true)); }
    });
    if *ears { ui.label(RichText::new(if heard.is_empty() { "Headphones on? With speakers it howls. Your voice comes a little late; that cannot be heard in the recording." } else { heard }).color(p.caution)); }
    ui.add_enabled_ui(!running, |ui| {
        head(ui, "Start and stop by itself");
        line(ui, "Keep what was before Record", "You never miss the beginning. While this is on and this window is open, the last seconds are always in memory; they are forgotten unless you press Record", &mut o.before, 10.0, 2.0..=30.0, "s");
        ui.checkbox(&mut o.wait, "Start with the first sound (after you press Record)").on_hover_text("Press Record, then start the music, record or tape. The half second before the first sound is kept, too");
        line(ui, "Stop after silence", "Also when nobody is there any more", &mut o.silence, 30.0, 2.0..=120.0, "s");
        line(ui, "Stop after some time", "", &mut o.minutes, 60.0, 1.0..=240.0, "minutes");
        ui.checkbox(&mut o.split, "One sound for each song").on_hover_text("Cuts at the quiet gaps after Stop");
        if o.split {
            ui.horizontal(|ui| { ui.label("A gap is at least"); ui.add(egui::Slider::new(&mut o.gap, 0.5..=10.0).suffix(" s").max_decimals(1).trailing_fill(true)); });
        }
        if o.split || o.silence > 0.0 {
            ui.horizontal(|ui| { ui.label("Quiet is everything below"); ui.add(egui::Slider::new(&mut o.quiet, -70.0..=-10.0).suffix(" dB").max_decimals(0).trailing_fill(true)); }).response.on_hover_text("For stopping after silence and for the gaps between songs. Does it never stop? The noise is louder than this: move it to the right.");
        }
    });
}

/// How loud it must be for the automatic start: a live bar with a line that can be pulled.
fn start_level(ui: &mut Ui, p: &Palette, o: &mut crate::live::Options, loud: f32, auto: Option<f32>) {
    ui.horizontal(|ui| {
        ui.label("Start when it is louder than");
        if ui.radio(o.start_at == 0.0, "the program decides").on_hover_text("A little above the noise that is there anyway").clicked() { o.start_at = 0.0 }
        if ui.radio(o.start_at < 0.0, "my own level").on_hover_text("Pull the line in the bar to where you want it").clicked() && o.start_at == 0.0 { o.start_at = -30.0 }
        if o.start_at < 0.0 { ui.add(egui::DragValue::new(&mut o.start_at).range(-60.0..=-3.0).speed(0.3).max_decimals(0).suffix(" dB")); }
    });
    const LOW: f32 = -65.0;
    let (rect, hit) = ui.allocate_exact_size(vec2(ui.available_width().min(560.0), 30.0), egui::Sense::click_and_drag());
    let hit = hit.on_hover_text("Green: how loud it is now. Pull the line: recording starts when the green passes it").on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    let x = |db: f32| rect.left() + (db.clamp(LOW, 0.0) - LOW) / -LOW * rect.width();
    if let Some(m) = hit.interact_pointer_pos() {
        o.start_at = (LOW - LOW * (m.x - rect.left()) / rect.width()).clamp(-60.0, -3.0).round();
    }
    let now = 20.0 * loud.max(1e-6).log10();
    let line = if o.start_at < 0.0 { Some(o.start_at) } else { auto };
    let bar = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + 16.0));
    let q = ui.painter();
    q.rect_filled(bar, 3.0, p.bg);
    q.rect_filled(egui::Rect::from_min_max(bar.min, egui::pos2(x(now), bar.bottom())), 3.0, if line.is_some_and(|l| now > l) { p.good } else { p.good.gamma_multiply(0.5) });
    q.rect_stroke(bar, 3.0, egui::Stroke::new(1.0_f32, p.border_strong), egui::StrokeKind::Inside);
    for db in [-60, -50, -40, -30, -20, -10] {
        q.text(egui::pos2(x(db as f32), rect.bottom()), egui::Align2::CENTER_BOTTOM, db, mono(10.0), p.text_muted);
    }
    if let Some(l) = line {
        q.vline(x(l), (bar.top() - 2.0)..=(bar.bottom() + 2.0), egui::Stroke::new(3.0_f32, if o.start_at < 0.0 { p.caution } else { p.text_muted }));
    }
}

fn record(ui: &mut Ui, p: &Palette, r: &mut Recorder, keep: &mut bool, done: &mut bool, o: &mut crate::live::Options, lamp: &str, visual: &mut String) {
    let running = r.since.is_some();
    let n = r.list.iter().filter(|s| s.chosen && s.problem.is_none()).count();
    meters(ui, p, r, lamp, visual);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let big = |t: String| RichText::new(t).font(semibold(17.0));
        if running {
            if ui.add(egui::Button::new(big(format!("{}  Stop", icons::STOP)).color(egui::Color32::WHITE)).fill(p.bad).min_size(vec2(130.0, 42.0))).clicked() {
                *done = true;
            }
            let rest = r.paused();
            let t = if rest { format!("{}  Go on", icons::RECORD) } else { format!("{}  Pause", icons::PAUSE) };
            if ui.add_enabled(!r.waiting(), egui::Button::new(big(t)).min_size(vec2(120.0, 42.0))).clicked() {
                r.pause();
            }
            let m = ui.add_enabled(!r.waiting(), egui::Button::new(format!("{}  Marker {}", icons::MARK, r.marks.len() + 1)).min_size(vec2(0.0, 42.0))).on_hover_text("Remembers this place, for example a mistake (key M)");
            if m.clicked() || ui.input(|i| i.key_pressed(egui::Key::M)) {
                r.mark();
            }
        } else if ui.add_enabled(n > 0, egui::Button::new(big(format!("{}  Record", icons::RECORD)).color(p.bad)).min_size(vec2(130.0, 42.0))).clicked() {
            r.start(o);
        }
        ui.label(RichText::new(format!("{:0>7}", picture::clock(r.seconds(), 1))).font(mono(24.0)));
        if r.waiting() {
            ui.label(RichText::new("Waiting for the first sound…").font(semibold(13.5)).color(p.caution));
            if ui.button("Start now").on_hover_text("Do not wait any longer").clicked() { r.begin() }
        } else if r.paused() {
            ui.label(RichText::new("Paused").font(semibold(13.5)).color(p.caution));
        }
        if !running {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("Close").clicked() { *keep = false });
        }
    });
    if r.waiting() {
        let (now, border) = r.heard();
        ui.label(format!("Start the sound now. It is {} at the moment; recording begins above {border:.0} dB.", if now < -90.0 { "silent".into() } else { format!("{now:.0} dB") }));
    } else if !running && o.wait {
        ui.label(RichText::new("Press Record first, then start the sound: the program waits for it.").color(p.caution));
    }
    if o.wait && (!running || r.waiting()) {
        start_level(ui, p, o, r.loud, r.waiting().then(|| r.heard().1).filter(|b| *b > -90.0));
    }
    if let Some(e) = r.worry() {
        ui.label(RichText::new(e).font(semibold(13.5)).color(p.bad));
    }
    if let Some(e) = r.trouble() {
        ui.label(RichText::new(e).color(p.caution));
    } else if let Some(s) = r.room_left() {
        let t = match s / 60 {
            m if m >= 120 => format!("{} hours", m / 60),
            m => format!("{m} minutes"),
        };
        ui.label(RichText::new(format!("The disk has room for {t} more.")).font(reg(11.5)).color(if s < 1800 { p.caution } else { p.text_muted }));
    }
    ui.add_space(4.0);
    if !running {
        ui.horizontal_wrapped(|ui| {
            for (t, what) in crate::live::PRESETS {
                let q = crate::live::Options { start_at: o.start_at, ..o.preset(t) };
                if ui.add(egui::Button::selectable(*o == q, RichText::new(t).font(semibold(13.0))).min_size(vec2(0.0, 28.0))).on_hover_text(what).clicked() {
                    *o = q;
                }
            }
        });
    }
    egui::CollapsingHeader::new(RichText::new("More options").font(semibold(13.0))).id_salt("record options").default_open(r.open_options).show(ui, |ui| record_options(ui, p, o, running, &mut r.ears_on, &mut r.ears_volume, &r.ears_note));
    if o.changes_sound() || r.list.iter().any(|s| s.chosen && s.gain != 0.0) {
        ui.horizontal(|ui| {
            ui.label("The meters show the sound:");
            ui.radio_value(&mut r.before, true, "untouched");
            ui.radio_value(&mut r.before, false, "with your options");
        });
        ui.label(RichText::new("The untouched sound is recorded. Your options are used after Stop, and Undo takes them away again. Removing noise and softer music show only then, not in the meters.").font(reg(11.5)).color(p.text_muted));
    }
    if !running {
        ui.separator();
        ui.label("What do you want to record? The bar that moves is the one with sound. You can tick more than one.");
        ui.horizontal(|ui| {
            if let Some(t) = r.finding {
                ui.spinner();
                ui.label(RichText::new(format!("Play the sound or speak now… {:.0}", (5.0 - t.elapsed().as_secs_f32()).max(0.0).ceil())).font(semibold(14.0)));
            } else if let Some(t) = r.checking {
                ui.spinner();
                ui.label(RichText::new(format!("Speak or play as loudly as you will later… {:.0}", (crate::record::CHECK - t.elapsed().as_secs_f32()).max(0.0).ceil())).font(semibold(14.0)));
            } else if let Some(t) = r.learning {
                ui.spinner();
                ui.label(RichText::new(format!("Quiet please, nobody speaks… {:.0}", (crate::record::ROOM - t.elapsed().as_secs_f32()).max(0.0).ceil())).font(semibold(14.0)));
            } else {
                if ui.button(format!("{}  Find it for me", icons::EAR)).on_hover_text("Listens for five seconds and ticks the source with sound").clicked() {
                    r.find();
                }
                if ui.add_enabled(n > 0, egui::Button::new(format!("{}  Sound check", icons::GAUGE))).on_hover_text("Listens for ten seconds and sets the right level").clicked() {
                    r.check();
                }
                if ui.add_enabled(n > 0, egui::Button::new(format!("{}  Learn the room noise", icons::HISS))).on_hover_text("Listens for three seconds while nobody speaks. Then noise can be removed exactly").clicked() {
                    r.learning = Some(std::time::Instant::now());
                    r.found.clear();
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
        if running && !r.list.iter().any(|s| is(&s.kind) && s.chosen) || !any && cfg!(target_os = "macos") && icon == icons::MUSIC {
            continue;
        }
        ui.add_space(4.0);
        ui.label(RichText::new(format!("{icon}  {title}")).font(semibold(13.5)).color(p.accent));
        if !any {
            ui.label(RichText::new(if icon == icons::MUSIC { "No program plays sound at the moment. Start it, and it appears here." } else { "None found." }).color(p.text_muted));
        }
        for s in r.list.iter_mut().filter(|s| is(&s.kind) && (!running || s.chosen)) {
            ui.horizontal(|ui| {
                let on = !running && s.problem.is_none();
                ui.add_enabled_ui(on, |ui| ui.allocate_ui_with_layout(vec2(330.0, 24.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(330.0);
                    ui.add(egui::Checkbox::new(&mut s.chosen, RichText::new(&s.name).font(semibold(13.0))));
                })).response.on_hover_text(&s.sub);
                if let Some(e) = &s.problem {
                    ui.add(egui::Label::new(RichText::new(e).font(reg(11.5)).color(p.caution)).wrap());
                } else {
                    let (b, _) = ui.allocate_exact_size(vec2(150.0, 12.0), egui::Sense::hover());
                    let l = s.level * crate::sound::from_db(s.gain);
                    picture::level_bar(ui, b, [l; 2], [0.0; 2], p);
                    if s.chosen {
                        ui.add(egui::DragValue::new(&mut s.gain).range(-20.0..=30.0).speed(0.2).max_decimals(0).prefix("Level ").suffix(" dB")).on_hover_text("Drag left or right, or click and type. Sound check finds a good one");
                    }
                    if s.level >= 0.99 {
                        ui.label(RichText::new("too loud").color(p.bad)).on_hover_text("Too loud already where it comes in: turn it down there");
                    } else if s.quiet < 1.5 {
                        ui.label(RichText::new("sound here").color(p.good));
                    }
                }
            });
        }
    }
    ui.add_space(6.0);
    let has = |f: fn(&Kind) -> bool| r.list.iter().any(|s| s.chosen && f(&s.kind));
    let (program, speakers, mic) = (has(|k| matches!(k, Kind::Program(_))), has(|k| *k == Kind::Speakers), has(|k| *k == Kind::Mic));
    if !running && n > 1 {
        ui.radio_value(&mut r.separate, false, "Mix everything into one sound");
        ui.radio_value(&mut r.separate, true, "Keep a separate sound for each source");
    }
    let hint = if program && speakers && !r.separate { "The program is in \"everything\" already: it will be in the recording twice." }
        else if mic && (program || speakers) { "Use headphones, or the microphone hears the speakers as well." } else { "" };
    if !hint.is_empty() {
        ui.label(RichText::new(hint).color(p.caution));
    }
    ui.label(RichText::new("The microphones listen only while this window is open. Nothing is kept until you press Record; then a safety copy is written beside the program until you save.").font(reg(11.5)).color(p.text_muted));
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
    ui.label(RichText::new(AI_PROMISE).font(reg(12.0)).color(p.text_muted));
    for (m, what) in [(&crate::ai::VOICE, "Rescue a bad voice recording"), (&crate::ai::PARTS, "Split singer and music")] {
        ui.horizontal(|ui| {
            ui.label(format!("{what}: {}, {}", m.name, m.size()));
            if !m.here() {
                ui.label(RichText::new("not downloaded").color(p.text_muted));
            } else if ui.button("Remove the download").clicked() && let Err(e) = m.remove() {
                a.note = e;
            }
        });
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("Close").clicked() { *keep = false }));
}
