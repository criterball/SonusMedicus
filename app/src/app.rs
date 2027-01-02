//! The window: simple view with a few big buttons, full view with everything.

use crate::effects::{self, Effect, Kind, GROUPS};
use crate::files::{self, Done, Job};
use crate::fx;
use crate::kept::{self, Kept};
use crate::live::{self, Made};
use crate::old::Raw;
use crate::player::{Player, Shared};
use crate::meter::{self, Dial, Needle};
use crate::past::Step;
use crate::picture::{self, clock, Look, Visual};
use crate::settings::Settings;
use crate::sound::{self, Sound};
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
    pub id: usize,
    pub name: String,
    pub sound: Sound,
    pub look: Look,
    /// Not saved since the last change.
    pub changed: bool,
    /// Safety copies of a recording that is not saved yet.
    kept: Vec<Arc<Kept>>,
    /// Its project file, if it has one.
    pub project: Option<PathBuf>,
    /// The list of songs the user has begun, and whether it is saved nowhere.
    pub split: Option<crate::split::Work>,
    pub listed: bool,
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl Doc {
    pub fn new(name: &str, sound: Sound) -> Doc {
        Doc { id: 0, name: name.into(), look: Look::all(sound.len()), sound, changed: false, kept: vec![], project: None, split: None, listed: false, undo: vec![], redo: vec![] }
    }
    /// Something would be lost if it were closed now.
    pub fn unsaved(&self) -> bool {
        self.changed || self.listed
    }
    /// What the window for splitting holds now.
    pub fn keep_list(&mut self, s: &crate::split::Split) {
        let w = s.touched();
        // Once there is a list, going back to the first state is a change as well.
        let w = if self.split.is_some() { Some(s.work()) } else { w };
        if w != self.split {
            (self.split, self.listed) = (w, true);
        }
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
        let step = Step::new(what, 0..0, &self.sound, &new);
        self.change_with(step, new, select);
    }
    /// With the step back that was worked out before.
    fn change_with(&mut self, step: Step, new: Sound, select: Range<usize>) {
        self.put(new, select, step, |d| &mut d.undo);
        self.redo.clear();
        crate::past::tidy(self.undo.iter(), crate::settings::folder());
    }
    fn put(&mut self, new: Sound, select: Range<usize>, mut step: Step, to: impl Fn(&mut Doc) -> &mut Vec<Step>) {
        let whole = self.look.to - self.look.from >= self.sound.len() as f64 - 1.0;
        self.sound = new;
        step.select = std::mem::replace(&mut self.look.select, select);
        to(self).push(step);
        self.changed = true;
        if whole {
            (self.look.from, self.look.to) = (0.0, self.sound.len() as f64);
        }
        self.fit();
    }
}

/// The chosen name with the right ending. Adding it must not hit a file the user was not asked about.
fn with_end(path: &std::path::Path, end: &str) -> Result<PathBuf, String> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(end)) {
        return Ok(path.into());
    }
    let path = { let mut n = path.as_os_str().to_os_string(); n.push(format!(".{end}")); PathBuf::from(n) };
    if path.exists() { Err(format!("There is already a file with the name {}. Nothing was changed; choose another name.", path.display())) } else { Ok(path) }
}

/// The result of an edit, before the window takes it over.
#[derive(Default)]
pub struct Edited {
    /// What was copied or cut.
    clip: Option<Sound>,
    /// The new sound, the chosen stretch in it, and the step back.
    new: Option<(Sound, Range<usize>, Step)>,
    cursor: Option<usize>,
    /// Show all of it.
    all: bool,
    note: Option<String>,
    /// Undone, or done again.
    way: Option<bool>,
}

/// Works out an edit. `step`: what to undo or to do again. `clip`: what to paste.
fn edited(c: Cmd, s: &Sound, sel: Range<usize>, cursor: usize, clip: Option<Sound>, step: Option<Step>) -> Result<Edited, String> {
    let len = s.len();
    let change = |what: &str, new: Sound, r: Range<usize>| { let step = Step::new(what, 0..0, s, &new); Some((new, r, step)) };
    Ok(match c {
        Cmd::Undo | Cmd::Redo => {
            let Some(step) = step else { return Ok(Edited::default()) };
            // If it cannot be read back, nothing changes.
            let new = step.apply(s)?;
            let note = format!("{}: {}", if c == Cmd::Undo { "Undone" } else { "Done again" }, step.what);
            Edited { new: change(&step.what, new, step.select.clone()), note: Some(note), way: Some(c == Cmd::Undo), ..Edited::default() }
        }
        Cmd::Copy => Edited { clip: Some(s.part(sel)), note: Some("Copied. Click where it should go, then press Paste.".into()), ..Edited::default() },
        Cmd::Cut | Cmd::Delete => {
            let clip = (c == Cmd::Cut).then(|| s.part(sel.clone()));
            Edited { clip, cursor: Some(sel.start), new: change(if c == Cmd::Cut { "Cut" } else { "Delete" }, s.without(sel), 0..0), ..Edited::default() }
        }
        Cmd::Trim => Edited { new: change("Keep only this", s.part(sel), 0..0), all: true, ..Edited::default() },
        Cmd::Paste => {
            // The other sound may have been measured at another rate.
            let clip = clip.ok_or("There is nothing to paste.")?.at_rate(s.rate);
            let at = if sel.is_empty() { cursor..cursor } else { sel };
            Edited { new: change("Paste", s.with(at.clone(), &clip), at.start..at.start + clip.len()), ..Edited::default() }
        }
        Cmd::Mix => {
            let clip = clip.ok_or("There is nothing to paste.")?.at_rate(s.rate);
            let at = if sel.is_empty() { cursor } else { sel.start };
            let r = at..at + clip.len();
            // Longer than what is there: the sound grows.
            let long = if r.end > len { s.with(len..len, &Sound::new(s.rate, vec![vec![0.0; r.end - len]])) } else { s.clone() };
            let mut over = long.part(r.clone());
            for (i, ch) in over.ch.iter_mut().enumerate() {
                let o = &clip.ch[i.min(clip.ch.len() - 1)].data;
                let mut m = crate::big::Maker::new(r.len());
                m.add_each(ch.data.iter().zip(o.iter()).map(|(a, b)| a + b));
                *ch = m.done();
            }
            Edited { new: change("Mix", long.with(r.clone(), &over), r), ..Edited::default() }
        }
        _ => Edited::default(),
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Arrange { Overlap, Columns, Rows }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    Open, Fix, Convert, New, Save, Close, Undo, Redo, Cut, Copy, Paste, PasteNew, Mix, Delete, Trim, SelectAll, SelectNone,
    Project, ProjectAs, Marks, ZoomAll, ZoomIn, ZoomOut, ZoomSelect, Play, PlayPart, Stop, Start, End, Back, Forward, Record, Loop,
    Settings, About, Demo, Simple, Full, Quit, Fx(Kind), Tabs, Windows(Arrange), Toolbar, Tags, Mark, NextMark, LastMark, Split,
}

#[derive(Default)]
pub enum Dialog {
    #[default]
    None,
    Settings,
    Save,
    About,
    Record,
    /// A file nobody knows: how to read it?
    Raw { path: PathBuf, how: Raw },
    /// Which buttons the full view shows: 0 tools, 1 effects.
    Toolbar { row: usize },
    /// Recordings that were not saved when the program ended: with their lengths in seconds.
    Rescue(Vec<(Kept, f64)>),
    /// The markers and their names.
    Marks(Vec<crate::sound::Mark>),
    /// Title, artist and so on.
    Tags(crate::tags::Tags),
    /// One recording, many files.
    Split(Box<crate::split::Split>),
    /// Many files into another kind.
    Convert(crate::convert::Convert),
    /// Unsaved work: close this sound, or everything.
    Leave { quit: bool },
    Effect { kind: Kind, values: Vec<f32> },
}

pub struct App {
    pub set: Settings,
    saved: Settings,
    applied: Option<(String, String, u32, u32)>,
    pub docs: Vec<Doc>,
    pub now: usize,
    clip: Option<Sound>,
    pub dialog: Dialog,
    /// The file that is being opened is to be fixed.
    fix: bool,
    /// What went wrong while recording, until the sound is there.
    report: String,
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
    /// The warning of the first start is on the screen.
    pub welcome: bool,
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
    pub trial: Trial,
}

/// Listening before and after, while the window of an effect is open.
#[derive(Default)]
pub struct Trial {
    job: Option<Job>,
    /// The knobs the worked-out piece belongs to.
    made: Option<(Kind, Vec<f32>)>,
    before: Option<Sound>,
    after: Option<Sound>,
    player: Option<Player>,
    /// None: silent. Else: is it the changed sound?
    pub on: Option<bool>,
    pub note: String,
}

impl Trial {
    /// How far the piece has been played, 0 to 1.
    pub fn at(&self) -> f32 {
        let n = if self.on == Some(true) { &self.after } else { &self.before }.as_ref().map_or(1, |s| s.len().max(1));
        self.player.as_ref().map_or(0.0, |p| p.s.at() as f32 / n as f32)
    }
    pub fn waiting(&self) -> bool {
        self.job.is_some()
    }
    pub fn quiet(&mut self) {
        self.on = None;
        self.player = None;
    }
}
impl Drop for Trial {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.progress.cancel.store(true, Relaxed);
        }
    }
}

fn pick_folder(old: &Option<PathBuf>) -> impl Future<Output = Option<rfd::FileHandle>> + use<> {
    let d = rfd::AsyncFileDialog::new();
    if let Some(f) = old.as_ref().filter(|f| f.is_dir()) { d.set_directory(f) } else { d }.pick_folder()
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
        let set_agreed = set.agreed;
        let mut a = App {
            set, saved, applied: None, docs: vec![], now: 0, clip: None, dialog: Dialog::None, note: String::new(), report: String::new(), fix: false, playing: false, stop_at: 0, looping: false,
            volume: 1.0, balance: 0.0, speed: 1.0, dials: Default::default(), needles: Default::default(), visual: Visual::default(), levels: [0.0; 2], peaks: [0.0; 2], test: o.test, welcome: !o.test && !set_agreed || o.dialog == "welcome", player: None, seen: 0, job: None, leaving: false, count: 0, arrange: Arrange::Overlap, arranged: 0, front: None, frames: 0, placed: false, rec: None, trial: Trial::default(),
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
            "marks" | "marked" => {
                let l = vec![sound::Mark { at: 44_100 * 3, name: "Evening walk".into() }, sound::Mark::new(44_100 * 12), sound::Mark { at: 44_100 * 31, name: "Applause, cut it out later".into() }];
                if let Some(d) = a.docs.first_mut() { d.sound.marks = Arc::new(l.clone()) }
                if o.dialog == "marks" { Dialog::Marks(l) } else { Dialog::None }
            }
            "about" => Dialog::About,
            "record" => Dialog::Record,
            "recording" => {
                a.rec = Some(crate::record::Recorder::demo_running());
                Dialog::Record
            }
            "tags" => Dialog::Tags(crate::tags::Tags { title: "Evening walk".into(), artist: "The Neighbours".into(), year: "1987".into(), cover: Some(("image/png".into(), vec![0; 48_000])), ..Default::default() }),
            "convert" => {
                use crate::convert::State;
                let mut c = crate::convert::Convert::default();
                c.add(["Evening walk.wav", "Rain again.wav", "Last train.wma", "Old tape.mp3", "Interview.m4a"].map(PathBuf::from).to_vec());
                c.list[0].state = State::Good("Evening walk.mp3".into(), None);
                c.list[1].state = State::Good("Rain again (2).mp3".into(), None);
                c.list[3].state = State::Bad("This file is damaged.".into());
                Dialog::Convert(c)
            }
            "split" => {
                // Three songs with pauses and titles, for the picture.
                let one = sound::demo(20.0);
                let quiet = Sound::new(one.rate, vec![vec![0.0; one.rate as usize * 3]; 2]);
                let s = [&quiet, &one, &quiet, &one, &quiet].into_iter().fold(one.clone(), |all, s| all.with(all.len()..all.len(), s));
                let mut w = crate::split::Split::new(0, &s, &a.set.split, None);
                (w.all.artist, w.all.album) = ("The Neighbours".into(), "Live in the garden".into());
                w.list.iter_mut().zip(["Evening walk", "Rain again", "Last train"]).for_each(|(p, t)| p.title = t.into());
                Dialog::Split(Box::new(w))
            }
            "record-options" => {
                let mut r = crate::record::Recorder::demo();
                r.open_options = true;
                r.loud = 0.02;
                a.rec = Some(r);
                a.set.record = a.set.record.preset("Old record");
                a.set.record.start_at = -25.0;
                Dialog::Record
            }
            "raw" => Dialog::Raw { path: "strange.dat".into(), how: Raw::guess(&[]) },
            "rescue" => Dialog::Rescue(vec![]),
            "toolbar" => Dialog::Toolbar { row: 0 },
            "" if !a.test => {
                let l: Vec<_> = kept::folder().map(|f| kept::left_over(&f)).unwrap_or_default().into_iter().map(|mut k| { let s = k.seconds(); (k, s) }).collect();
                // Less than a second is no recording.
                let (good, empty): (Vec<_>, Vec<_>) = l.into_iter().partition(|k| k.1 >= 1.0);
                empty.into_iter().for_each(|k| k.0.delete());
                if good.is_empty() { Dialog::None } else { Dialog::Rescue(good) }
            }
            s => match s.strip_prefix("effect:").and_then(|n| effects::ALL.iter().find(|e| format!("{:?}", e.kind) == n)) {
                Some(e) => App::effect(e),
                None => Dialog::None,
            },
        };
        a
    }

    fn effect(e: &Effect) -> Dialog {
        Dialog::Effect { kind: e.kind, values: e.knobs.iter().map(|k| k.start).collect() }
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
            Cmd::Split => d.is_some_and(|d| d.sound.len() > 0),
            Cmd::NextMark | Cmd::LastMark | Cmd::Marks => d.is_some_and(|d| !d.sound.marks.is_empty()),
            Cmd::Undo => d.is_some_and(|d| !d.undo.is_empty()),
            Cmd::Redo => d.is_some_and(|d| !d.redo.is_empty()),
            Cmd::Cut | Cmd::Copy | Cmd::Delete | Cmd::Trim | Cmd::ZoomSelect | Cmd::SelectNone | Cmd::PlayPart => sel,
            Cmd::Paste | Cmd::Mix => d.is_some() && self.clip.is_some(),
            Cmd::PasteNew => self.clip.is_some(),
            Cmd::Open | Cmd::Fix | Cmd::Convert | Cmd::New | Cmd::Record | Cmd::Settings | Cmd::About | Cmd::Demo | Cmd::Simple | Cmd::Full | Cmd::Quit | Cmd::Loop | Cmd::Tabs | Cmd::Toolbar => true,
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
            Cmd::Convert => self.dialog = Dialog::Convert(Default::default()),
            Cmd::Fix => {
                self.ask_open(ctx);
                self.fix = true;
            }
            Cmd::New => self.add(Doc::new("New sound", Sound::new(44100, vec![vec![0.0; 44100 * 10]; 2]))),
            Cmd::Demo => self.add(Doc::new("Demo song", sound::demo(40.0))),
            Cmd::Save => self.dialog = Dialog::Save,
            Cmd::Project => self.save_project(ctx, false),
            Cmd::ProjectAs => self.save_project(ctx, true),
            Cmd::Marks => self.dialog = Dialog::Marks((*self.docs[self.now].sound.marks).clone()),
            Cmd::Tags => self.dialog = Dialog::Tags((*self.docs[self.now].sound.tags).clone()),
            Cmd::Split => {
                self.playing = false;
                let d = &self.docs[self.now];
                self.dialog = Dialog::Split(Box::new(crate::split::Split::new(d.id, &d.sound, &self.set.split, d.split.as_ref())));
            }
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
            Cmd::Close if self.docs[self.now].unsaved() => self.dialog = Dialog::Leave { quit: false },
            Cmd::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Loop => self.looping = !self.looping,
            Cmd::PasteNew => self.add(Doc::new("New sound", clip.unwrap())),
            Cmd::Fx(kind) => {
                let e = effects::get(kind);
                if e.knobs.is_empty() && !e.ai { self.apply(ctx, kind, &[]) } else {
                    self.playing = false;
                    self.dialog = App::effect(e);
                }
            }
            _ => self.edit(ctx, c, clip),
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

    fn take_edit(&mut self, id: usize, e: Edited) {
        let Some(d) = self.docs.iter_mut().find(|d| d.id == id) else { return };
        if let Some((new, r, step)) = e.new {
            match e.way {
                None => d.change_with(step, new, r),
                Some(back) => {
                    if back { &mut d.undo } else { &mut d.redo }.pop();
                    d.put(new, r, step, |d| if back { &mut d.redo } else { &mut d.undo });
                }
            }
        }
        if let Some(at) = e.cursor {
            d.look.cursor = at;
        }
        if e.all {
            d.look = Look::all(d.sound.len());
        }
        self.clip = e.clip.or(self.clip.take());
        self.note = e.note.unwrap_or(std::mem::take(&mut self.note));
    }

    fn edit(&mut self, ctx: &egui::Context, c: Cmd, clip: Option<Sound>) {
        let Some(d) = self.docs.get_mut(self.now) else { return };
        let (sel, len, rate) = (d.look.select.clone(), d.sound.len(), d.sound.rate as usize);
        match c {
            Cmd::Undo | Cmd::Redo | Cmd::Cut | Cmd::Copy | Cmd::Delete | Cmd::Paste | Cmd::Mix | Cmd::Trim => {
                if c != Cmd::Copy {
                    self.playing = false;
                }
                let step = match c { Cmd::Undo => d.undo.last(), Cmd::Redo => d.redo.last(), _ => None }.cloned();
                let (id, s, cursor) = (d.id, d.sound.clone(), d.look.cursor);
                if s.large() || clip.as_ref().is_some_and(Sound::large) {
                    // It takes a while: the window stays alive and shows that something happens.
                    let what = match c { Cmd::Undo => "Undoing", Cmd::Redo => "Doing it again", Cmd::Cut => "Cutting", Cmd::Copy => "Copying", Cmd::Delete => "Deleting", Cmd::Trim => "Keeping only this", Cmd::Mix => "Mixing", _ => "Pasting" };
                    self.job = Some(Job::start(what.into(), ctx.clone(), move |p| {
                        p.done.store(u32::MAX, Relaxed);
                        let e = edited(c, &s, sel, cursor, clip, step)?;
                        if p.cancel.load(Relaxed) { Err(String::new()) } else { Ok(Done::Edited(id, Box::new(e))) }
                    }));
                } else {
                    match edited(c, &s, sel, cursor, clip, step) { Ok(e) => self.take_edit(id, e), Err(e) => self.note = e }
                }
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
            Cmd::Mark => {
                let mut m = (*d.sound.marks).clone();
                let at = d.look.cursor;
                // On a marker (nearer than a twentieth of a second): it goes away.
                let near = m.iter().position(|m| m.at.abs_diff(at) < rate / 20);
                match near {
                    Some(i) => { m.remove(i); }
                    None => { m.push(sound::Mark::new(at)); m.sort_by_key(|m| m.at); }
                }
                let new = Sound { marks: Arc::new(m), ..d.sound.clone() };
                d.change(if near.is_some() { "Remove marker" } else { "Marker" }, new, sel);
            }
            Cmd::NextMark => d.look.cursor = d.sound.marks.iter().map(|m| m.at).find(|m| *m > d.look.cursor + rate / 20).unwrap_or(d.look.cursor),
            Cmd::LastMark => d.look.cursor = d.sound.marks.iter().rev().map(|m| m.at).find(|m| *m + rate / 20 < d.look.cursor).unwrap_or(d.look.cursor),
            Cmd::Start => d.look.cursor = 0,
            Cmd::End => d.look.cursor = len,
            Cmd::Back => d.look.cursor = d.look.cursor.saturating_sub(rate * 5),
            Cmd::Forward => d.look.cursor = (d.look.cursor + rate * 5).min(len),
            Cmd::Close => {
                self.playing = false;
                self.docs.remove(self.now).kept.into_iter().for_each(Kept::delete_last);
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

    pub fn ask_save(&mut self, ctx: &egui::Context, end: &'static str) {
        let Some(d) = self.docs.get(self.now) else { return };
        let stem = std::path::Path::new(&d.name).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ask = rfd::AsyncFileDialog::new().add_filter(end.to_uppercase(), &[end]).set_file_name(format!("{stem}.{end}")).save_file();
        let sound = d.sound.clone();
        let o = self.set.save.clone();
        self.job = Some(Job::start("Saving".into(), ctx.clone(), move |p| match files::wait(ask) {
            Some(f) => {
                let path = with_end(f.path(), end)?;
                crate::save::save(&sound, &o, &path, p).map(|()| Done::Saved(path))
            }
            None => Ok(Done::Nothing),
        }));
    }

    /// Into its own project file; asks for a name the first time, or if it is to get another one.
    pub fn save_project(&mut self, ctx: &egui::Context, ask: bool) {
        let Some(d) = self.docs.get(self.now) else { return };
        let state = crate::project::State::new(&d.sound, &d.look, d.split.clone());
        let (id, sound, known) = (d.id, d.sound.clone(), d.project.clone().filter(|_| !ask));
        let stem = std::path::Path::new(&d.name).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let window = if known.is_none() { Some(rfd::AsyncFileDialog::new().add_filter("SonusMedicus project", &[crate::project::END]).set_file_name(format!("{stem}.{}", crate::project::END)).save_file()) } else { None };
        self.job = Some(Job::start("Saving the project".into(), ctx.clone(), move |p| {
            let path = match (known, window.and_then(files::wait)) {
                (Some(k), _) => k,
                (None, Some(f)) => with_end(f.path(), crate::project::END)?,
                _ => return Ok(Done::Nothing),
            };
            crate::project::save(&sound, state, &path, p).map(|()| Done::Project(id, path))
        }));
    }

    /// New names for the markers, or fewer of them: one step for Undo.
    pub fn set_marks(&mut self, mut m: Vec<sound::Mark>) {
        let Some(d) = self.docs.get_mut(self.now) else { return };
        m.iter_mut().for_each(|m| m.name = m.name.trim().into());
        if *d.sound.marks != m {
            let new = Sound { marks: Arc::new(m), ..d.sound.clone() };
            let sel = d.look.select.clone();
            d.change("Markers", new, sel);
        }
    }

    fn job_done(&mut self) {
        let Some(r) = self.job.as_ref().and_then(|j| j.result.try_recv().ok()) else { return };
        self.job = None;
        let fix = std::mem::take(&mut self.fix);
        match r {
            Ok(Done::Opened(list, notes, strange)) => {
                if fix && !list.is_empty() {
                    self.dialog = App::effect(effects::ALL.iter().find(|e| e.kind == Kind::Restore).unwrap());
                }
                for (path, s, state) in list {
                    let mut d = Doc::new(&path.file_name().unwrap_or_default().to_string_lossy(), s);
                    if let Some(st) = state {
                        d.look = st.look(d.sound.len());
                        (d.split, d.project) = (st.split, Some(path));
                    }
                    self.add(d);
                }
                self.note = notes.join(" ");
                if let Some(path) = strange {
                    let mut b = vec![];
                    let _ = std::fs::File::open(&path).and_then(|f| std::io::Read::read_to_end(&mut std::io::Read::take(f, 16 << 20), &mut b));
                    self.dialog = Dialog::Raw { path, how: Raw::guess(&b) };
                }
            }
            Ok(Done::Saved(path)) => {
                let d = &mut self.docs[self.now];
                self.note = format!("Saved: {}", path.display());
                // The project is another file: it is not saved by this.
                if d.project.is_some() {
                    if d.unsaved() { self.note += ". The project itself is not saved yet." }
                    return;
                }
                d.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                d.changed = false;
                d.kept.drain(..).for_each(Kept::delete_last);
            }
            Ok(Done::Project(id, path)) => if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) {
                d.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                (d.changed, d.listed) = (false, false);
                d.kept.drain(..).for_each(Kept::delete_last);
                self.note = format!("Project saved: {}. Open it to go on where you are now.", path.display());
                if let Dialog::Split(s) = &mut self.dialog { s.note = "The project is saved. You can close everything and go on another day.".into() }
                d.project = Some(path);
            },
            Ok(Done::Recorded(list)) => {
                let (n, mut worked) = (list.len(), false);
                let long = n == 1 && (!list[0].0.raw.marks.is_empty() || list[0].0.raw.seconds(list[0].0.raw.len()) > 300.0);
                for (m, kept) in list {
                    let mut d = Doc::new(&m.name, m.raw);
                    if let Some(s) = m.done {
                        d.change("Processing of the recording", s, 0..0);
                        worked = true;
                    }
                    (d.changed, d.kept) = (true, kept);
                    self.add(d);
                }
                self.note = format!("Recorded{}. It is not saved yet.{}", if n > 1 { format!(": {n} sounds") } else { String::new() }, if worked { " Undo gives you the untouched recording." } else { "" });
                // What went wrong is more important than advice.
                let report = std::mem::take(&mut self.report);
                if !report.is_empty() {
                    self.note = format!("Recorded, not saved yet. {report}");
                } else if long {
                    self.note += " Several songs in it? File, Split into songs.";
                }
            }
            Ok(Done::Edited(id, e)) => self.take_edit(id, *e),
            Ok(Done::Changed(id, name, new, r, note, step)) => {
                if let Some(d) = self.docs.iter_mut().find(|d| d.id == id) {
                    let sel = if d.look.select.is_empty() { 0..0 } else { r };
                    d.change_with(step, new, sel);
                    self.note = format!("Done: {name}. {note}{}Not what you wanted? Press Undo.", if note.is_empty() { "" } else { " " });
                }
            }
            Ok(Done::Cover(kind, data)) => if let Dialog::Tags(t) = &mut self.dialog { t.cover = Some((kind, data)) },
            Ok(Done::Parts(list, note)) => {
                for (n, s) in list {
                    let mut d = Doc::new(&n, s);
                    d.changed = true;
                    self.add(d);
                }
                self.note = note;
            }
            Ok(Done::Folder(f)) => if let Dialog::Convert(c) = &mut self.dialog {
                c.again();
                self.set.convert_to = Some(f);
            } else {
                self.set.split.folder = Some(f);
            },
            Ok(Done::Chosen(l)) => if let Dialog::Convert(c) = &mut self.dialog { c.add(l) },
            Ok(Done::Converted(l, stopped)) => if let Dialog::Convert(c) = &mut self.dialog { c.finished(l, stopped) },
            Ok(Done::Pieces(n, f)) => {
                if let Dialog::Split(s) = std::mem::take(&mut self.dialog) && let Some(d) = self.docs.iter_mut().find(|d| d.id == s.id) && d.project.is_none() { d.listed = false }
                self.note = format!("{n} {} saved in {}. The whole recording is still open and unchanged.", if n == 1 { "file" } else { "files" }, f.display());
                self.set.split.folder = Some(f);
            }
            Ok(Done::Nothing | Done::Trial(..)) => {}
            Err(e) if matches!(self.dialog, Dialog::Effect { .. }) && !e.is_empty() => self.trial.note = e,
            // Its window lies on top of the line for remarks.
            Err(e) if matches!(self.dialog, Dialog::Split(_)) => if let Dialog::Split(s) = &mut self.dialog { s.note = e },
            Err(e) if matches!(self.dialog, Dialog::Convert(_)) => if let Dialog::Convert(c) = &mut self.dialog { c.note = e },
            Err(e) if e.is_empty() => self.note = "Stopped. Nothing was changed.".into(),
            Err(e) => self.note = e,
        }
    }

    /// Ends the recording and makes the new sounds.
    pub fn recorded(&mut self, ctx: &egui::Context) {
        let Some(mut r) = self.rec.take() else { return };
        let ((list, copies), separate, marks, o) = (r.stop(), r.separate, r.marks.clone(), self.set.record.clone());
        self.report = std::mem::take(&mut r.report);
        if list.is_empty() {
            self.note = "Nothing was recorded.".into();
            return;
        }
        self.job = Some(Job::start("Preparing the recording".into(), ctx.clone(), move |_| {
            let mut copies = copies;
            copies.resize_with(list.len(), || None);
            // If this fails, the copies stay on the disk.
            let list = list.into_iter().zip(&mut copies).map(|(t, k)| t.track(k.as_mut())).collect::<Result<Vec<_>, _>>()?;
            let copies: Vec<Option<Arc<Kept>>> = copies.into_iter().map(|k| k.map(Arc::new)).collect();
            let made = live::finish(list, &o, separate, &marks).ok_or("Nothing was recorded.")?;
            Ok(Done::Recorded(made.into_iter().map(|m| { let k = m.from.iter().filter_map(|i| copies.get(*i)?.clone()).collect(); (m, k) }).collect()))
        }));
    }

    /// Opens the recordings of a run that ended too early.
    pub fn rescue(&mut self, ctx: &egui::Context, list: Vec<Kept>) {
        self.job = Some(Job::start("Opening the recording".into(), ctx.clone(), move |_| {
            Ok(Done::Recorded(list.into_iter().map(|mut k| k.read().map(|raw| (Made { name: format!("Recording {}", k.name), raw, done: None, from: vec![] }, vec![Arc::new(k)]))).collect::<Result<_, _>>()?))
        }));
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn ask_folder(&mut self, ctx: &egui::Context) {
        let ask = pick_folder(&self.set.split.folder);
        self.job = Some(Job::start("Choosing a folder".into(), ctx.clone(), move |_| Ok(files::wait(ask).map_or(Done::Nothing, |f| Done::Folder(f.path().to_path_buf())))));
    }

    /// Where the converted files go.
    pub fn ask_target(&mut self, ctx: &egui::Context) {
        let ask = pick_folder(&self.set.convert_to);
        self.job = Some(Job::start("Choosing a folder".into(), ctx.clone(), move |_| Ok(files::wait(ask).map_or(Done::Nothing, |f| Done::Folder(f.path().to_path_buf())))));
    }

    /// Files, or a folder with files, for the list of those to convert.
    pub fn ask_more(&mut self, ctx: &egui::Context, folder: bool) {
        let d = rfd::AsyncFileDialog::new();
        self.job = Some(if folder {
            let ask = d.pick_folder();
            Job::start("Choosing a folder".into(), ctx.clone(), move |_| Ok(files::wait(ask).map_or(Done::Nothing, |f| Done::Chosen(vec![f.path().to_path_buf()]))))
        } else {
            let ask = d.add_filter("Sound files", &files::READS).add_filter("All files", &["*"]).pick_files();
            Job::start("Choose the sound files".into(), ctx.clone(), move |_| Ok(files::wait(ask).map_or(Done::Nothing, |l| Done::Chosen(l.iter().map(|f| f.path().to_path_buf()).collect()))))
        });
    }

    pub fn convert(&mut self, ctx: &egui::Context, list: Vec<PathBuf>) {
        let (folder, o) = (self.set.convert_to.clone(), self.set.save.clone());
        let end = crate::dialogs::FORMATS.iter().find(|f| f.0 == o.format).unwrap().1;
        self.job = Some(Job::start(format!("Converting {} {}", list.len(), if list.len() == 1 { "file" } else { "files" }), ctx.clone(), move |p| crate::convert::run(&list, folder.as_deref(), &o, end, p).map(|(l, s)| Done::Converted(l, s))));
    }

    /// Saves all pieces; asks for the folder if there is none yet.
    pub fn save_pieces(&mut self, ctx: &egui::Context, s: &mut crate::split::Split) {
        s.note.clear();
        let (sound, list, way, o) = (s.sound.clone(), s.labels(), self.set.split.clone(), self.set.save.clone());
        let end = crate::dialogs::FORMATS.iter().find(|f| f.0 == o.format).unwrap().1;
        let ask = if way.folder.as_ref().is_some_and(|f| f.is_dir()) { None } else { Some(pick_folder(&None)) };
        self.job = Some(Job::start(format!("Saving {} files", list.len()), ctx.clone(), move |p| {
            let folder = match ask {
                None => way.folder.clone().unwrap(),
                Some(a) => match files::wait(a) { Some(f) => f.path().to_path_buf(), None => return Ok(Done::Nothing) },
            };
            crate::split::save_all(&sound, &list, &way, &folder, &o, end, p).map(|n| Done::Pieces(n, folder))
        }));
    }

    /// The pieces as sounds of their own, each with its title.
    pub fn open_pieces(&mut self, s: &crate::split::Split) {
        let kept = self.docs.iter().find(|d| d.id == s.id).map(|d| d.kept.clone()).unwrap_or_default();
        let l = s.labels();
        self.note = format!("{} sounds were made. They are not saved yet.", l.len());
        for (at, t) in l {
            let mut d = Doc::new(&t.title.clone(), crate::split::piece(&s.sound, at, t, self.set.split.soft));
            (d.changed, d.kept) = (true, kept.clone());
            self.add(d);
        }
    }

    pub fn testing(&self) -> bool {
        self.test
    }

    /// Opens a file nobody knows, as the user says.
    pub fn open_raw(&mut self, ctx: &egui::Context, path: PathBuf, how: Raw) {
        self.job = Some(Job::start("Opening".into(), ctx.clone(), move |_| {
            let s = how.open(&std::fs::read(&path).map_err(files::plain)?)?;
            Ok(Done::Opened(vec![(path, s, None)], vec!["Only noise? Then this file holds no plain sound, or the choices were not right.".into()], None))
        }));
    }

    pub fn set_tags(&mut self, t: crate::tags::Tags) {
        let Some(d) = self.docs.get_mut(self.now) else { return };
        if *d.sound.tags != t {
            let new = Sound { tags: Arc::new(t), ..d.sound.clone() };
            let sel = d.look.select.clone();
            d.change("Title and artist", new, sel);
            self.note = "They are written into the file when you save it.".into();
        }
    }

    pub fn ask_cover(&mut self, ctx: &egui::Context) {
        let ask = rfd::AsyncFileDialog::new().add_filter("Pictures", &["jpg", "jpeg", "png"]).pick_file();
        self.job = Some(Job::start("Choose a picture".into(), ctx.clone(), move |_| match files::wait(ask) {
            Some(f) => {
                if std::fs::metadata(f.path()).map_err(files::plain)?.len() > 10_000_000 {
                    return Err("This picture is larger than 10 MB. A smaller one is better: it becomes part of the sound file.".into());
                }
                let b = std::fs::read(f.path()).map_err(files::plain)?;
                let kind = crate::tags::picture_kind(&b).ok_or("Only JPEG and PNG pictures can be a cover.")?;
                Ok(Done::Cover(kind.into(), b))
            }
            None => Ok(Done::Nothing),
        }));
    }

    /// Closes without saving, after the question.
    pub fn leave(&mut self, ctx: &egui::Context, quit: bool) {
        if quit {
            self.docs.iter_mut().flat_map(|d| d.kept.drain(..)).for_each(Kept::delete_last);
            self.leaving = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            self.edit(ctx, Cmd::Close, None);
        }
    }

    /// Changes the chosen part in the background; `job_done` puts the result in place.
    pub fn apply(&mut self, ctx: &egui::Context, kind: Kind, v: &[f32]) {
        self.playing = false;
        let Some(d) = self.docs.get(self.now) else { return };
        let (id, part, s, v) = (d.id, d.part(), d.sound.clone(), v.to_vec());
        let name = effects::get(kind).name;
        self.job = Some(Job::start(name.into(), ctx.clone(), move |p| {
            fx::apply(&s, part, kind, &v, p).map(|(new, r, note)| { let step = Step::new(name, 0..0, &s, &new); Done::Changed(id, name, new, r, note, step) })
        }));
    }

    /// The user has pressed the button: gets the files of an AI model.
    pub fn get_model(&mut self, ctx: &egui::Context, m: &'static crate::ai::Package) {
        self.trial.note.clear();
        self.job = Some(Job::start(format!("Downloading {} ({})", m.name, m.size()), ctx.clone(), move |p| m.download(p).map(|()| Done::Nothing)));
    }

    /// Singer, music or all parts become new sounds.
    pub fn split_parts(&mut self, ctx: &egui::Context, what: crate::ai::Split) {
        self.playing = false;
        let Some(d) = self.docs.get(self.now) else { return };
        let (s, name) = (d.sound.part(d.part()), d.name.clone());
        self.job = Some(Job::start("Taking the song apart".into(), ctx.clone(), move |p| {
            let stem = name.rsplit_once('.').map_or(name.as_str(), |n| n.0).to_string();
            let l: Vec<_> = crate::ai::split(&s, what, p)?.into_iter().map(|(n, mut x)| { x.tags = s.tags.clone(); (format!("{stem} - {n}"), x) }).collect();
            let note = format!("Done: {} new {}. The song itself is unchanged.", l.len(), if l.len() == 1 { "sound" } else { "sounds" });
            Ok(Done::Parts(l, note))
        }));
    }

    /// Plays a piece of the chosen part as it is, or as it would be. Called again and again while it is wanted; when a knob
    /// was moved, the new sound takes over at the same place.
    pub fn listen(&mut self, ctx: &egui::Context, kind: Kind, v: &[f32], after: bool) {
        let Some(d) = self.docs.get(self.now) else { return };
        let part = d.part();
        // From the play position if it lies in the part; 12 seconds are enough to judge.
        let long = d.sound.rate as usize * 12;
        let from = if part.contains(&d.look.cursor) && part.end - d.look.cursor > d.sound.rate as usize { d.look.cursor } else { part.start };
        let piece = from..part.end.min(from + long);
        let t = &mut self.trial;
        if t.before.is_none() {
            t.before = Some(d.sound.part(piece.clone()));
        }
        let old = t.at();
        let mut fresh = t.on != Some(after);
        t.on = Some(after);
        if let Some(r) = t.job.as_ref().and_then(|j| j.result.try_recv().ok()) {
            t.job = None;
            match r {
                Ok(Done::Trial(s, note)) => {
                    (t.after, t.note) = (Some(s), note);
                    fresh |= after;
                }
                Ok(_) => {}
                Err(e) => {
                    (t.after, t.note) = (None, e);
                    t.quiet();
                    return;
                }
            }
        }
        // Not while a knob is still being moved.
        if after && t.job.is_none() && t.made.as_ref().is_none_or(|m| m.0 != kind || m.1 != v) && !ctx.input(|i| i.pointer.any_down()) {
            t.made = Some((kind, v.to_vec()));
            let (s, v) = (d.sound.clone(), v.to_vec());
            t.job = Some(Job::start(String::new(), ctx.clone(), move |p| fx::trial(&s, part, piece, kind, &v, p).map(|(s, note)| Done::Trial(s, note))));
        }
        let want = if after { t.after.clone() } else { t.before.clone() };
        if fresh && !self.test && let Some(s) = &want {
            let shared = Arc::new(Shared::default());
            shared.set(0..s.len(), true, self.volume, self.balance, 1.0);
            shared.start_at((old * s.len() as f32) as usize);
            match Player::start(s.clone(), shared) {
                Ok(p) => t.player = Some(p),
                Err(e) => {
                    t.note = e;
                    t.quiet();
                }
            }
        } else if want.is_none() {
            t.player = None;
        }
        if let Some(p) = &t.player {
            p.s.set(0..want.as_ref().map_or(0, Sound::len), true, self.volume, self.balance, 1.0);
            if p.s.lost.load(Relaxed) {
                t.note = "The speakers or headphones were changed. Press Before or After again.".into();
                t.quiet();
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || !matches!(self.dialog, Dialog::None) || self.job.is_some() {
            return;
        }
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let keys = [
            (Modifiers::SHIFT, Key::N, Cmd::LastMark), (Modifiers::NONE, Key::N, Cmd::NextMark), (Modifiers::SHIFT, Key::M, Cmd::Marks), (Modifiers::NONE, Key::M, Cmd::Mark), (shift, Key::S, Cmd::Project), (shift, Key::Z, Cmd::Redo), (Modifiers::COMMAND, Key::Z, Cmd::Undo), (Modifiers::COMMAND, Key::Y, Cmd::Redo), (Modifiers::COMMAND, Key::O, Cmd::Open), (Modifiers::COMMAND, Key::N, Cmd::New),
            (Modifiers::COMMAND, Key::S, Cmd::Save), (Modifiers::COMMAND, Key::A, Cmd::SelectAll), (Modifiers::COMMAND, Key::T, Cmd::Trim), (Modifiers::COMMAND, Key::M, Cmd::Mix), (Modifiers::COMMAND, Key::W, Cmd::Close),
            (Modifiers::NONE, Key::Delete, Cmd::Delete), (if cfg!(target_os = "macos") { Modifiers::NONE } else { Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT }, Key::Backspace, Cmd::Delete), (Modifiers::NONE, Key::Space, Cmd::Play), (Modifiers::NONE, Key::Home, Cmd::Start), (Modifiers::NONE, Key::End, Cmd::End),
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
        if !matches!(self.dialog, Dialog::Effect { .. }) {
            self.trial = Trial::default();
        }
        if !self.welcome {
            self.keys(ctx);
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if self.job.is_none() && !self.welcome && !dropped.is_empty() {
            if let Dialog::Convert(c) = &mut self.dialog { c.add(dropped) } else { self.open(ctx, dropped) }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.leaving && (self.job.is_some() || self.rec.as_ref().is_some_and(|r| r.since.is_some()) || self.docs.iter().any(Doc::unsaved)) {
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
                    if ui.add_enabled(a.can(c), egui::Button::new(format!("{i}  {t}")).shortcut_text(crate::system::words(key))).clicked() {
                        *cmd = Some(c);
                    }
                };
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        item(ui, self, icons::NEW, "New sound", "Ctrl+N", Cmd::New, cmd);
                        item(ui, self, icons::OPEN, "Open…", "Ctrl+O", Cmd::Open, cmd);
                        item(ui, self, icons::RECORD, "Record…", "", Cmd::Record, cmd);
                        item(ui, self, icons::SAVE, "Save…", "Ctrl+S", Cmd::Save, cmd);
                        item(ui, self, icons::SAVE, "Save project", "Ctrl+Shift+S", Cmd::Project, cmd);
                        if self.docs.get(self.now).is_some_and(|d| d.project.is_some()) { item(ui, self, icons::SAVE, "Save project under another name…", "", Cmd::ProjectAs, cmd) }
                        item(ui, self, icons::PENCIL, "Title and artist…", "", Cmd::Tags, cmd);
                        item(ui, self, icons::SWAP, "Convert files…", "", Cmd::Convert, cmd);
                        item(ui, self, icons::CUT, "Split into songs…", "", Cmd::Split, cmd);
                        ui.separator();
                        item(ui, self, icons::X, "Close this sound", "Ctrl+W", Cmd::Close, cmd);
                        item(ui, self, icons::MUSIC, "Open the demo sound", "", Cmd::Demo, cmd);
                        ui.separator();
                        item(ui, self, icons::X, "Exit", "", Cmd::Quit, cmd);
                    });
                    ui.menu_button("Edit", |ui| {
                        for (i, t, k, c) in [(icons::UNDO, "Undo", "Ctrl+Z", Cmd::Undo), (icons::REDO, "Redo", "Ctrl+Y", Cmd::Redo), (icons::CUT, "Cut", "Ctrl+X", Cmd::Cut), (icons::COPY, "Copy", "Ctrl+C", Cmd::Copy),
                            (icons::PASTE, "Paste", "Ctrl+V", Cmd::Paste), (icons::PASTE_NEW, "Paste as a new sound", "", Cmd::PasteNew), (icons::MIX, "Mix over what is there", "Ctrl+M", Cmd::Mix), (icons::TRASH, "Delete", "Del", Cmd::Delete),
                            (icons::TRIM, "Keep only this part", "Ctrl+T", Cmd::Trim), (icons::SELECT_ALL, "Select everything", "Ctrl+A", Cmd::SelectAll), (icons::X, "Select nothing", "", Cmd::SelectNone),
                            (icons::MARK, "Put a marker here, or take it away", "M", Cmd::Mark), (icons::PENCIL, "Names of the markers…", "Shift+M", Cmd::Marks), (icons::FORWARD, "Go to the next marker", "N", Cmd::NextMark), (icons::REWIND, "Go to the marker before", "Shift+N", Cmd::LastMark)] {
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
                        (icons::CLEAN, GREEN, "Fix a recording", "Opens it and removes hiss, humming, clicks", Cmd::Fix),
                        (icons::SWAP, Color32::from_rgb(70, 170, 255), "Convert files", "Many at once: WAV to MP3, anything to anything", Cmd::Convert),
                    ];
                    let k = letters();
                    let w = ((ui.available_width() - 60.0) / 4.0).min(250.0 * k);
                    ui.allocate_ui_with_layout(vec2(w * 4.0 + 60.0, 180.0 * k), Layout::left_to_right(Align::Center), |ui| {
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
                if row(ui, p, icons::CUT, YELLOW, "Split into songs", "Name them and save them all", true).on_hover_text("Cuts a long recording into pieces, each with its own title and file").clicked() {
                    *cmd = Some(Cmd::Split);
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
        format!("{}  {}{}", icons::FILE_MUSIC, d.name, if d.unsaved() { " *" } else { "" })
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
    use crate::sound::from_db;
    fn wait(a: &mut App) {
        while a.job.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(2));
            a.job_done();
        }
    }
    /// "Fix a recording" goes on to the repair; "Open a sound" does not, and neither does the next file.
    #[test]
    fn fixing_opens_the_repair() {
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, StartOptions { test: true, ..Default::default() });
        for (fix, files) in [(true, 1), (false, 1), (true, 0), (false, 1)] {
            a.dialog = Dialog::None;
            a.fix |= fix;
            a.job = Some(Job::start("t".into(), ctx.clone(), move |_| Ok(Done::Opened((0..files).map(|_| ("a.wav".into(), sound::demo(1.0), None)).collect(), vec![], None))));
            wait(&mut a);
            assert_eq!(matches!(a.dialog, Dialog::Effect { kind: Kind::Restore, .. }), fix && files > 0);
        }
        assert_eq!(a.docs.len(), 3);
    }
    #[test]
    fn effects_change_the_right_sound() {
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, StartOptions { test: true, ..Default::default() });
        a.add(Doc::new("t", sound::demo(2.0)));
        a.docs[0].look.select = 20000..60000;
        a.apply(&ctx, Kind::Speed, &[50.0]);
        wait(&mut a);
        assert_eq!((a.docs[0].sound.len(), a.docs[0].look.select.clone()), (88200 + 40000, 20000..100_000));
        a.run(&ctx, Cmd::Undo);
        assert_eq!((a.docs[0].sound.len(), a.docs[0].look.select.clone()), (88200, 20000..60000));
        // Mono: there is no singer in the middle. Nothing is changed, and the user is told.
        a.docs[0].sound = a.docs[0].sound.in_channels(1);
        a.apply(&ctx, Kind::NoVoice, &[100.0, 140.0]);
        wait(&mut a);
        assert!(a.docs[0].undo.is_empty() && a.note.contains("stereo"));
        // Listening: both pieces are made, and nothing is played in a test.
        a.listen(&ctx, Kind::Volume, &[6.0], true);
        while a.trial.waiting() {
            std::thread::sleep(std::time::Duration::from_millis(2));
            a.listen(&ctx, Kind::Volume, &[6.0], true);
        }
        let (x, y) = (a.trial.before.as_ref().unwrap(), a.trial.after.as_ref().unwrap());
        assert!((y.ch[0].data[500] / x.ch[0].data[500] - from_db(6.0)).abs() < 1e-4 && x.len() == 40000 && a.trial.player.is_none());
    }
    #[test]
    fn mixing_goes_on_after_the_end() {
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, StartOptions { test: true, ..Default::default() });
        a.add(Doc::new("t", Sound::new(1000, vec![vec![0.25; 1000]; 2])));
        a.clip = Some(Sound::new(2000, vec![vec![0.5; 2000]]));
        a.docs[0].look.cursor = 600;
        a.run(&ctx, Cmd::Mix);
        let s = &a.docs[0].sound;
        assert_eq!((s.len(), s.ch[1].data[100]), (1600, 0.25));
        assert!((s.ch[1].data[800] - 0.75).abs() < 0.01 && (s.ch[0].data[1300] - 0.5).abs() < 0.01);
    }
    #[test]
    fn large_edits_go_on_in_the_background() {
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, StartOptions { test: true, ..Default::default() });
        let v: Vec<f32> = (0..10_500_000).map(|i| (i % 9973) as f32 / 9973.0).collect();
        a.add(Doc::new("t", Sound::new(48000, vec![v.clone(), v.clone()])));
        let same = |a: &App| (a.docs[0].sound.len(), a.docs[0].sound.ch.iter().all(|c| *c.data == v));
        let n = v.len();
        a.docs[0].look.select = 3_000_000..9_000_000;
        a.run(&ctx, Cmd::Cut);
        assert!(a.job.is_some() && a.docs[0].sound.len() == n, "the window does not wait");
        wait(&mut a);
        assert_eq!((a.docs[0].sound.len(), a.docs[0].look.cursor, a.clip.as_ref().unwrap().len()), (n - 6_000_000, 3_000_000, 6_000_000));
        a.run(&ctx, Cmd::Paste);
        wait(&mut a);
        assert!(same(&a) == (n, true) && a.docs[0].look.select == (3_000_000..9_000_000));
        for (c, len) in [(Cmd::Trim, 6_000_000), (Cmd::Undo, n), (Cmd::Undo, n - 6_000_000), (Cmd::Undo, n), (Cmd::Redo, n - 6_000_000), (Cmd::Undo, n)] {
            a.run(&ctx, c);
            wait(&mut a);
            assert_eq!(a.docs[0].sound.len(), len, "{c:?}");
        }
        assert!(same(&a).1 && a.docs[0].undo.is_empty() && a.docs[0].redo.len() == 3);
        // Stop: everything stays as it was.
        a.docs[0].look.select = 0..n / 2;
        a.run(&ctx, Cmd::Delete);
        a.job.as_ref().unwrap().progress.cancel.store(true, Relaxed);
        wait(&mut a);
        assert!(same(&a) == (n, true));
    }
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
        a.apply(&ctx, Kind::Reverse, &[]);
        wait(&mut a);
        assert_eq!(a.docs[0].sound.len(), 2000);
        for _ in 0..4 {
            a.run(&ctx, Cmd::Undo);
        }
        assert_eq!(a.docs[0].sound.ch[0].data, first);
        assert!(!a.can(Cmd::Undo) && a.can(Cmd::Redo));
    }
    #[test]
    fn a_project_goes_on_another_day() {
        let ctx = egui::Context::default();
        let d = std::path::Path::new("target/sound-tests/project-app");
        let _ = std::fs::remove_dir_all(d);
        std::fs::create_dir_all(d).unwrap();
        let p = d.join("Concert.sonus");
        let new = || App::new(&ctx, StartOptions { test: true, ..Default::default() });
        let mut a = new();
        a.add(Doc::new("Concert.mp3", sound::demo(20.0)));
        a.docs[0].look.cursor = 300_000;
        a.run(&ctx, Cmd::Mark);
        let mut m = (*a.docs[0].sound.marks).clone();
        m[0].name = " Encore ".into();
        a.set_marks(m);
        assert_eq!((a.docs[0].sound.marks[0].name.as_str(), a.docs[0].undo.len()), ("Encore", 2));
        // Only looking at the list is no work; a title is.
        a.docs[0].changed = false;
        a.run(&ctx, Cmd::Split);
        let Dialog::Split(mut s) = std::mem::take(&mut a.dialog) else { panic!() };
        a.docs[0].keep_list(&s);
        assert!(!a.docs[0].unsaved() && a.docs[0].split.is_none());
        assert_eq!(s.list[1].title, "Encore");
        s.list[0].title = "Opening".into();
        a.docs[0].keep_list(&s);
        assert!(a.docs[0].unsaved());
        // Closed and opened again in the same run.
        a.run(&ctx, Cmd::Split);
        assert!(matches!(&a.dialog, Dialog::Split(n) if n.list == s.list));
        a.dialog = Dialog::None;
        a.run(&ctx, Cmd::Close);
        assert!(matches!(a.dialog, Dialog::Leave { quit: false }) && a.docs.len() == 1, "it must ask first");
        a.docs[0].project = Some(p.clone());
        a.docs[0].look.select = 1000..2000;
        a.run(&ctx, Cmd::Project);
        wait(&mut a);
        assert!(!a.docs[0].unsaved() && p.is_file(), "{}", a.note);
        // An MP3 for the finished song: the project stays what it is.
        let song = d.join("x.mp3");
        a.docs[0].changed = true;
        a.job = Some(Job::start("t".into(), ctx.clone(), move |_| Ok(Done::Saved(song))));
        wait(&mut a);
        assert!(a.docs[0].unsaved() && a.docs[0].name == "Concert.sonus" && a.note.contains("not saved yet"));
        // Another day.
        let mut b = new();
        b.open(&ctx, vec![p.clone()]);
        wait(&mut b);
        let o = &b.docs[0];
        assert!(!o.unsaved() && o.project.as_ref() == Some(&p));
        assert_eq!((o.look.select.clone(), o.look.cursor, &o.sound.marks), (1000..2000, 300_000, &a.docs[0].sound.marks));
        b.run(&ctx, Cmd::Split);
        assert!(matches!(&b.dialog, Dialog::Split(n) if n.list == s.list));
        // The ending is added, but never onto a file nobody was asked about.
        assert_eq!(with_end(&d.join("New one. Part 2"), "sonus"), Ok(d.join("New one. Part 2.sonus")));
        assert!(with_end(&d.join("Concert"), "sonus").is_err());
    }
}
