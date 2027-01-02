//! Many files at once into another kind.

use crate::files::{self, Progress};
use crate::icons;
use crate::save::Options;
use crate::theme::{mono, reg, semibold, Palette};
use eframe::egui::{self, vec2, Align, Layout, RichText, Ui};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Waiting,
    /// The new file, and what the user should know about the old one.
    Good(PathBuf, Option<String>),
    Bad(String),
}

pub struct Item { pub from: PathBuf, size: u64, pub state: State }

#[derive(Default)]
pub struct Convert { pub list: Vec<Item>, pub note: String }

pub enum Want { Nothing, Files, AddFolder, Folder, Beside, Go, Close }

/// Programs written in TypeScript have the same endings as films from television and camcorders.
fn program_text(p: &Path) -> bool {
    use std::io::Read;
    if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ts") || x.eq_ignore_ascii_case("mts")) {
        return false;
    }
    let mut head = vec![];
    let _ = std::fs::File::open(p).and_then(|f| f.take(2048).read_to_end(&mut head));
    crate::film::shape(&head).is_none()
}

/// Files as they are; of folders every sound file in them and below.
fn all(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    fn into(d: &Path, out: &mut Vec<PathBuf>, deep: usize) {
        let mut l: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().collect();
        l.sort_by_key(|e| e.file_name());
        for e in l {
            // What links point to is left out: they can lead in circles.
            let Ok(k) = e.file_type() else { continue };
            let p = e.path();
            if k.is_dir() && deep < 30 {
                into(&p, out, deep + 1);
            } else if k.is_file() && p.extension().is_some_and(|x| files::READS.contains(&x.to_string_lossy().to_lowercase().as_str())) && !program_text(&p) {
                out.push(p);
            }
        }
    }
    let mut out = vec![];
    for p in paths {
        if p.is_dir() { into(&p, &mut out, 0) } else { out.push(p) }
    }
    out
}

impl Convert {
    pub fn add(&mut self, paths: Vec<PathBuf>) {
        let asked = !paths.is_empty();
        let mut have: HashSet<PathBuf> = self.list.iter().map(|i| i.from.clone()).collect();
        let before = self.list.len();
        for p in all(paths) {
            if have.insert(p.clone()) {
                self.list.push(Item { size: std::fs::metadata(&p).map_or(0, |m| m.len()), from: p, state: State::Waiting });
            }
        }
        self.note = if asked && self.list.len() == before { "No new sound files were found there.".into() } else { String::new() };
    }
    /// Everything that is not done yet.
    pub fn open_ones(&self) -> Vec<PathBuf> {
        self.list.iter().filter(|i| !matches!(i.state, State::Good(..))).map(|i| i.from.clone()).collect()
    }
    /// With other options everything is to be done again.
    pub fn again(&mut self) {
        self.list.iter_mut().for_each(|i| i.state = State::Waiting);
    }
    pub fn finished(&mut self, done: Vec<(PathBuf, State)>, stopped: bool) {
        let good = done.iter().filter(|d| matches!(d.1, State::Good(..))).count();
        let bad = done.iter().filter(|d| matches!(d.1, State::Bad(_))).count();
        for (p, s) in done {
            if let Some(i) = self.list.iter_mut().find(|i| i.from == p) { i.state = s }
        }
        self.note = format!("{}{good} {} converted{}", if stopped { "Stopped. " } else { "" }, if good == 1 { "file was" } else { "files were" }, if bad > 0 { format!(", {bad} could not be.") } else { ".".into() });
    }
}

/// The new names: like the old ones with another ending. Nothing that is already there is touched, and no name comes twice.
fn targets(list: &[PathBuf], folder: Option<&Path>, end: &str) -> Vec<PathBuf> {
    let mut used = HashSet::new();
    list.iter().map(|p| {
        let dir = folder.or(p.parent()).unwrap_or(Path::new(""));
        let stem = p.file_stem().unwrap_or_default().to_string_lossy();
        (1..).map(|k| dir.join(if k == 1 { format!("{stem}.{end}") } else { format!("{stem} ({k}).{end}") }))
            .find(|t| !t.exists() && used.insert(t.to_string_lossy().to_lowercase())).unwrap()
    }).collect()
}

/// Some at the same time. What is finished stays, even after Stop. True: it was stopped.
pub fn run(list: &[PathBuf], folder: Option<&Path>, o: &Options, end: &str, p: &Progress) -> Result<(Vec<(PathBuf, State)>, bool), String> {
    if let Some(f) = folder.filter(|f| !f.is_dir()) {
        return Err(format!("This folder is not there: {}. Choose another one.", f.display()));
    }
    let to = targets(list, folder, end);
    // Opening and saving, each 0 to 1000.
    let each: Vec<[Progress; 2]> = list.iter().map(|_| Default::default()).collect();
    let (next, ready) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let out = Mutex::new(vec![State::Waiting; list.len()]);
    // A very long sound needs much memory: only one of these at a time.
    let big = Mutex::new(());
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4)).min(list.len().max(1));
    p.done.store(1, Relaxed);
    std::thread::scope(|t| {
        let all: Vec<_> = (0..threads).map(|_| t.spawn(|| loop {
            let i = next.fetch_add(1, Relaxed);
            if i >= list.len() || p.cancel.load(Relaxed) {
                return;
            }
            let _one = (std::fs::metadata(&list[i]).map_or(0, |m| m.len()) > 50_000_000).then(|| big.lock().unwrap_or_else(|e| e.into_inner()));
            // A file that is broken in an unexpected way must not end the others.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let (s, note) = files::open(&list[i], &each[i][0])?;
                each[i][0].done.store(1000, Relaxed);
                crate::save::save(&s, o, &to[i], &each[i][1])?;
                Ok(note)
            })).unwrap_or_else(|_| Err("Something unexpected is in this file.".to_string()));
            out.lock().unwrap()[i] = match r {
                Ok(note) => State::Good(to[i].clone(), note),
                Err(e) if e.is_empty() => State::Waiting,
                Err(e) => State::Bad(e),
            };
            each[i].iter().for_each(|e| e.done.store(1000, Relaxed));
            ready.fetch_add(1, Relaxed);
        })).collect();
        while !all.iter().all(|t| t.is_finished()) {
            std::thread::sleep(std::time::Duration::from_millis(30));
            if p.cancel.load(Relaxed) {
                each.iter().flatten().for_each(|e| e.cancel.store(true, Relaxed));
            }
            let sum: u64 = each.iter().flatten().map(|e| e.done.load(Relaxed)).map(|d| if d > 1000 { 0 } else { d as u64 }).sum();
            p.done.store((sum / (2 * list.len().max(1) as u64)).clamp(1, 1000) as u32, Relaxed);
            *p.says.lock().unwrap() = format!("{} of {} files finished", ready.load(Relaxed), list.len());
        }
    });
    let out = out.into_inner().unwrap();
    let stopped = p.cancel.load(Relaxed) && out.contains(&State::Waiting);
    Ok((list.iter().cloned().zip(out).collect(), stopped))
}

/// The window. `folder`: where the new files go; None: beside the old ones.
pub fn show(ui: &mut Ui, p: &Palette, c: &mut Convert, folder: Option<&Path>, name: &str, kinds: impl FnOnce(&mut Ui)) -> Want {
    let mut want = Want::Nothing;
    ui.label(RichText::new("Your files stay as they are; new ones are made from them. You can also drop files or folders here.").font(reg(12.5)).color(p.text_muted));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button(format!("{}  Add files…", icons::FILE_MUSIC)).clicked() { want = Want::Files }
        if ui.button(format!("{}  Add a folder…", icons::OPEN)).on_hover_text("Every sound file in it, also in the folders inside").clicked() { want = Want::AddFolder }
        if ui.add_enabled(!c.list.is_empty(), egui::Button::new("Empty the list")).clicked() { *c = Convert::default() }
        if !c.list.is_empty() {
            let mb = c.list.iter().map(|i| i.size).sum::<u64>() as f64 / 1e6;
            ui.label(RichText::new(format!("{} files, {mb:.1} MB", c.list.len())).color(p.text_muted));
        }
    });
    ui.add_space(4.0);
    egui::Frame::new().fill(p.bg).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
        let high = 200.0;
        ui.set_width(ui.available_width());
        ui.set_min_height(high);
        if c.list.is_empty() {
            ui.label(RichText::new("No files yet.").color(p.text_muted));
        }
        let mut gone = None;
        let line = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().id_salt("convert").max_height(high).auto_shrink(false).show_rows(ui, line, c.list.len(), |ui, rows| for k in rows {
            let i = &c.list[k];
            ui.horizontal(|ui| {
                ui.set_height(line);
                let (mark, color, says) = match &i.state {
                    State::Waiting => (icons::FILE_MUSIC, p.text_muted, String::new()),
                    State::Good(t, note) => (icons::CHECK_CIRCLE, if note.is_some() { p.caution } else { p.good }, format!("{} {}", t.file_name().unwrap_or_default().to_string_lossy(), note.as_deref().unwrap_or(""))),
                    State::Bad(e) => (icons::X, p.bad, e.clone()),
                };
                if ui.add(egui::Button::new(icons::X).frame(false)).on_hover_text("Take it off the list. The file itself stays").clicked() { gone = Some(k) }
                ui.label(RichText::new(mark).color(color));
                let half = ui.available_width() * if says.is_empty() { 0.8 } else { 0.45 };
                ui.allocate_ui_with_layout(vec2(half, line), Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(i.from.file_name().unwrap_or_default().to_string_lossy()).truncate()).on_hover_text(i.from.display().to_string());
                });
                if says.is_empty() {
                    ui.label(RichText::new(format!("{:.1} MB", i.size as f64 / 1e6)).font(mono(11.5)).color(p.text_muted));
                } else {
                    ui.add(egui::Label::new(RichText::new(&says).color(color)).truncate()).on_hover_text(&says);
                }
            });
        });
        if let Some(k) = gone { c.list.remove(k); }
    });
    ui.add_space(6.0);
    kinds(ui);
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label("Put the new files:");
        if ui.radio(folder.is_none(), "beside the old ones").clicked() { want = Want::Beside }
        if ui.radio(folder.is_some(), match folder { Some(f) => format!("into {}", f.display()), None => "into another folder…".into() }).clicked() { want = Want::Folder }
        if folder.is_some() && ui.button("Change…").clicked() { want = Want::Folder }
    });
    if !c.note.is_empty() {
        ui.label(RichText::new(&c.note).font(semibold(13.5)).color(p.caution));
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let n = c.open_ones().len();
        let t = match n { 0 => "Convert".into(), 1 => format!("Convert 1 file to {name}"), _ => format!("Convert {n} files to {name}") };
        if ui.add_enabled(n > 0, egui::Button::new(RichText::new(t).font(semibold(14.0)))).clicked() { want = Want::Go }
        if ui.button("Close").clicked() { want = Want::Close }
    }));
    want
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save::Format;
    use crate::sound::demo;
    #[test]
    fn many_files_become_another_kind() {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("sound-tests").join(format!("convert-{}", std::process::id()));
        let (a, b, to) = (d.join("a"), d.join("b"), d.join("out"));
        for x in [&a, &b, &to] { std::fs::create_dir_all(x).unwrap() }
        let p = Progress::default();
        let wav = Options { format: Format::Wav, ..Default::default() };
        let mut s = demo(1.5);
        s.tags = std::sync::Arc::new(crate::tags::Tags { title: "Evening".into(), ..Default::default() });
        for f in [a.join("one.wav"), a.join("two.wav"), b.join("One.wav")] { crate::save::save(&s, &wav, &f, &p).unwrap() }
        std::fs::write(b.join("broken.mp3"), [7u8; 3000]).unwrap();
        std::fs::write(b.join("letter.txt"), "no sound").unwrap();
        std::fs::write(to.join("two.flac"), "already there").unwrap();
        let mut c = Convert::default();
        c.add(vec![a.clone(), b.clone()]);
        c.add(vec![a.join("one.wav")]);
        assert!(c.list.len() == 4 && c.note.starts_with("No new"));
        let flac = Options { format: Format::Flac, ..Default::default() };
        let (done, stopped) = run(&c.open_ones(), Some(&to), &flac, "flac", &p).unwrap();
        c.finished(done, stopped);
        assert_eq!(c.note, "3 files were converted, 1 could not be.");
        // One name twice, one already there: nothing was replaced.
        let mut names: Vec<String> = std::fs::read_dir(&to).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_lowercase()).collect();
        names.sort();
        assert_eq!(names, ["one (2).flac", "one.flac", "two (2).flac", "two.flac"]);
        assert_eq!(std::fs::read(to.join("two.flac")).unwrap(), b"already there");
        let (o, _) = files::open(&to.join("two (2).flac"), &p).unwrap();
        assert!(o.len() == s.len() && o.tags.title == "Evening");
        // Only the broken one is left, until the options change.
        assert_eq!(c.open_ones(), [b.join("broken.mp3")]);
        c.again();
        assert_eq!(c.open_ones().len(), 4);
        // Beside the old ones; and a stopped run.
        let (done, _) = run(&[a.join("two.wav")], None, &wav, "wav", &p).unwrap();
        assert_eq!(done[0].1, State::Good(a.join("two (2).wav"), None));
        p.cancel.store(true, Relaxed);
        let (done, stopped) = run(&[a.join("one.wav")], None, &flac, "flac", &p).unwrap();
        assert!(stopped && done[0].1 == State::Waiting && !a.join("one.flac").exists());
        assert!(run(&[], Some(&d.join("none")), &flac, "flac", &p).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
