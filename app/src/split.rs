//! One long recording becomes many files: finding the songs, naming them, saving them all at once.

use crate::app::ok_button;
use crate::files::Progress;
use crate::live;
use crate::picture::{self, Look};
use crate::player::{Player, Shared};
use crate::save::Options;
use crate::sound::Sound;
use crate::tags::Tags;
use crate::theme::{reg, semibold, Palette, WaveColors};
use crate::icons;
use eframe::egui::{self, vec2, Align, Layout, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// What is remembered for the next time.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Way {
    pub name: String,
    pub folder: Option<PathBuf>,
    pub soft: bool,
    pub gap: f32,
    pub quiet: f32,
    /// The number in the file name has at least so many digits; 0: as many as the highest number needs, two at least.
    pub digits: usize,
}
impl Default for Way {
    fn default() -> Self {
        Way { name: NAMES[0].1.into(), folder: None, soft: true, gap: 2.0, quiet: -40.0, digits: 0 }
    }
}

pub const NAMES: [(&str, &str); 5] = [("01 - Title", "{number} - {title}"), ("Title", "{title}"), ("Artist - Title", "{artist} - {title}"), ("01 - Artist - Title", "{number} - {artist} - {title}"), ("Artist - Album - 01 - Title", "{artist} - {album} - {number} - {title}")];

/// The list as it is kept with the sound, and in a project.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Work {
    /// Length of the sound the places belong to.
    len: usize,
    list: Vec<Piece>,
    artist: String,
    album: String,
    year: String,
    genre: String,
    /// Number of the first song; None: 1.
    start: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Piece {
    pub at: Range<usize>,
    pub title: String,
    /// Empty: the artist of all.
    pub artist: String,
    pub keep: bool,
}
impl Piece {
    fn new(at: Range<usize>) -> Piece {
        Piece { at, title: String::new(), artist: String::new(), keep: true }
    }
}

pub struct Split {
    /// Number of the open sound.
    pub id: usize,
    pub sound: Sound,
    loud: Vec<f32>,
    pub list: Vec<Piece>,
    /// Artist, album, year, kind and cover of all.
    pub all: Tags,
    /// Number of the first song.
    pub start: usize,
    chosen: usize,
    look: Look,
    drag: Option<(usize, bool)>,
    player: Option<(Player, usize)>,
    /// Which button started what is heard now: its row (None: the one below the picture), whether only the last seconds, and
    /// how many rows there were.
    pub heard: Option<(Option<usize>, bool, usize)>,
    pub note: String,
    lines: String,
    /// The list before the user did anything.
    first: Work,
}

/// What the user wants after a click in the window.
#[derive(PartialEq)]
pub enum Want { Nothing, Folder, Save, Open, Close, Project }

impl Split {
    pub fn new(id: usize, sound: &Sound, way: &Way, old: Option<&Work>) -> Split {
        let all = Tags { title: String::new(), track: String::new(), ..(*sound.tags).clone() };
        let mut s = Split { id, loud: live::loudnesses(sound), list: vec![], all, start: 1, chosen: 0, look: Look::all(sound.len()), sound: sound.clone(), drag: None, player: None, heard: None, note: String::new(), lines: String::new(), first: Work::default() };
        // The user's own markers know better than any silence.
        if s.sound.marks.is_empty() { s.by_silence(way) } else { s.by_marks() }
        s.first = s.work();
        if let Some(w) = old { s.take(w) }
        s
    }
    pub fn work(&self) -> Work {
        let a = &self.all;
        Work { len: self.sound.len(), list: self.list.clone(), artist: a.artist.clone(), album: a.album.clone(), year: a.year.clone(), genre: a.genre.clone(), start: (self.start != 1).then_some(self.start) }
    }
    /// The list, if the user has done anything with it.
    pub fn touched(&self) -> Option<Work> {
        let w = self.work();
        (w != self.first).then_some(w)
    }
    /// Goes on with an earlier list.
    fn take(&mut self, w: &Work) {
        let len = self.sound.len();
        let mut list: Vec<Piece> = w.list.iter().cloned().map(|mut p| { p.at = p.at.start.min(len)..p.at.end.min(len); p }).filter(|p| p.at.start < p.at.end).collect();
        list.sort_by_key(|p| p.at.start);
        for i in 1..list.len() {
            list[i].at.start = list[i].at.start.max(list[i - 1].at.end);
        }
        list.retain(|p| p.at.start < p.at.end);
        if !list.is_empty() { self.list = list }
        (self.all.artist, self.all.album, self.all.year, self.all.genre) = (w.artist.clone(), w.album.clone(), w.year.clone(), w.genre.clone());
        self.start = w.start.unwrap_or(1);
        if w.len != len {
            self.note = "The sound has become longer or shorter since you made this list. Please check where each song begins and ends.".into();
        }
    }
    /// New places; titles already typed stay with their numbers.
    fn set(&mut self, l: Vec<Range<usize>>) {
        let old = std::mem::take(&mut self.list);
        let l = if l.is_empty() { vec![0..self.sound.len()] } else { l };
        self.list = l.into_iter().enumerate().map(|(i, at)| old.get(i).map_or(Piece::new(at.clone()), |o| Piece { at, ..o.clone() })).collect();
        self.chosen = 0;
    }
    fn by_silence(&mut self, way: &Way) {
        self.set(live::songs_in(&self.loud, self.sound.len(), self.sound.rate, way.quiet, way.gap));
    }
    fn by_marks(&mut self) {
        let mut l = vec![0];
        l.extend(self.sound.marks.iter().map(|m| m.at));
        l.push(self.sound.len());
        // Less than a second before the first marker is only the start of the recording.
        let r = self.sound.rate as usize;
        self.set(l.windows(2).map(|w| w[0]..w[1]).filter(|w| w.len() >= r).collect());
        // A marker with a name names the song that begins there.
        for m in self.sound.marks.iter().filter(|m| !m.name.is_empty()) {
            if let Some(p) = self.list.iter_mut().find(|p| p.at.start == m.at) { p.title = m.name.clone() }
        }
    }
    fn cut(&mut self, at: usize) {
        let room = self.sound.rate as usize / 10;
        if let Some(i) = self.list.iter().position(|p| at > p.at.start + room && at + room < p.at.end) {
            let end = std::mem::replace(&mut self.list[i].at.end, at);
            self.list.insert(i + 1, Piece { artist: self.list[i].artist.clone(), ..Piece::new(at..end) });
            self.chosen = i + 1;
            self.note.clear();
        } else {
            self.note = "Click into a piece in the picture first; the yellow line shows where it is cut.".into();
        }
    }
    fn join(&mut self, i: usize) {
        if i + 1 < self.list.len() {
            let next = self.list.remove(i + 1);
            let p = &mut self.list[i];
            p.at.end = next.at.end;
            if p.title.is_empty() { p.title = next.title }
        }
        self.chosen = self.chosen.min(self.list.len() - 1);
    }
    /// Titles and artists of all lines: "Title", or "Artist - Title" if there is no other way to tell.
    fn titles(&mut self) {
        for (p, l) in self.list.iter_mut().zip(self.lines.lines().map(str::trim).filter(|l| !l.is_empty())) {
            p.title = without_number(l).into();
        }
    }
    /// The pieces that are wanted: with their labels.
    pub fn labels(&self) -> Vec<(Range<usize>, Tags)> {
        self.list.iter().filter(|p| p.keep).zip(self.start..).map(|(p, n)| {
            let or = |a: &str, b: &str| if a.trim().is_empty() { b.trim().to_string() } else { a.trim().to_string() };
            (p.at.clone(), Tags { title: or(&p.title, &format!("Part {n}")), artist: or(&p.artist, &self.all.artist), track: n.to_string(), ..self.all.clone() })
        }).collect()
    }
    fn stop(&mut self) {
        (self.player, self.heard) = (None, None);
    }
    fn listen(&mut self, r: Range<usize>, (row, last): (Option<usize>, bool), volume: f32, silent: bool) {
        self.stop();
        self.heard = Some((row, last, self.list.len()));
        if silent {
            return;
        }
        let s = Arc::new(Shared::default());
        s.set(r.clone(), false, volume, 0.0, 1.0);
        s.start_at(r.start);
        match Player::start(self.sound.clone(), s) {
            Ok(p) => self.player = Some((p, r.end)),
            Err(e) => (self.note, self.heard) = (e, None),
        }
    }
}

/// "3. Song" and "03 - Song" are only "Song": the number comes by itself. "99 Balloons" stays.
fn without_number(l: &str) -> &str {
    let rest = l.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() == l.len() || l.len() - rest.len() > 3 {
        return l;
    }
    let r = rest.trim_start();
    match r.strip_prefix(['.', ')', '-', '–', ':']).map(str::trim_start) {
        // "7-Eleven": no space, no list.
        Some(t) if !t.is_empty() && (r[1..].starts_with(' ') || !r.starts_with('-')) => t,
        _ => l,
    }
}

/// A name every system accepts.
pub fn safe(name: &str) -> String {
    let mut s: String = name.chars().map(|c| match c { '/' | '\\' | '|' => '-', ':' => '-', '"' => '\'', '<' => '(', '>' => ')', '?' | '*' => '_', c if c.is_control() => ' ', c => c }).take(120).collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    let head = s.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&head.as_str()) || (head.len() == 4 && (head.starts_with("COM") || head.starts_with("LPT")) && head.as_bytes()[3].is_ascii_digit());
    if s.is_empty() { "Untitled".into() } else if device { format!("_{s}") } else { s }
}

/// The file names of all pieces.
pub fn file_names(way: &Way, list: &[(Range<usize>, Tags)]) -> Vec<String> {
    let most = list.iter().map(|l| l.1.track.len()).max().unwrap_or(0);
    let digits = if way.digits == 0 { most.max(2) } else { way.digits };
    list.iter().map(|l| file_name(&way.name, &l.1, digits)).collect()
}

/// The file name for these labels. A part in which everything is unknown is left out with its dash.
fn file_name(pattern: &str, t: &Tags, digits: usize) -> String {
    let n = t.track.parse().unwrap_or(0usize);
    let number = format!("{n:0digits$}");
    let fields = [("{number}", number.as_str()), ("{title}", &t.title), ("{artist}", &t.artist), ("{album}", &t.album), ("{year}", &t.year)];
    let parts: Vec<String> = pattern.split(" - ").filter(|p| {
        let mut has = fields.iter().filter(|f| p.contains(f.0)).peekable();
        has.peek().is_none() || has.any(|f| !f.1.trim().is_empty())
    }).map(|p| {
        // Piece by piece, so that a title with braces in it stays as it is.
        let (mut out, mut rest) = (String::new(), p);
        while let Some((at, f)) = fields.iter().filter_map(|f| rest.find(f.0).map(|at| (at, f))).min_by_key(|v| v.0) {
            out += &rest[..at];
            out += f.1.trim();
            rest = &rest[at + f.0.len()..];
        }
        out + rest
    }).collect();
    safe(&parts.join(" - "))
}

/// Every name once; nothing that is already there is touched.
pub fn paths(folder: &Path, names: &[String], end: &str) -> Vec<PathBuf> {
    let mut used = std::collections::HashSet::new();
    names.iter().map(|n| (1..).map(|k| if k == 1 { n.clone() } else { format!("{n} ({k})") }).find(|n| !used.contains(&n.to_lowercase()) && !folder.join(format!("{n}.{end}")).exists()).map(|n| {
        used.insert(n.to_lowercase());
        folder.join(format!("{n}.{end}"))
    }).unwrap()).collect()
}

/// One piece as a sound of its own.
pub fn piece(s: &Sound, at: Range<usize>, tags: Tags, soft: bool) -> Sound {
    let mut p = s.part(at);
    if soft {
        let n = (p.rate as usize / 100).min(p.len() / 2);
        let ch = p.ch.iter().map(|c| {
            let mut d = c.data.to_vec();
            let len = d.len();
            for i in 0..n {
                let k = i as f32 / n as f32;
                d[i] *= k;
                d[len - 1 - i] *= k;
            }
            d
        }).collect();
        p = Sound { marks: p.marks.clone(), ..Sound::new(p.rate, ch) };
    }
    p.tags = Arc::new(tags);
    p
}

/// Saves all pieces, some at the same time. Returns how many; what is finished stays, even after Stop.
pub fn save_all(s: &Sound, list: &[(Range<usize>, Tags)], way: &Way, folder: &Path, o: &Options, end: &str, p: &Progress) -> Result<usize, String> {
    if !folder.is_dir() {
        return Err(format!("This folder is not there: {}. Choose another one.", folder.display()));
    }
    let names = file_names(way, list);
    let to = paths(folder, &names, end);
    let each: Vec<Progress> = list.iter().map(|_| Progress::default()).collect();
    let (next, good, bad) = (AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new(vec![]));
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4)).min(list.len().max(1));
    p.done.store(1, Relaxed);
    std::thread::scope(|t| {
        let all: Vec<_> = (0..threads).map(|_| t.spawn(|| loop {
            let i = next.fetch_add(1, Relaxed);
            if i >= list.len() || p.cancel.load(Relaxed) {
                return;
            }
            match crate::save::save(&piece(s, list[i].0.clone(), list[i].1.clone(), way.soft), o, &to[i], &each[i]) {
                Ok(()) => { good.fetch_add(1, Relaxed); }
                Err(e) if e.is_empty() => {}
                Err(e) => bad.lock().unwrap().push(format!("{}: {e}", to[i].file_name().unwrap_or_default().to_string_lossy())),
            }
            each[i].done.store(1000, Relaxed);
        })).collect();
        while !all.iter().all(|t| t.is_finished()) {
            std::thread::sleep(std::time::Duration::from_millis(30));
            if p.cancel.load(Relaxed) {
                each.iter().for_each(|e| e.cancel.store(true, Relaxed));
            }
            let sum: u32 = each.iter().map(|e| e.done.load(Relaxed)).map(|d| if d > 1000 { 0 } else { d }).sum();
            p.done.store((sum / list.len().max(1) as u32).clamp(1, 1000), Relaxed);
        }
    });
    let (good, bad) = (good.into_inner(), bad.into_inner().unwrap());
    if p.cancel.load(Relaxed) {
        Err(format!("Stopped. {good} of {} files were finished; they are in {}.", list.len(), folder.display()))
    } else if !bad.is_empty() {
        Err(format!("{good} of {} files were saved. Not saved: {}", list.len(), bad.join("; ")))
    } else {
        Ok(good)
    }
}

/// The window.
#[allow(clippy::too_many_arguments)]
pub fn show(ui: &mut Ui, p: &Palette, w: &WaveColors, s: &mut Split, way: &mut Way, end: &str, volume: f32, silent: bool, file_options: impl FnOnce(&mut Ui)) -> Want {
    let mut want = Want::Nothing;
    let rate = s.sound.rate as usize;
    let head = |ui: &mut Ui, t: &str| ui.label(RichText::new(t).font(semibold(14.0)).color(p.accent));
    if s.player.as_ref().is_some_and(|(pl, end)| pl.s.at() >= *end) {
        s.stop();
    }
    let playing = s.player.as_ref().map(|(pl, _)| pl.s.at());
    if playing.is_some() {
        ui.ctx().request_repaint();
    }

    head(ui, "1. Where does each song begin and end?");
    ui.horizontal_wrapped(|ui| {
        if ui.button(format!("{}  Find the pauses", icons::SILENCE)).on_hover_text("Cuts where it is quiet for long enough").clicked() { s.by_silence(way) }
        let mut again = ui.add(egui::DragValue::new(&mut way.gap).range(0.3..=20.0).speed(0.05).max_decimals(1).prefix("at least ").suffix(" s")).on_hover_text("How long a pause must be").changed();
        again |= ui.add(egui::DragValue::new(&mut way.quiet).range(-75.0..=-10.0).speed(0.2).max_decimals(0).prefix("quieter than ").suffix(" dB")).on_hover_text("Too few pieces? Drag to the right. Too many? Drag to the left").changed();
        if again { s.by_silence(way) }
        ui.separator();
        if ui.add_enabled(!s.sound.marks.is_empty(), egui::Button::new(format!("{}  Use my markers ({})", icons::MARK, s.sound.marks.len()))).on_disabled_hover_text("Press M while recording, or in the main window, to put markers").clicked() { s.by_marks() }
        ui.separator();
        if ui.button(format!("{}  Cut at the yellow line", icons::CUT)).on_hover_text("For applause or talking without a pause: click into the picture, then here").clicked() { s.cut(s.look.cursor) }
    });
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 132.0), egui::Sense::hover());
    let mut at: Vec<(Range<usize>, bool)> = s.list.iter().map(|l| (l.at.clone(), l.keep)).collect();
    if let Some(i) = picture::pieces(ui, area, &s.sound, &mut s.look, &mut at, s.chosen, &mut s.drag, playing, w) { s.chosen = i }
    s.list.iter_mut().zip(at).for_each(|(l, a)| l.at = a.0);
    ui.horizontal(|ui| {
        if s.heard.is_some() {
            if ui.button(format!("{}  Stop", icons::STOP)).clicked() { s.stop() }
        } else if ui.button(format!("{}  Play from the yellow line", icons::PLAY)).clicked() {
            s.listen(s.look.cursor..s.sound.len(), (None, false), volume, silent);
        }
        ui.separator();
        let (mid, len) = (s.look.cursor as f64, s.sound.len());
        if ui.button(format!("{}  Closer", icons::ZOOM_IN)).clicked() {
            s.look.zoom(0.4, mid, len);
            let width = s.look.to - s.look.from;
            s.look.show(mid - width / 2.0, width, len);
        }
        if ui.button(format!("{}  Further", icons::ZOOM_OUT)).clicked() { s.look.zoom(2.5, mid, len) }
        if ui.button(format!("{}  Show all", icons::ZOOM_ALL)).clicked() { s.look.show(0.0, len as f64, len) }
        ui.label(RichText::new("Drag the edges of a piece to move them.").font(reg(11.5)).color(p.text_muted));
    });
    ui.add_space(6.0);

    head(ui, "2. What are they called?");
    ui.horizontal_wrapped(|ui| {
        for (n, v, w) in [("Artist", &mut s.all.artist, 190.0), ("Album", &mut s.all.album, 190.0), ("Year", &mut s.all.year, 60.0), ("Kind of music", &mut s.all.genre, 110.0)] {
            let l = ui.label(n);
            ui.add(egui::TextEdit::singleline(v).desired_width(w)).labelled_by(l.id);
        }
    });
    let labels = s.labels();
    let names = file_names(way, &labels);
    let (mut join, mut listen, mut show_it, mut stop) = (None, None, None, false);
    let many = s.list.len();
    let heard = s.heard;
    let (artist, start) = (s.all.artist.clone(), s.start);
    let mut number = 0;
    let weak = |t: String| RichText::new(t).color(p.text_muted.gamma_multiply(0.7));
    egui::ScrollArea::horizontal().id_salt("pieces").show(ui, |ui| egui::Grid::new("pieces").num_columns(8).striped(true).spacing(vec2(8.0, 5.0)).show(ui, |ui| {
        for t in ["", "", "From", "To", "Title", "Artist, if different", "", "File"] {
            ui.label(RichText::new(t).font(reg(11.5)).color(p.text_muted));
        }
        ui.end_row();
        for (i, l) in s.list.iter_mut().enumerate() {
            ui.checkbox(&mut l.keep, "").on_hover_text("Without the tick it is left out");
            if ui.add(egui::Button::selectable(s.chosen == i, RichText::new(format!("{}", i + 1)).font(semibold(13.0)))).on_hover_text("Show it in the picture").clicked() { show_it = Some(i) }
            let sec = |v: usize| v as f64 / rate as f64;
            let (mut a, mut b) = (sec(l.at.start), sec(l.at.end));
            let time = |v: &mut f64, r: std::ops::RangeInclusive<f64>, ui: &mut Ui| ui.add(egui::DragValue::new(v).range(r).speed(0.05).custom_formatter(|v, _| picture::clock(v, 1)).custom_parser(|t| t.trim().split(':').try_fold(0.0, |s, p| p.trim().replace(',', ".").parse::<f64>().ok().map(|p| s * 60.0 + p)))).on_hover_text("Drag, or click and type minutes:seconds").changed();
            if time(&mut a, 0.0..=b - 0.1, ui) { l.at.start = (a * rate as f64) as usize }
            if time(&mut b, a + 0.1..=sec(s.sound.len()), ui) { l.at.end = ((b * rate as f64) as usize).min(s.sound.len()) }
            ui.add(egui::TextEdit::singleline(&mut l.title).min_size(vec2(200.0, 0.0)).desired_width(200.0).hint_text(weak(format!("Part {}", start + number))));
            ui.add(egui::TextEdit::singleline(&mut l.artist).min_size(vec2(130.0, 0.0)).desired_width(130.0).hint_text(weak(artist.clone())));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                // The same button starts and stops.
                for (last, icon, what) in [(false, icons::PLAY, "Listen to it"), (true, icons::TO_END, "Listen to its last four seconds")] {
                    let on = heard == Some((Some(i), last, many));
                    let b = ui.button(if on { icons::STOP } else { icon }).on_hover_text(if on { "Stop" } else { what });
                    if cfg!(test) && i == 1 { ui.data_mut(|d| d.insert_temp(egui::Id::new(("listen at", last)), b.rect)) }
                    if b.clicked() {
                        let from = if last { l.at.end.saturating_sub(rate * 4).max(l.at.start) } else { l.at.start };
                        if on { stop = true } else { listen = Some((from..l.at.end, (Some(i), last))) }
                        s.chosen = i;
                    }
                }
                if ui.add_enabled(i + 1 < many, egui::Button::new(icons::PLUS)).on_hover_text("Join it with the next one").clicked() { join = Some(i) }
            });
            if l.keep {
                ui.label(RichText::new(format!("{}.{end}", names[number])).font(reg(11.5)).color(p.text_muted));
                number += 1;
            } else {
                ui.label(RichText::new("left out").font(reg(11.5)).color(p.caution));
            }
            ui.end_row();
        }
    }));
    if let Some(i) = join { s.join(i) }
    if stop { s.stop() }
    if let Some((r, who)) = listen { s.look.cursor = r.start; s.listen(r, who, volume, silent) }
    if let Some(i) = show_it {
        s.chosen = i;
        let (r, len) = (s.list[i].at.clone(), s.sound.len());
        let more = r.len() as f64 * 0.08;
        s.look.show(r.start as f64 - more, r.len() as f64 + 2.0 * more, len);
        s.look.cursor = r.start;
    }
    egui::CollapsingHeader::new("Paste all titles at once").show(ui, |ui| {
        ui.label(RichText::new("One title in each line. Numbers in front are left out.").font(reg(11.5)).color(p.text_muted));
        if ui.add(egui::TextEdit::multiline(&mut s.lines).desired_rows(4).desired_width(420.0)).changed() { s.titles() }
    });
    ui.add_space(6.0);

    head(ui, "3. How and where should they be saved?");
    ui.horizontal_wrapped(|ui| {
        ui.label("File names:");
        for (n, v) in NAMES {
            if ui.add(egui::Button::selectable(way.name == v, n)).clicked() { way.name = v.into() }
        }
    });
    ui.horizontal(|ui| {
        ui.label("or your own:");
        ui.add(egui::TextEdit::singleline(&mut way.name).desired_width(300.0));
        ui.label(RichText::new("{number} {title} {artist} {album} {year}").font(reg(11.5)).color(p.text_muted));
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Number of the first song:");
        let b = ui.add(egui::DragValue::new(&mut s.start).range(0..=99_999).speed(0.1)).on_hover_text("Click and type, or drag. The others follow. Use it when an album goes on, for example on its second side");
        if cfg!(test) { ui.data_mut(|d| d.insert_temp(egui::Id::new("first number"), b.rect)) }
        ui.separator();
        ui.label("Written as:");
        for (n, t, what) in [(0, "automatic", "As many digits as the highest number needs, two at least"), (1, "1", "Without zeros in front"), (2, "01", "For up to 99 songs"), (3, "001", "For up to 999 songs. Players that sort by letters keep the right order"), (4, "0001", "For up to 9999 songs")] {
            let b = ui.add(egui::Button::selectable(way.digits == n, t)).on_hover_text(what);
            if cfg!(test) && n == 3 { ui.data_mut(|d| d.insert_temp(egui::Id::new("three digits"), b.rect)) }
            if b.clicked() { way.digits = n }
        }
    });
    if !way.name.contains("{number}") {
        ui.label(RichText::new("The file names have no number at the moment: choose one with 01, or write {number}.").font(reg(11.5)).color(p.text_muted));
    }
    file_options(ui);
    ui.checkbox(&mut way.soft, "Soft start and end of each piece").on_hover_text("A hundredth of a second, so that no cut makes a click. Take the tick away for music that runs on without a pause from one piece to the next");
    ui.horizontal(|ui| {
        if ui.button(format!("{}  Choose the folder…", icons::OPEN)).clicked() { want = Want::Folder }
        match &way.folder {
            Some(f) => ui.label(RichText::new(f.display().to_string()).font(semibold(13.0))),
            None => ui.label(RichText::new("No folder yet: you are asked when you save.").color(p.text_muted)),
        };
    });
    if !s.note.is_empty() {
        ui.label(RichText::new(&s.note).color(p.caution));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let n = labels.len();
        if ok_button(ui, p, n > 0, &if n == 1 { "Save 1 file".to_string() } else { format!("Save {n} files") }) { want = Want::Save }
        if ui.add_enabled(n > 0, egui::Button::new("Open them as separate sounds")).on_hover_text("To work on each of them before saving").clicked() { want = Want::Open }
        if ui.button("Close").on_hover_text("Your list stays as long as the sound is open").clicked() { want = Want::Close }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| if ui.button(format!("{}  Not finished? Save project", icons::SAVE)).on_hover_text("Keeps the sound, your markers and this list in one file, so that you can go on another day").clicked() { want = Want::Project });
    }));
    want
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(title: &str, artist: &str, track: &str) -> Tags {
        Tags { title: title.into(), artist: artist.into(), track: track.into(), ..Default::default() }
    }
    fn music() -> Sound {
        // Three songs of 4 s with pauses of 3 s.
        Sound::new(8000, vec![(0..8000 * 18).map(|i| if i % 56000 < 32000 { (i as f32 * 0.3).sin() * 0.4 } else { 0.0 }).collect()])
    }

    #[test]
    fn names() {
        assert_eq!(file_name("{number} - {artist} - {title}", &t("Blue Sky", "Ann", "3"), 2), "03 - Ann - Blue Sky");
        assert_eq!(file_name("{number} - {artist} - {title}", &t("Blue Sky", " ", "3"), 3), "003 - Blue Sky");
        assert_eq!(file_name("Live - {title}", &t("What? {artist} AC/DC: \"x\"", "Ann", "1"), 1), "Live - What_ {artist} AC-DC- 'x'");
        assert_eq!([safe("con"), safe("COM1.x"), safe(" a.. "), safe("Konzert")], ["_con", "_COM1.x", "a", "Konzert"]);
        assert_eq!((safe("???"), safe(" . ")), ("___".into(), "Untitled".into()));
        assert_eq!(["3. Song", "03 - Song", "99 Balloons", "7-Eleven", "1999", "12) Song"].map(without_number), ["Song", "Song", "99 Balloons", "7-Eleven", "1999", "Song"]);
    }
    #[test]
    fn numbers_as_wished() {
        let mut s = Split::new(1, &music(), &Way::default(), None);
        let names = |s: &Split, digits| file_names(&Way { digits, name: "{number}".into(), ..Way::default() }, &s.labels());
        assert_eq!((names(&s, 0), names(&s, 1), names(&s, 3)), (["01", "02", "03"].map(String::from).to_vec(), ["1", "2", "3"].map(String::from).to_vec(), ["001", "002", "003"].map(String::from).to_vec()));
        assert_eq!(s.touched(), None);
        s.start = 98;
        // One that is left out takes no number; the highest decides how many digits all have.
        assert_eq!((names(&s, 0), names(&s, 2), names(&s, 4)), (["098", "099", "100"].map(String::from).to_vec(), ["98", "99", "100"].map(String::from).to_vec(), ["0098", "0099", "0100"].map(String::from).to_vec()));
        s.list[1].keep = false;
        assert_eq!(names(&s, 0), ["98", "99"]);
        let l = s.labels();
        assert_eq!((l[1].1.track.as_str(), l[1].1.title.as_str()), ("99", "Part 99"));
        // It is kept with the list, also in a project; older lists begin with 1.
        let w = s.touched().unwrap();
        let w: Work = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
        assert_eq!(Split::new(1, &music(), &Way::default(), Some(&w)).start, 98);
        assert_eq!(serde_json::from_str::<Work>("{}").unwrap().start, None);
        assert_eq!(serde_json::from_str::<Way>("{}").unwrap().digits, 0);
    }
    #[test]
    fn cutting_and_joining() {
        let mut s = Split::new(1, &music(), &Way::default(), None);
        assert_eq!(s.list.len(), 3);
        s.list[0].title = "One".into();
        s.cut(8000);
        assert_eq!((s.list.len(), s.list[1].at.start, s.list[0].at.end, s.chosen), (4, 8000, 8000, 1));
        s.cut(8001);
        assert_eq!(s.list.len(), 4);
        s.join(0);
        assert_eq!((s.list.len(), s.list[0].title.as_str()), (3, "One"));
        s.lines = "1. A\n\n2. B\nC\nD".into();
        s.titles();
        s.list[1].keep = false;
        let l = s.labels();
        assert_eq!(l.iter().map(|l| (l.1.track.as_str(), l.1.title.as_str())).collect::<Vec<_>>(), [("1", "A"), ("2", "C")]);
        // Markers: the start before the first one is a piece, too, if it is longer than a second.
        let m = Sound { marks: Arc::new(vec![crate::sound::Mark::new(4000), crate::sound::Mark { at: 60000, name: "Encore".into() }]), ..music() };
        let mut s = Split::new(1, &m, &Way::default(), None);
        assert_eq!((s.list[1].title.as_str(), s.touched()), ("Encore", None));
        // The window is closed and opened again, also after the sound was made shorter.
        s.list[0].title = "Mine".into();
        let w = s.touched().unwrap();
        assert_eq!(Split::new(1, &m, &Way::default(), Some(&w)).list, s.list);
        let short = Split::new(1, &m.part(0..50000), &Way::default(), Some(&w));
        assert_eq!((short.list.len(), short.list[0].at.clone(), short.list[0].title.as_str(), short.note.is_empty()), (1, 4000..50000, "Mine", false));
        assert_eq!(Split::new(1, &m, &Way::default(), None).list.iter().map(|p| p.at.clone()).collect::<Vec<_>>(), [4000..60000, 60000..144000]);
    }
    #[test]
    fn all_are_saved_and_nothing_is_overwritten() {
        let d = std::env::temp_dir().join(format!("sonus-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("01 - Same.flac"), "old").unwrap();
        let mut s = Split::new(1, &music(), &Way::default(), None);
        s.all.artist = "The Band".into();
        s.all.album = "Live".into();
        s.list.iter_mut().for_each(|p| p.title = "Same".into());
        let o = Options { format: crate::save::Format::Flac, ..Default::default() };
        let way = Way { name: "{title}".into(), ..Default::default() };
        let p = Progress::default();
        assert_eq!(save_all(&s.sound, &s.labels(), &Way::default(), &d, &o, "flac", &p), Ok(3));
        assert_eq!(save_all(&s.sound, &s.labels(), &way, &d, &o, "flac", &p), Ok(3));
        let mut l: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        l.sort();
        assert_eq!(l, ["01 - Same (2).flac", "01 - Same.flac", "02 - Same.flac", "03 - Same.flac", "Same (2).flac", "Same (3).flac", "Same.flac"]);
        assert_eq!(std::fs::read(d.join("01 - Same.flac")).unwrap(), b"old");
        let (x, _) = crate::files::open(&d.join("03 - Same.flac"), &p).unwrap();
        assert_eq!((x.tags.title.as_str(), x.tags.artist.as_str(), x.tags.album.as_str(), x.tags.track.as_str(), x.len()), ("Same", "The Band", "Live", "3", s.list[2].at.len()));
        p.cancel.store(true, Relaxed);
        assert!(save_all(&s.sound, &s.labels(), &way, &d, &o, "flac", &p).unwrap_err().starts_with("Stopped. 0 of 3"));
        assert!(!std::fs::read_dir(&d).unwrap().any(|e| e.unwrap().path().extension().is_some_and(|e| e == "part")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
