//! The window: simple view with a few big buttons, full view with everything.

use crate::effects::{self, Effect, Kind, GROUPS};
use crate::files::{self, Done, Format, Job};
use crate::player::{Player, Shared};
use crate::meter::{self, Dial, Needle};
use crate::picture::{self, clock, Look, Visual};
use crate::settings::Settings;
use crate::sound::{self, from_db, Sound};
use crate::toolbar::{self, Tint};
use crate::theme::{self, letters, mono, reg, semibold, Palette};
use crate::widgets::{icon, primary, row, tool};
use crate::{icons, NAME};
use eframe::egui::{self, vec2, Align, Align2, Color32, Key, KeyboardShortcut, Layout, Modifiers, Rect, RichText, Sense, Ui};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct StartOptions {
    pub demo: bool,
    pub full: Option<bool>,
    pub theme: Option<String>,
    pub face: Option<String>,
    pub lamp: Option<String>,
    pub visual: Option<String>,
    pub letters: Option<f32>,
    pub zoom: Option<f32>,
    /// overlap, columns or rows: two demo sounds in windows.
    pub windows: Option<String>,
    pub dialog: String,
    /// Shows the window as if playing from this second.
    pub play: Option<f32>,
    pub file: Option<PathBuf>,
    /// Never reads or writes the user's settings.
    pub test: bool,
}

/// One open sound with everything that can be undone.
pub struct Doc {
    /// Different for every sound opened in this run.
    id: usize,
    pub name: String,
    pub sound: Sound,
    pub look: Look,
    /// Not saved since the last change.
    pub changed: bool,
    undo: Vec<(String, Sound, Range<usize>)>,
    redo: Vec<(String, Sound, Range<usize>)>,
}

impl Doc {
    pub fn new(name: &str, sound: Sound) -> Doc {
        Doc { id: 0, name: name.into(), look: Look::all(sound.len()), sound, changed: false, undo: vec![], redo: vec![] }
    }
    /// The chosen part, or everything when nothing is chosen.
    pub fn part(&self) -> Range<usize> {
        if self.look.select.is_empty() { 0..self.sound.len() } else { self.look.select.clone() }
    }
    fn fit(&mut self) {
        let n = self.sound.len();
        let s = &self.look.select;
        self.look.select = s.start.min(n)..s.end.min(n);
        self.look.cursor = self.look.cursor.min(n);
        let w = self.look.to - self.look.from;
        self.look.show(self.look.from, w, n);
    }
    pub fn change(&mut self, what: &str, new: Sound, select: Range<usize>) {
        let whole = self.look.to - self.look.from >= self.sound.len() as f64 - 1.0;
        let old = std::mem::replace(&mut self.sound, new);
        let sel = std::mem::replace(&mut self.look.select, select);
        self.changed = true;
        self.undo.push((what.into(), old, sel));
        self.redo.clear();
        if whole {
            (self.look.from, self.look.to) = (0.0, self.sound.len() as f64);
        }
        self.fit();
    }
    fn step(&mut self, back: bool) -> Option<String> {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let (what, s, sel) = from.pop()?;
        let whole = self.look.to - self.look.from >= self.sound.len() as f64 - 1.0;
        self.changed = true;
        let old = std::mem::replace(&mut self.sound, s);
        to.push((what.clone(), old, std::mem::replace(&mut self.look.select, sel)));
        if whole {
            (self.look.from, self.look.to) = (0.0, self.sound.len() as f64);
        }
        self.fit();
        Some(what)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Arrange { Overlap, Columns, Rows }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    Open, New, Save, Close, Undo, Redo, Cut, Copy, Paste, PasteNew, Mix, Delete, Trim, SelectAll, SelectNone,
    ZoomAll, ZoomIn, ZoomOut, ZoomSelect, Play, PlayPart, Stop, Start, End, Back, Forward, Record, Loop,
    Settings, About, Demo, Simple, Full, Quit, Fx(Kind), Tabs, Windows(Arrange), Toolbar,
}

#[derive(Default)]
pub enum Dialog {
    #[default]
    None,
    Settings,
    Save,
    About,
    Record,
    /// Which buttons the full view shows: 0 tools, 1 effects.
    Toolbar { row: usize },
    /// Unsaved work: close this sound, or everything.
    Leave { quit: bool },
    Effect { kind: Kind, values: Vec<f32>, after: bool },
}

pub struct App {
    pub set: Settings,
    saved: Settings,
    applied: Option<(String, String, u32, u32)>,
    pub docs: Vec<Doc>,
    pub now: usize,
    clip: Option<Sound>,
    pub dialog: Dialog,
    pub format: usize,
    pub note: String,
    playing: bool,
    stop_at: usize,
    looping: bool,
    volume: f32,
    balance: f32,
    speed: f32,
    dials: [Dial; 2],
    needles: [Needle; 2],
    visual: Visual,
    levels: [f32; 2],
    peaks: [f32; 2],
    test: bool,
    player: Option<Player>,
    /// Where the player was at the last look: a cursor that is somewhere else was moved by the user.
    seen: usize,
    pub job: Option<Job>,
    leaving: bool,
    count: usize,
    arrange: Arrange,
    /// Goes up with every new arrangement: the windows then start at their new places.
    arranged: usize,
    front: Option<usize>,
    frames: usize,
    placed: bool,
    pub rec: Option<crate::record::Recorder>,
}

const GREEN: Color32 = Color32::from_rgb(20, 220, 60);
const RED: Color32 = Color32::from_rgb(255, 48, 48);
const YELLOW: Color32 = Color32::from_rgb(255, 200, 40);

impl App {
    pub fn new(ctx: &egui::Context, o: StartOptions) -> App {
        let mut set = if o.test { Settings::default() } else { Settings::load() };
        let saved = set.clone();
        for (to, from) in [(&mut set.theme, o.theme), (&mut set.face, o.face), (&mut set.lamp, o.lamp), (&mut set.visual, o.visual)] {
            if let Some(v) = from { *to = v }
        }
        if let Some(v) = o.full { set.full = v }
        if let Some(v) = o.letters { set.letters = v }
        if let Some(v) = o.zoom { set.zoom = v }
        let mut a = App {
            set, saved, applied: None, docs: vec![], now: 0, clip: None, dialog: Dialog::None, format: 0, note: String::new(), playing: false, stop_at: 0, looping: false,
            volume: 1.0, balance: 0.0, speed: 1.0, dials: Default::default(), needles: Default::default(), visual: Visual::default(), levels: [0.0; 2], peaks: [0.0; 2], test: o.test, player: None, seen: 0, job: None, leaving: false, count: 0, arrange: Arrange::Overlap, arranged: 0, front: None, frames: 0, placed: false, rec: None,
        };
        a.look(ctx);
        if o.demo {
            a.run(ctx, Cmd::Demo);
        }
        if let Some(w) = o.windows {
            a.docs[0].name = "Music".into();
            a.run(ctx, Cmd::Demo);
            a.run(ctx, Cmd::Windows(match w.as_str() { "columns" => Arrange::Columns, "rows" => Arrange::Rows, _ => Arrange::Overlap }));
        }
        if let Some(f) = o.file {
            a.open(ctx, vec![f]);
        }
        if let (Some(t), Some(d)) = (o.play, a.docs.get_mut(a.now)) {
            d.look.cursor = ((t * d.sound.rate as f32) as usize).min(d.sound.len());
            let n = d.sound.len();
            d.look.select = n * 30 / 100..n * 84 / 100;
            (a.playing, a.stop_at) = (true, n);
            for _ in 0..80 {
                a.advance(0.02);
            }
        }
        a.dialog = match o.dialog.as_str() {
            "settings" => Dialog::Settings,
            "save" => Dialog::Save,
            "about" => Dialog::About,
            "record" => Dialog::Record,
            "toolbar" => Dialog::Toolbar { row: 0 },
            s => match s.strip_prefix("effect:").and_then(|n| effects::ALL.iter().find(|e| format!("{:?}", e.kind) == n)) {
                Some(e) => App::effect(e),
                None => Dialog::None,
            },
        };
        a
    }

    fn effect(e: &Effect) -> Dialog {
        Dialog::Effect { kind: e.kind, values: e.knobs.iter().map(|k| k.start).collect(), after: true }
    }

    fn look(&mut self, ctx: &egui::Context) {
        let s = &self.set;
        let key = (s.theme.clone(), s.face.clone(), (s.letters * 100.0) as u32, (s.zoom * 100.0) as u32);
        if self.applied.as_ref() == Some(&key) {
            return;
        }
        if self.applied.as_ref().is_none_or(|a| a.1 != key.1) {
            theme::install_fonts(ctx, &s.face);
        }
        theme::apply(ctx, &theme::palette(&s.theme), s.zoom, s.letters);
        self.applied = Some(key);
    }

    /// Moves the play position and everything that shows loudness.
    fn advance(&mut self, dt: f32) {
        let mut sample: Option<([f32; 2], [f32; 2])> = None;
        let mut heard: Option<(Range<usize>, u32)> = None;
        if self.playing && let Some(d) = self.docs.get_mut(self.now) {
            let part = if self.stop_at < d.sound.len() && !d.look.select.is_empty() { d.look.select.clone() } else { 0..self.stop_at };
            let mut over = false;
            if self.test {
                // Without a sound card: the clock moves the play position.
                d.look.cursor += ((dt * self.speed * d.sound.rate as f32) as usize).max(1);
                over = d.look.cursor >= self.stop_at.min(d.sound.len());
            } else if let Some(p) = &self.player {
                p.s.set(part, self.looping, self.volume, self.balance, self.speed);
                if d.look.cursor != self.seen {
                    p.s.jump(d.look.cursor);
                }
                d.look.cursor = p.s.at().min(d.sound.len());
                self.seen = d.look.cursor;
                if p.s.lost.load(Relaxed) {
                    self.note = "The speakers or headphones were changed. Press Play again.".into();
                    self.playing = false;
                }
                if p.s.over.load(Relaxed) {
                    self.playing = false;
                }
            } else {
                let s = Arc::new(Shared::default());
                s.set(part, self.looping, self.volume, self.balance, self.speed);
                s.start_at(d.look.cursor);
                self.seen = d.look.cursor;
                match Player::start(d.sound.clone(), s) {
                    Ok(p) => self.player = Some(p),
                    Err(e) => {
                        self.note = e;
                        self.playing = false;
                    }
                }
            }
            if over {
                if self.looping {
                    d.look.cursor = d.part().start;
                } else {
                    self.playing = false;
                    d.look.cursor = d.look.cursor.min(d.sound.len());
                }
            }
            let end = d.look.cursor;
            let r = end.saturating_sub(2048)..end;
            if !r.is_empty() {
                let mut avg = [0.0; 2];
                let mut top = [0.0f32; 2];
                for c in 0..2 {
                    let s = &d.sound.ch[c.min(d.sound.ch.len() - 1)].data[r.clone()];
                    let gain = self.volume * if c == 0 { 1.0 - self.balance.max(0.0) } else { 1.0 + self.balance.min(0.0) };
                    avg[c] = gain * s.iter().map(|v| v.abs()).sum::<f32>() / s.len() as f32;
                    top[c] = gain * s.iter().fold(0.0, |m, v| v.abs().max(m));
                }
                sample = Some((avg, top));
                heard = Some((r, d.sound.rate));
            }
        }
        if !self.playing {
            self.player = None;
        }
        let (avg, top) = sample.unwrap_or_default();
        for c in 0..2 {
            self.needles[c].step(avg[c], top[c], dt);
            self.levels[c] = top[c].max(self.levels[c] - dt * 1.4);
            self.peaks[c] = top[c].max(self.peaks[c] - dt * 0.25);
        }
        let data = heard.as_ref().map(|(r, _)| &self.docs[self.now].sound.ch[0].data[r.clone()]);
        self.visual.feed(data, heard.as_ref().map_or(44100, |h| h.1), dt);
    }

    fn can(&self, c: Cmd) -> bool {
        let d = self.docs.get(self.now);
        let sel = d.is_some_and(|d| !d.look.select.is_empty());
        match c {
            Cmd::Undo => d.is_some_and(|d| !d.undo.is_empty()),
            Cmd::Redo => d.is_some_and(|d| !d.redo.is_empty()),
            Cmd::Cut | Cmd::Copy | Cmd::Delete | Cmd::Trim | Cmd::ZoomSelect | Cmd::SelectNone | Cmd::PlayPart => sel,
            Cmd::Paste | Cmd::Mix => d.is_some() && self.clip.is_some(),
            Cmd::PasteNew => self.clip.is_some(),
            Cmd::Open | Cmd::New | Cmd::Record | Cmd::Settings | Cmd::About | Cmd::Demo | Cmd::Simple | Cmd::Full | Cmd::Quit | Cmd::Loop | Cmd::Tabs | Cmd::Toolbar => true,
            _ => d.is_some(),
        }
    }

    pub fn run(&mut self, ctx: &egui::Context, c: Cmd) {
        if !self.can(c) {
            return;
        }
        self.note.clear();
        let clip = self.clip.clone();
        match c {
            Cmd::Open => self.ask_open(ctx),
            Cmd::New => self.add(Doc::new("New sound", Sound::new(44100, vec![vec![0.0; 44100 * 10]; 2]))),
            Cmd::Demo => self.add(Doc::new("Demo song", sound::demo(40.0))),
            Cmd::Save => self.dialog = Dialog::Save,
            Cmd::Settings => self.dialog = Dialog::Settings,
            Cmd::About => self.dialog = Dialog::About,
            Cmd::Record => {
                self.playing = false;
                self.dialog = Dialog::Record;
            }
            Cmd::Toolbar => self.dialog = Dialog::Toolbar { row: 0 },
            Cmd::Tabs => self.set.windows = false,
            Cmd::Windows(how) => {
                self.set.windows = true;
                self.arrange = how;
                self.arranged += 1;
                self.front = Some(self.docs[self.now].id);
            }
            Cmd::Simple => self.set.full = false,
            Cmd::Full => self.set.full = true,
            Cmd::Close if self.docs[self.now].changed => self.dialog = Dialog::Leave { quit: false },
            Cmd::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Loop => self.looping = !self.looping,
            Cmd::PasteNew => self.add(Doc::new("New sound", clip.unwrap())),
            Cmd::Fx(kind) => {
                let e = effects::get(kind);
                if e.knobs.is_empty() && !e.ai && ready(kind) { self.apply(kind, &[]) } else { self.dialog = App::effect(e) }
            }
            _ => self.edit(c, clip),
        }
    }

    fn add(&mut self, mut d: Doc) {
        self.playing = false;
        self.count += 1;
        d.id = self.count;
        self.front = Some(d.id);
        self.docs.push(d);
        self.now = self.docs.len() - 1;
    }

    fn edit(&mut self, c: Cmd, clip: Option<Sound>) {
        let Some(d) = self.docs.get_mut(self.now) else { return };
        let (sel, len, rate) = (d.look.select.clone(), d.sound.len(), d.sound.rate as usize);
        match c {
            Cmd::Undo | Cmd::Redo => {
                self.playing = false;
                if let Some(w) = d.step(c == Cmd::Undo) {
                    self.note = format!("{}: {w}", if c == Cmd::Undo { "Undone" } else { "Done again" });
                }
            }
            Cmd::Cut | Cmd::Copy | Cmd::Delete => {
                if c != Cmd::Delete {
                    self.clip = Some(d.sound.part(sel.clone()));
                }
                if c != Cmd::Copy {
                    self.playing = false;
                    let new = d.sound.without(sel.clone());
                    d.change(if c == Cmd::Cut { "Cut" } else { "Delete" }, new, 0..0);
                    d.look.cursor = sel.start;
                } else {
                    self.note = "Copied. Click where it should go, then press Paste.".into();
                }
            }
            Cmd::Paste | Cmd::Mix => {
                let clip = clip.unwrap();
                self.playing = false;
                let at = if sel.is_empty() { d.look.cursor..d.look.cursor } else if c == Cmd::Paste { sel } else { sel.start..sel.start };
                let n = clip.len();
                if c == Cmd::Paste {
                    let new = d.sound.with(at.clone(), &clip);
                    d.change("Paste", new, at.start..at.start + n);
                } else {
                    let r = at.start..(at.start + n).min(len);
                    let mut over = d.sound.part(r.clone());
                    for (i, ch) in over.ch.iter_mut().enumerate() {
                        let o = &clip.ch[i.min(clip.ch.len() - 1)].data;
                        *ch = sound::Channel::new(ch.data.iter().zip(o.iter()).map(|(a, b)| a + b).collect());
                    }
                    let new = d.sound.with(r.clone(), &over);
                    d.change("Mix", new, r);
                }
            }
            Cmd::Trim => {
                self.playing = false;
                let new = d.sound.part(sel);
                d.change("Keep only this", new, 0..0);
                d.look = Look::all(d.sound.len());
            }
            Cmd::SelectAll => d.look.select = 0..len,
            Cmd::SelectNone => d.look.select = 0..0,
            Cmd::ZoomAll => d.look.show(0.0, len as f64, len),
            Cmd::ZoomIn | Cmd::ZoomOut => {
                let at = if sel.is_empty() { (d.look.from + d.look.to) / 2.0 } else { (sel.start + sel.end) as f64 / 2.0 };
                d.look.zoom(if c == Cmd::ZoomIn { 0.5 } else { 2.0 }, at, len);
            }
            Cmd::ZoomSelect => d.look.show(sel.start as f64, sel.len() as f64, len),
            Cmd::Play | Cmd::PlayPart => {
                if c == Cmd::Play && self.playing {
                    self.playing = false;
                    return;
                }
                self.stop_at = len;
                if c == Cmd::PlayPart {
                    d.look.cursor = sel.start;
                    self.stop_at = sel.end;
                } else if d.look.cursor + 1 >= len {
                    d.look.cursor = 0;
                }
                self.playing = true;
                // A new start: the old player may stand somewhere else.
                self.player = None;
            }
            Cmd::Stop => {
                self.playing = false;
                d.look.cursor = sel.start;
            }
            Cmd::Start => d.look.cursor = 0,
            Cmd::End => d.look.cursor = len,
            Cmd::Back => d.look.cursor = d.look.cursor.saturating_sub(rate * 5),
            Cmd::Forward => d.look.cursor = (d.look.cursor + rate * 5).min(len),
            Cmd::Close => {
                self.playing = false;
                self.docs.remove(self.now);
                self.now = self.now.min(self.docs.len().saturating_sub(1));
            }
            _ => {}
        }
    }

    fn ask_open(&mut self, ctx: &egui::Context) {
        let ask = rfd::AsyncFileDialog::new().add_filter("Sound files", &files::READS).add_filter("All files", &["*"]).pick_files();
        self.job = Some(Job::start("Choose one or more sound files".into(), ctx.clone(), move |p| match files::wait(ask) {
            Some(f) => files::open_all(f.iter().map(|f| f.path().to_path_buf()).collect(), p),
            None => Ok(Done::Nothing),
        }));
    }

    pub fn open(&mut self, ctx: &egui::Context, f: Vec<PathBuf>) {
        let what = match &f[..] { [one] => format!("Opening {}", one.file_name().unwrap_or_default().to_string_lossy()), _ => format!("Opening {} files", f.len()) };
        self.job = Some(Job::start(what, ctx.clone(), move |p| files::open_all(f, p)));
    }

    pub fn ask_save(&mut self, ctx: &egui::Context, format: Format, end: &'static str) {
        let Some(d) = self.docs.get(self.now) else { return };
        let stem = std::path::Path::new(&d.name).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ask = rfd::AsyncFileDialog::new().add_filter(end.to_uppercase(), &[end]).set_file_name(format!("{stem}.{end}")).save_file();
        let sound = d.sound.clone();
        self.job = Some(Job::start("Saving".into(), ctx.clone(), move |p| match files::wait(ask) {
            Some(f) => {
                let mut path = f.path().to_path_buf();
                if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case(end)) {
                    let mut n = path.into_os_string();
                    n.push(format!(".{end}"));
                    path = n.into();
                    if path.exists() {
                        return Err(format!("There is already a file with the name {}. Nothing was changed; choose another name.", path.display()));
                    }
                }
                files::save(&sound, format, &path, p).map(|()| Done::Saved(path))
            }
            None => Ok(Done::Nothing),
        }));
    }

    fn job_done(&mut self) {
        let Some(r) = self.job.as_ref().and_then(|j| j.result.try_recv().ok()) else { return };
        self.job = None;
        match r {
            Ok(Done::Opened(list, notes)) => {
                for (path, s) in list {
                    self.add(Doc::new(&path.file_name().unwrap_or_default().to_string_lossy(), s));
                }
                self.note = notes.join(" ");
            }
            Ok(Done::Saved(path)) => {
                let d = &mut self.docs[self.now];
                d.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                d.changed = false;
                self.note = format!("Saved: {}", path.display());
            }
            Ok(Done::Recorded(list)) => {
                for (name, s) in list {
                    let mut d = Doc::new(&name, s);
                    d.changed = true;
                    self.add(d);
                }
                self.note = "Recorded. It is not saved yet.".into();
            }
            Ok(Done::Nothing) => {}
            Err(e) if e.is_empty() => self.note = "Stopped. Nothing was changed.".into(),
            Err(e) => self.note = e,
        }
    }

    /// Ends the recording and makes the new sounds.
    pub fn recorded(&mut self, ctx: &egui::Context) {
        let Some(mut r) = self.rec.take() else { return };
        let (list, separate) = (r.stop(), r.separate);
        if !list.is_empty() {
            self.job = Some(Job::start("Preparing the recording".into(), ctx.clone(), move |_| {
                Ok(Done::Recorded(if separate { list } else { vec![("Recording".into(), crate::record::mix(&list).ok_or("Nothing was recorded.")?)] }))
            }));
        }
    }

    pub fn testing(&self) -> bool {
        self.test
    }

    /// Closes without saving, after the question.
    pub fn leave(&mut self, ctx: &egui::Context, quit: bool) {
        if quit {
            self.leaving = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            self.edit(Cmd::Close, None);
        }
    }

    pub fn apply(&mut self, kind: Kind, v: &[f32]) {
        self.playing = false;
        let Some(d) = self.docs.get_mut(self.now) else { return };
        let r = d.part();
        let s = &d.sound;
        let new = match kind {
            Kind::Volume => s.shaped(r.clone(), |x, _| x * from_db(v[0])),
            Kind::FadeIn => s.shaped(r.clone(), |x, k| x * (v[0] / 100.0 + (1.0 - v[0] / 100.0) * k)),
            Kind::FadeOut => s.shaped(r.clone(), |x, k| x * (1.0 - (1.0 - v[0] / 100.0) * k)),
            Kind::Level => {
                let top = s.loudest(r.clone());
                if top < 1e-6 {
                    self.note = "This part is silent: there is nothing to make louder.".into();
                    return;
                }
                s.shaped(r.clone(), |x, _| x * from_db(v[0]) / top)
            }
            Kind::Silence => s.shaped(r.clone(), |_, _| 0.0),
            Kind::Reverse => s.reversed(r.clone()),
            Kind::Swap if s.ch.len() == 2 => {
                let other = Sound { rate: s.rate, ch: vec![s.ch[1].clone(), s.ch[0].clone()] }.part(r.clone());
                s.with(r.clone(), &other)
            }
            _ => return,
        };
        let sel = d.look.select.clone();
        let name = effects::get(kind).name;
        d.change(name, new, sel);
        self.note = format!("Done: {name}. Not what you wanted? Press Undo.");
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || !matches!(self.dialog, Dialog::None) || self.job.is_some() {
            return;
        }
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let keys = [
            (shift, Key::Z, Cmd::Redo), (Modifiers::COMMAND, Key::Z, Cmd::Undo), (Modifiers::COMMAND, Key::Y, Cmd::Redo), (Modifiers::COMMAND, Key::O, Cmd::Open), (Modifiers::COMMAND, Key::N, Cmd::New),
            (Modifiers::COMMAND, Key::S, Cmd::Save), (Modifiers::COMMAND, Key::A, Cmd::SelectAll), (Modifiers::COMMAND, Key::T, Cmd::Trim), (Modifiers::COMMAND, Key::M, Cmd::Mix), (Modifiers::COMMAND, Key::W, Cmd::Close),
            (Modifiers::NONE, Key::Delete, Cmd::Delete), (Modifiers::NONE, Key::Space, Cmd::Play), (Modifiers::NONE, Key::Home, Cmd::Start), (Modifiers::NONE, Key::End, Cmd::End),
            (Modifiers::NONE, Key::ArrowLeft, Cmd::Back), (Modifiers::NONE, Key::ArrowRight, Cmd::Forward), (Modifiers::NONE, Key::ArrowUp, Cmd::ZoomIn), (Modifiers::NONE, Key::ArrowDown, Cmd::ZoomOut),
        ];
        for (m, k, c) in keys {
            if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k))) {
                self.run(ctx, c);
            }
        }
        // Cut, copy and paste arrive as events of their own.
        let ev: Vec<Cmd> = ctx.input(|i| i.events.iter().filter_map(|e| match e {
            egui::Event::Cut => Some(Cmd::Cut),
            egui::Event::Copy => Some(Cmd::Copy),
            egui::Event::Paste(_) => Some(Cmd::Paste),
            _ => None,
        }).collect());
        for c in ev {
            self.run(ctx, c);
        }
    }

    pub fn frame(&mut self, ctx: &egui::Context) {
        self.look(ctx);
        let p = theme::palette(&self.set.theme);
        // On a small screen the window takes all of it.
        if !self.placed && let Some(m) = ctx.input(|i| i.viewport().monitor_size) {
            self.placed = true;
            if m.x < 1330.0 || m.y < 900.0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
        self.job_done();
        self.keys(ctx);
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if self.job.is_none() && !dropped.is_empty() {
            self.open(ctx, dropped);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.leaving && (self.job.is_some() || self.rec.as_ref().is_some_and(|r| r.since.is_some()) || self.docs.iter().any(|d| d.changed)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.rec.as_ref().is_some_and(|r| r.since.is_some()) {
                self.note = "Still recording: press Stop first.".into();
            } else if self.job.is_none() {
                self.dialog = Dialog::Leave { quit: true };
            }
        }
        if !self.test {
            self.advance(ctx.input(|i| i.stable_dt).min(0.1));
        }
        let mut cmd = None;
        self.menu(ctx, &p, &mut cmd);
        if self.docs.is_empty() {
            self.start_page(ctx, &p, &mut cmd);
        } else {
            self.tools(ctx, &p, &mut cmd);
            self.status(ctx, &p);
            self.desk(ctx, &p, &mut cmd);
            if !self.set.full {
                self.side(ctx, &p, &mut cmd);
            }
            self.main(ctx, &p);
        }
        crate::dialogs::show(self, ctx, &p);
        if let Some(c) = cmd {
            self.run(ctx, c);
        }
        if self.playing || self.needles.iter().any(Needle::moving) || self.visual.moving() {
            ctx.request_repaint();
        }
        if !self.test && self.set != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            if let Err(e) = self.set.save() {
                self.note = format!("The settings could not be saved: {e}");
            }
            self.saved = self.set.clone();
        }
    }

    fn menu(&mut self, ctx: &egui::Context, p: &Palette, cmd: &mut Option<Cmd>) {
        egui::TopBottomPanel::top("menu").frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(8, 4))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let item = |ui: &mut Ui, a: &App, i: &str, t: &str, key: &str, c: Cmd, cmd: &mut Option<Cmd>| {
                    if ui.add_enabled(a.can(c), egui::Button::new(format!("{i}  {t}")).shortcut_text(key)).clicked() {
                        *cmd = Some(c);
                    }
                };
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        item(ui, self, icons::NEW, "New sound", "Ctrl+N", Cmd::New, cmd);
                        item(ui, self, icons::OPEN, "Open…", "Ctrl+O", Cmd::Open, cmd);
                        item(ui, self, icons::RECORD, "Record…", "", Cmd::Record, cmd);
                        item(ui, self, icons::SAVE, "Save…", "Ctrl+S", Cmd::Save, cmd);
                        ui.separator();
                        item(ui, self, icons::X, "Close this sound", "Ctrl+W", Cmd::Close, cmd);
                        item(ui, self, icons::MUSIC, "Open the demo sound", "", Cmd::Demo, cmd);
                        ui.separator();
                        item(ui, self, icons::X, "Exit", "", Cmd::Quit, cmd);
                    });
                    ui.menu_button("Edit", |ui| {
                        for (i, t, k, c) in [(icons::UNDO, "Undo", "Ctrl+Z", Cmd::Undo), (icons::REDO, "Redo", "Ctrl+Y", Cmd::Redo), (icons::CUT, "Cut", "Ctrl+X", Cmd::Cut), (icons::COPY, "Copy", "Ctrl+C", Cmd::Copy),
                            (icons::PASTE, "Paste", "Ctrl+V", Cmd::Paste), (icons::PASTE_NEW, "Paste as a new sound", "", Cmd::PasteNew), (icons::MIX, "Mix over what is there", "Ctrl+M", Cmd::Mix), (icons::TRASH, "Delete", "Del", Cmd::Delete),
                            (icons::TRIM, "Keep only this part", "Ctrl+T", Cmd::Trim), (icons::SELECT_ALL, "Select everything", "Ctrl+A", Cmd::SelectAll), (icons::X, "Select nothing", "", Cmd::SelectNone)] {
                            item(ui, self, i, t, k, c, cmd);
                        }
                    });
                    ui.menu_button("Effects", |ui| {
                        for g in GROUPS {
                            ui.menu_button(g, |ui| {
                                for e in effects::ALL.iter().filter(|e| e.group == g) {
                                    item(ui, self, e.icon, if self.set.full { e.studio } else { e.name }, "", Cmd::Fx(e.kind), cmd);
                                }
                            });
                        }
                    });
                    ui.menu_button("View", |ui| {
                        for (i, t, k, c) in [(icons::ZOOM_ALL, "Show everything", "", Cmd::ZoomAll), (icons::ZOOM_IN, "Closer", "Up", Cmd::ZoomIn), (icons::ZOOM_OUT, "Further away", "Down", Cmd::ZoomOut), (icons::ZOOM_SEL, "Show the chosen part", "", Cmd::ZoomSelect)] {
                            item(ui, self, i, t, k, c, cmd);
                        }
                        ui.separator();
                        item(ui, self, icons::PENCIL, "Customise the toolbar…", "", Cmd::Toolbar, cmd);
                    });
                    ui.menu_button("Window", |ui| {
                        for (i, t, c) in [(icons::WINDOW, "Tabs: one big picture", Cmd::Tabs), (icons::CASCADE, "Overlapping windows", Cmd::Windows(Arrange::Overlap)), (icons::COLUMNS, "Side by side", Cmd::Windows(Arrange::Columns)), (icons::ROWS, "One above the other", Cmd::Windows(Arrange::Rows))] {
                            item(ui, self, i, t, "", c, cmd);
                        }
                        ui.separator();
                        for i in 0..self.docs.len() {
                            if ui.selectable_label(i == self.now, format!("{}  {}", icons::FILE_MUSIC, self.docs[i].name)).clicked() {
                                self.activate(i);
                                self.front = Some(self.docs[i].id);
                                ui.close();
                            }
                        }
                    });
                    if ui.button("Settings").clicked() {
                        *cmd = Some(Cmd::Settings);
                    }
                    if ui.button("About").clicked() {
                        *cmd = Some(Cmd::About);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (full, t, hint) in [(true, "Full", "Every tool, for people who know sound"), (false, "Simple", "A few big buttons")] {
                        if ui.selectable_label(self.set.full == full, RichText::new(t).font(semibold(12.5))).on_hover_text(hint).clicked() {
                            *cmd = Some(if full { Cmd::Full } else { Cmd::Simple });
                        }
                    }
                });
            });
        });
    }

    fn start_page(&mut self, ctx: &egui::Context, p: &Palette, cmd: &mut Option<Cmd>) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg).inner_margin(24.0)).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() * 0.12).min(90.0));
                    ui.label(RichText::new(NAME).font(semibold(34.0)));
                    ui.label(RichText::new("What would you like to do?").font(reg(17.0)).color(p.text_muted));
                    ui.add_space(26.0);
                    let cards = [
                        (icons::OPEN, YELLOW, "Open a sound", "Music, a voice note, any sound file", Cmd::Open),
                        (icons::MIC, RED, "Record", "Your voice or anything the microphone hears", Cmd::Record),
                        (icons::CLEAN, GREEN, "Fix a recording", "Remove hiss, humming, clicks", Cmd::Open),
                    ];
                    let k = letters();
                    let w = ((ui.available_width() - 40.0) / 3.0).min(270.0 * k);
                    ui.allocate_ui_with_layout(vec2(w * 3.0 + 40.0, 180.0 * k), Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 20.0;
                        for (i, c, t, s, to) in cards {
                            let (rect, r) = ui.allocate_exact_size(vec2(w, 176.0 * k), Sense::click());
                            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t));
                            let edge = if r.hovered() || r.has_focus() { c } else { p.border_strong };
                            ui.painter().rect(rect, 12.0, if r.hovered() { p.raised } else { p.card }, egui::Stroke::new(1.5_f32, edge), egui::StrokeKind::Inside);
                            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(12.0)).layout(Layout::top_down(Align::Center)));
                            inner.add_space(12.0);
                            inner.label(RichText::new(i).font(reg(50.0)).color(c));
                            inner.add_space(6.0);
                            inner.add(egui::Label::new(RichText::new(t).font(semibold(17.0))).selectable(false));
                            inner.add(egui::Label::new(RichText::new(s).font(reg(12.0)).color(p.text_muted)).selectable(false).wrap());
                            if r.clicked() {
                                *cmd = Some(to);
                            }
                        }
                    });
                    ui.add_space(22.0);
                    if ui.button(format!("{}  Just try it with a demo sound", icons::MUSIC)).clicked() {
                        *cmd = Some(Cmd::Demo);
                    }
                    ui.add_space(12.0);
                    let t = if self.note.is_empty() { "You cannot break anything: every step can be undone, and your file stays as it is until you save." } else { &self.note };
                    ui.label(RichText::new(t).color(if self.note.is_empty() { p.text_muted } else { p.caution }));
                });
            });
        });
    }

    fn tools(&mut self, ctx: &egui::Context, p: &Palette, cmd: &mut Option<Cmd>) {
        let blue = p.accent;
        if self.set.full {
            return self.full_tools(ctx, p, cmd);
        }
        // Big buttons only when they fit in one row and leave room for the picture.
        let room = ctx.content_rect().size() / letters().max(1.0);
        let big = room.x > 1200.0 && room.y > 690.0;
        egui::TopBottomPanel::top("tools").frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(8, 5))).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(if big { 5.0 } else { 1.0 }, 4.0);
                let list = [
                    (icons::OPEN, "Open", YELLOW, Cmd::Open, "Open sound files"), (icons::RECORD, "Record", RED, Cmd::Record, "Record a voice, a program or the whole computer"), (icons::SAVE, "Save", blue, Cmd::Save, "Save as MP3, WAV, FLAC and more"),
                    ("", "", blue, Cmd::Open, ""), (icons::UNDO, "Undo", blue, Cmd::Undo, "Take back the last step (Ctrl+Z)"), (icons::REDO, "Redo", blue, Cmd::Redo, "Do it again (Ctrl+Y)"),
                    ("", "", blue, Cmd::Open, ""), (icons::CUT, "Cut", p.text, Cmd::Cut, "Take the chosen part out, to paste it somewhere else"), (icons::COPY, "Copy", p.text, Cmd::Copy, "Copy the chosen part"), (icons::PASTE, "Paste", p.text, Cmd::Paste, "Put it in at the yellow line"),
                    (icons::TRASH, "Delete", RED, Cmd::Delete, "Throw the chosen part away"), (icons::TRIM, "Keep this", GREEN, Cmd::Trim, "Keep only the chosen part, remove the rest"),
                    ("", "", blue, Cmd::Open, ""), (icons::ZOOM_IN, "Closer", p.text, Cmd::ZoomIn, "Closer (mouse wheel)"), (icons::ZOOM_OUT, "Further", p.text, Cmd::ZoomOut, "Further away (mouse wheel)"), (icons::ZOOM_ALL, "Show all", p.text, Cmd::ZoomAll, "Show the whole sound"),
                ];
                for (i, t, c, to, hint) in list {
                    if i.is_empty() {
                        ui.add_space(3.0);
                        ui.separator();
                        ui.add_space(3.0);
                    } else if tool(ui, p, i, t, c, self.can(to), big, hint).clicked() {
                        *cmd = Some(to);
                    }
                }
            });
        });
    }

    /// The buttons of the full view, as the user arranged them.
    fn full_tools(&mut self, ctx: &egui::Context, p: &Palette, cmd: &mut Option<Cmd>) {
        let row = |own: &[String], r: usize| if own.is_empty() { toolbar::usual(r) } else { own.to_vec() };
        let (tools, fx) = (row(&self.set.tools, 0), row(&self.set.effects, 1));
        egui::TopBottomPanel::top("tools").frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(8, 5))).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(1.0, 4.0);
                for id in &tools {
                    let Some(t) = toolbar::tool(id) else {
                        ui.add_space(3.0);
                        ui.separator();
                        ui.add_space(3.0);
                        continue;
                    };
                    let c = match t.tint { Tint::Text => p.text, Tint::Accent => p.accent, Tint::Green => GREEN, Tint::Red => RED, Tint::Yellow => YELLOW, Tint::Faint => p.text_muted };
                    if tool(ui, p, t.icon, t.label, c, self.can(t.cmd), false, t.hint).clicked() {
                        *cmd = Some(t.cmd);
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                for id in &fx {
                    let Some(e) = toolbar::effect(id) else {
                        ui.separator();
                        continue;
                    };
                    let g = GROUPS.iter().position(|g| *g == e.group).unwrap_or(0);
                    if icon(ui, p, e.icon, [p.accent, GREEN, YELLOW, RED][g], 32.0, self.can(Cmd::Fx(e.kind)), &format!("{}\n{}", e.studio, e.what)).clicked() {
                        *cmd = Some(Cmd::Fx(e.kind));
                    }
                }
                if icon(ui, p, icons::PENCIL, p.text_faint, 26.0, true, "Choose the buttons and their order").clicked() {
                    *cmd = Some(Cmd::Toolbar);
                }
            });
        });
    }

    fn transport(&mut self, ui: &mut Ui, p: &Palette, cmd: &mut Option<Cmd>) {
        let s = if self.set.full { 36.0 } else { 44.0 };
        let blue = p.accent;
        ui.spacing_mut().item_spacing.x = 3.0;
        let play = if self.playing { icons::PAUSE } else { icons::PLAY };
        let mut b = |ui: &mut Ui, a: &App, i: &str, c: Color32, to: Cmd, hint: &str| {
            if icon(ui, p, i, c, s, a.can(to), hint).clicked() {
                *cmd = Some(to);
            }
        };
        b(ui, self, play, GREEN, Cmd::Play, "Play or pause (space bar)");
        b(ui, self, icons::STOP, blue, Cmd::Stop, "Stop");
        b(ui, self, icons::EAR, GREEN, Cmd::PlayPart, "Play only the chosen part");
        b(ui, self, icons::TO_START, blue, Cmd::Start, "To the beginning");
        b(ui, self, icons::REWIND, blue, Cmd::Back, "5 seconds back");
        b(ui, self, icons::FORWARD, blue, Cmd::Forward, "5 seconds forward");
        b(ui, self, icons::TO_END, blue, Cmd::End, "To the end");
        let c = if self.looping { YELLOW } else { p.text_faint };
        b(ui, self, icons::LOOP_, c, Cmd::Loop, "Again and again");
        b(ui, self, icons::RECORD, RED, Cmd::Record, "Record");
    }

    /// Lower part: buttons for playing, clock, level bar, faders, needle meters.
    fn desk(&mut self, ctx: &egui::Context, p: &Palette, cmd: &mut Option<Cmd>) {
        let full = self.set.full;
        let tall = ctx.content_rect().height() / letters().max(1.0) > 700.0;
        let h = match (full, tall) { (true, true) => 176.0, (true, false) => 100.0, (false, true) => 156.0, (false, false) => 100.0 };
        egui::TopBottomPanel::bottom("desk").show_separator_line(false).frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(8, 6))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                self.transport(ui, p, cmd);
                let d = &self.docs[self.now];
                let t = d.sound.seconds(d.look.cursor);
                let (r, _) = ui.allocate_exact_size(vec2(148.0 * letters().max(1.0), 34.0 * letters().max(1.0)), Sense::hover());
                ui.painter().rect(r, 4.0, Color32::from_rgb(2, 10, 4), egui::Stroke::new(1.0_f32, p.border_strong), egui::StrokeKind::Inside);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, format!("{:0>7}", clock(t, 1)), mono(23.0), Color32::from_rgb(40, 255, 90));
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                picture::level_bar(ui, r, self.levels, self.peaks, p);
            });
            ui.add_space(3.0);
            let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
            let left = if full { 210.0 } else { 180.0 };
            let mut f = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(area.min, vec2(left, h))).layout(Layout::top_down(Align::Min)));
            f.spacing_mut().item_spacing.y = if tall { 10.0 } else { 0.0 };
            if tall { f.add_space(6.0) }
            egui::ScrollArea::vertical().show(&mut f, |f| picture::faders(f, p, &mut self.volume, &mut self.balance, &mut self.speed, left - 12.0));
            let rest = Rect::from_min_max(area.min + vec2(left + 6.0, 0.0), area.max);
            // Two needle meters side by side, the other picture takes what is left.
            let wide = (h * 1.72).min(rest.width() * 0.31);
            for c in 0..2 {
                let r = Rect::from_min_size(rest.min + vec2(c as f32 * (wide + 5.0), 0.0), vec2(wide, h));
                meter::show(ui, r, &mut self.dials[c], &self.needles[c], ["LEFT", "RIGHT"][c], &self.set.lamp, p);
            }
            let pic = Rect::from_min_max(rest.min + vec2(2.0 * (wide + 5.0), 0.0), rest.max);
            let d = &self.docs[self.now];
            let end = d.look.cursor.min(d.sound.len());
            let data = self.playing.then(|| &d.sound.ch[0].data[end.saturating_sub(1024)..end]);
            self.visual.show(ui, pic, &self.set.visual, data, p);
            let r = ui.interact(pic, ui.id().with("visual"), Sense::click()).on_hover_text("Click for another picture");
            if r.clicked() {
                let i = picture::VISUALS.iter().position(|v| v.0 == self.set.visual).unwrap_or(0);
                self.set.visual = picture::VISUALS[(i + 1) % picture::VISUALS.len()].0.into();
            }
        });
    }

    fn status(&mut self, ctx: &egui::Context, p: &Palette) {
        let d = &self.docs[self.now];
        let sel = &d.look.select;
        let t = |i: usize| clock(d.sound.seconds(i), 2);
        egui::TopBottomPanel::bottom("status").frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(10, 4))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let hint = if !self.note.is_empty() { self.note.clone() }
                    else if sel.is_empty() { "Hold the left mouse button and drag over the picture to choose a part. Right click: start or end here.".into() }
                    else if self.set.full { String::new() }
                    else { "Now pick what to do with the blue part. Drag the { } handles to change it.".into() };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.set.full {
                        ui.label(RichText::new(format!("{} · {} Hz", if d.sound.ch.len() == 1 { "Mono" } else { "Stereo" }, d.sound.rate)).font(mono(11.5)).color(p.text_muted));
                        ui.separator();
                    }
                    ui.label(RichText::new(format!("Length {}", t(d.sound.len()))).font(mono(11.5)));
                    if !sel.is_empty() {
                        ui.separator();
                        ui.label(RichText::new(format!("Chosen {} to {} ({})", t(sel.start), t(sel.end), t(sel.len()))).font(mono(11.5)).color(p.accent));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(hint).color(if self.note.is_empty() { p.text_muted } else { p.caution })).truncate());
                    });
                });
            });
        });
    }

    /// Simple view: the things people want, in plain words.
    fn side(&mut self, ctx: &egui::Context, p: &Palette, cmd: &mut Option<Cmd>) {
        egui::SidePanel::right("side").resizable(false).exact_width(262.0 * letters().max(1.0)).frame(egui::Frame::new().fill(p.panel).inner_margin(10.0)).show(ctx, |ui| {
            let chosen = !self.docs[self.now].look.select.is_empty();
            ui.label(RichText::new("What should happen?").font(semibold(15.0)));
            ui.label(RichText::new(if chosen { "Works on the blue part." } else { "Works on the whole sound." }).font(reg(11.5)).color(p.text_muted));
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                let list = [
                    (Kind::Restore, "Hiss, humming and clicks in one go", GREEN), (Kind::Hiss, "Fan, tape noise, wind", GREEN), (Kind::Volume, "Turn it up or down", p.accent), (Kind::Level, "As loud as it can be, safely", p.accent),
                    (Kind::FadeIn, "Start softly", p.accent), (Kind::FadeOut, "End softly", p.accent), (Kind::Voice, "For talking and interviews", YELLOW), (Kind::Equalizer, "Deeper, warmer, brighter", YELLOW),
                    (Kind::Speed, "Voices keep their height", YELLOW), (Kind::NoVoice, "Make a karaoke song", RED),
                ];
                for (k, sub, color) in list {
                    let e = effects::get(k);
                    if row(ui, p, e.icon, color, e.name, sub, true).on_hover_text(e.what).clicked() {
                        *cmd = Some(Cmd::Fx(k));
                    }
                }
                ui.menu_button("More…", |ui| {
                    for e in effects::ALL.iter().filter(|e| !list.iter().any(|l| l.0 == e.kind)) {
                        if ui.button(format!("{}  {}", e.icon, e.name)).on_hover_text(e.what).clicked() {
                            *cmd = Some(Cmd::Fx(e.kind));
                        }
                    }
                });
            });
        });
    }

    fn activate(&mut self, i: usize) {
        if i != self.now {
            self.now = i;
            self.playing = false;
        }
    }

    fn main(&mut self, ctx: &egui::Context, p: &Palette) {
        let w = theme::wave(&self.set.theme);
        let mut cmd = None;
        let windows = self.set.windows;
        let area = egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 4 })).show(ctx, |ui| {
            if windows {
                return ui.max_rect();
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for i in 0..self.docs.len() {
                    if ui.selectable_label(i == self.now, self.title(i)).clicked() {
                        self.activate(i);
                    }
                    if i == self.now && icon(ui, p, icons::X, RED, 20.0, true, "Close this sound").clicked() {
                        cmd = Some(Cmd::Close);
                    }
                }
                if self.docs.len() > 1 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (i, t, how) in [(icons::ROWS, "Windows, one above the other", Arrange::Rows), (icons::COLUMNS, "Windows, side by side", Arrange::Columns), (icons::CASCADE, "Overlapping windows", Arrange::Overlap)] {
                            if icon(ui, p, i, p.text_muted, 24.0, true, t).clicked() {
                                cmd = Some(Cmd::Windows(how));
                            }
                        }
                    });
                }
            });
            let playing = self.playing;
            if let Some(d) = self.docs.get_mut(self.now) && picture::show(ui, &d.sound, &mut d.look, playing, &w, self.set.full) {
                self.playing = false;
                cmd = Some(Cmd::Play);
            }
            ui.max_rect()
        }).inner;
        if windows {
            self.windows(ctx, p, &w, area, &mut cmd);
        }
        if let Some(c) = cmd {
            self.run(ctx, c);
        }
    }

    fn title(&self, i: usize) -> String {
        let d = &self.docs[i];
        format!("{}  {}{}", icons::FILE_MUSIC, d.name, if d.changed { " *" } else { "" })
    }

    /// Where window `i` starts in the chosen arrangement.
    fn place(&self, i: usize, area: Rect) -> Rect {
        let n = self.docs.len();
        match self.arrange {
            Arrange::Columns => Rect::from_min_size(area.min + vec2(area.width() / n as f32 * i as f32, 0.0), vec2(area.width() / n as f32, area.height())),
            Arrange::Rows => Rect::from_min_size(area.min + vec2(0.0, area.height() / n as f32 * i as f32), vec2(area.width(), area.height() / n as f32)),
            Arrange::Overlap => {
                // As large as the steps leave room for.
                let step = vec2(34.0, 32.0);
                Rect::from_min_size(area.min + step * (i % 6) as f32, area.size() - step * (n.min(6) - 1) as f32)
            }
        }
    }

    /// Every sound in a window of its own, inside the big one.
    fn windows(&mut self, ctx: &egui::Context, p: &Palette, w: &theme::WaveColors, area: Rect, cmd: &mut Option<Cmd>) {
        // While the window finds its size, the arrangement follows.
        self.frames += 1;
        if self.frames < 5 {
            self.arranged += 1;
            self.front = Some(self.docs[self.now].id);
        }
        let pressed = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()).and_then(|at| ctx.layer_id_at(at));
        let mut chosen = None;
        for i in 0..self.docs.len() {
            let on = i == self.now;
            let place = self.place(i, area).shrink(2.0);
            let title = self.title(i);
            let full = self.set.full;
            let playing = self.playing && on;
            let d = &mut self.docs[i];
            let edge = egui::Stroke::new(if on { 2.0_f32 } else { 1.0 }, if on { p.accent } else { p.border_strong });
            let r = egui::Window::new(&title).id(egui::Id::new(("sound", d.id, self.arranged))).title_bar(false).constrain_to(area)
                .frame(egui::Frame::new().fill(if on { p.card } else { p.panel }).stroke(edge).corner_radius(6.0).inner_margin(5.0))
                .default_pos(place.min).default_size(place.size() - vec2(14.0, 14.0)).min_size([180.0, 150.0]).resizable(true)
                .show(ctx, |ui| {
                    let inner = ui.max_rect();
                    ui.horizontal(|ui| {
                        ui.scope(|ui| {
                            // Room for the two buttons.
                            ui.set_max_width((ui.available_width() - 56.0).max(20.0));
                            ui.add(egui::Label::new(RichText::new(&title).font(semibold(13.0)).color(if on { p.text } else { p.text_muted })).selectable(false).truncate());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if icon(ui, p, icons::X, RED, 22.0, true, "Close this sound").clicked() {
                                chosen = Some(i);
                                *cmd = Some(Cmd::Close);
                            }
                            if icon(ui, p, icons::MAXIMIZE, p.text_muted, 22.0, true, "Large, with tabs").clicked() {
                                chosen = Some(i);
                                *cmd = Some(Cmd::Tabs);
                            }
                        });
                    });
                    // Exactly the rest of the window: asking for more would make it grow with every frame.
                    let rest = Rect::from_min_max(ui.cursor().min, inner.max);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| picture::show(ui, &d.sound, &mut d.look, playing, w, full)).inner
                });
            if let Some(r) = r {
                if r.inner == Some(true) {
                    chosen = Some(i);
                    *cmd = Some(Cmd::Play);
                }
                if pressed == Some(r.response.layer_id) {
                    chosen = Some(i);
                }
                if self.front == Some(d.id) {
                    ctx.move_to_top(r.response.layer_id);
                    self.front = None;
                }
            }
        }
        if let Some(i) = chosen {
            self.activate(i);
            if *cmd == Some(Cmd::Play) {
                self.playing = false;
            }
        }
    }
}

/// Effects that already work.
pub fn ready(k: Kind) -> bool {
    matches!(k, Kind::Volume | Kind::FadeIn | Kind::FadeOut | Kind::Level | Kind::Silence | Kind::Reverse | Kind::Swap)
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.frame(ctx);
    }
}

pub fn ok_button(ui: &mut Ui, p: &Palette, on: bool, text: &str) -> bool {
    ui.add_enabled(on, primary(p, text)).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_and_undo() {
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, StartOptions { test: true, ..Default::default() });
        a.add(Doc::new("t", sound::demo(1.0)));
        let first = a.docs[0].sound.ch[0].data.clone();
        a.docs[0].look.select = 1000..5000;
        a.run(&ctx, Cmd::Cut);
        assert_eq!(a.docs[0].sound.len(), first.len() - 4000);
        a.run(&ctx, Cmd::Paste);
        assert_eq!(a.docs[0].sound.ch[0].data, first);
        a.docs[0].look.select = 0..2000;
        a.run(&ctx, Cmd::Trim);
        a.apply(Kind::Reverse, &[]);
        assert_eq!(a.docs[0].sound.len(), 2000);
        for _ in 0..4 {
            a.run(&ctx, Cmd::Undo);
        }
        assert_eq!(a.docs[0].sound.ch[0].data, first);
        assert!(!a.can(Cmd::Undo) && a.can(Cmd::Redo));
    }
}
