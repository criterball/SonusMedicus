//! Unfinished work in one file (.sonus): the sound, the named markers, the list of songs, and the place where the user was.
//! It is a FLAC file with one more block. So the sound can be rescued even without this program: renamed to .flac, other players read it.

use crate::files::{plain, Progress};
use crate::picture::Look;
use crate::sound::{Mark, Sound};
use crate::split::Work;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

pub const END: &str = "sonus";
const ID: &[u8; 4] = b"SonM";
const VERSION: u32 = 1;
const FULL: f64 = 8_388_608.0;

/// What a sound file cannot hold.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct State {
    version: u32,
    /// The sound was written softer, so that nothing too loud is cut off: 2 to the power of this.
    softer: u32,
    marks: Vec<Mark>,
    select: (usize, usize),
    cursor: usize,
    view: (f64, f64),
    pub split: Option<Work>,
}

impl State {
    pub fn new(s: &Sound, look: &Look, split: Option<Work>) -> State {
        State { version: VERSION, softer: 0, marks: (*s.marks).clone(), select: (look.select.start, look.select.end), cursor: look.cursor, view: (look.from, look.to), split }
    }
    /// The view as it was. Nothing in the file is trusted.
    pub fn look(&self, len: usize) -> Look {
        let mut l = Look::all(len);
        let (a, b) = (self.select.0.min(len), self.select.1.min(len));
        l.select = if a < b { a..b } else { 0..0 };
        l.cursor = self.cursor.min(len);
        if self.view.0.is_finite() && self.view.1.is_finite() && self.view.1 > self.view.0 {
            l.show(self.view.0, self.view.1 - self.view.0, len);
        }
        l
    }
    /// The sound as it was, with its named markers.
    pub fn finish(&self, s: Sound) -> Sound {
        let mut marks: Vec<Mark> = self.marks.iter().filter(|m| m.at <= s.len()).cloned().collect();
        marks.sort_by_key(|m| m.at);
        let k = (1u32 << self.softer.min(24)) as f32;
        let s = if self.softer > 0 { Sound { tags: s.tags.clone(), ..crate::live::each(&s, |_, v| v * k) } } else { s };
        Sound { marks: Arc::new(marks), ..s }
    }
    /// Made by a later version, which may have put more into it.
    pub fn newer(&self) -> bool {
        self.version > VERSION
    }
}

/// Saves the sound in 24 bits, which holds every 16 and 24 bit recording exactly.
pub fn save(s: &Sound, mut state: State, path: &Path, p: &Progress) -> Result<(), String> {
    if s.len() == 0 {
        return Err("There is nothing to save: the sound is empty.".into());
    }
    let (low, high) = s.ch.iter().filter_map(|c| c.range(0..s.len())).fold((0f64, 0f64), |(l, h), r| (l.min(r.0 as f64), h.max(r.1 as f64)));
    while state.softer < 24 && (high * FULL > FULL * (1u32 << state.softer) as f64 - 1.0 || -low > (1u32 << state.softer) as f64) {
        state.softer += 1;
    }
    let by = FULL / (1u32 << state.softer) as f64;
    let b = [&ID[..], &serde_json::to_vec(&state).map_err(|e| e.to_string())?].concat();
    if b.len() >= 1 << 24 {
        return Err("There are too many markers and titles for one file.".into());
    }
    // The block of our own first; the last one carries the mark of the last.
    let rest = s.tags.flac(&s.places());
    let more = [&[2 | if rest.is_empty() { 0x80 } else { 0 }][..], &(b.len() as u32).to_be_bytes()[1..], &b, &rest].concat();
    let len = s.len();
    crate::save::put(path, |w| crate::flac::write(w, s.ch.len(), len, s.rate, 24, false, &more, |c, i| (s.ch[c].data[i] as f64 * by).round().clamp(-FULL, FULL - 1.0) as i32, |at| {
        p.done.store((at as u64 * 1000 / len as u64) as u32, Relaxed);
        if p.cancel.load(Relaxed) { Err(String::new()) } else { Ok(()) }
    }))
}

/// What is written in the block of our own; None: an ordinary file.
pub fn state(path: &Path) -> Result<Option<State>, String> {
    let mut f = File::open(path).map_err(plain)?;
    let mut h = [0u8; 4];
    if f.read_exact(&mut h).is_err() || &h != b"fLaC" {
        return Ok(None);
    }
    while f.read_exact(&mut h).is_ok() {
        let n = u32::from_be_bytes([0, h[1], h[2], h[3]]) as u64;
        if h[0] & 127 == 2 {
            let mut b = vec![];
            (&mut f).take(n).read_to_end(&mut b).map_err(plain)?;
            if let Some(b) = b.strip_prefix(ID) {
                return serde_json::from_slice(b).map(Some).map_err(|_| "The markers, titles and cuts in this project are damaged. The sound itself was opened.".into());
            }
        } else if f.seek(SeekFrom::Current(n as i64)).is_err() {
            break;
        }
        if h[0] > 127 {
            break;
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split::{Split, Way};
    use crate::tags::Tags;

    fn folder(n: &str) -> std::path::PathBuf {
        let d = Path::new("target/sound-tests").join(n);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn open(p: &Path) -> (Sound, Option<String>) {
        crate::files::open(p, &Progress::default()).unwrap()
    }

    #[test]
    fn everything_comes_back() {
        let d = folder("project");
        let p = d.join("My concert.sonus");
        let tags = Tags { title: "Grüße".into(), artist: "東京".into(), cover: Some(("image/png".into(), b"\x89PNG\r\n\x1a\nabc".to_vec())), ..Default::default() };
        // 16 and 24 bit values, and some of the program's own in between.
        let ch = vec![(0i64..90_000).map(|i| ((i * 7919) % 65536 - 32768) as f32 / 32768.0).collect(), (0i64..90_000).map(|i| ((i * 104_729) % 16_777_216 - 8_388_608) as f32 / 8_388_608.0).collect::<Vec<f32>>()];
        let marks = vec![Mark::new(5), Mark { at: 40_001, name: "Applause = \"loud\"".into() }, Mark { at: 90_000, name: "終".into() }];
        let s = Sound { tags: Arc::new(tags.clone()), marks: Arc::new(marks.clone()), ..Sound::new(22050, ch) };
        let mut look = Look::all(s.len());
        look.show(1000.0, 5000.0, s.len());
        (look.select, look.cursor) = (1200..3400, 2000);
        let mut w = Split::new(1, &s, &Way::default(), None);
        w.list[0].title = "First".into();
        w.all.album = "Live".into();
        let st = State::new(&s, &look, Some(w.work()));
        save(&s, st, &p, &Progress::default()).unwrap();
        let (r, note) = open(&p);
        assert_eq!(note, None);
        assert!(r.ch.iter().zip(&s.ch).all(|(a, b)| a.data[..] == b.data[..]), "not the same to the last bit");
        assert_eq!((&*r.marks, &*r.tags, r.rate), (&marks, &tags, 22050));
        let st = state(&p).unwrap().unwrap();
        let l = st.look(r.len());
        assert_eq!((l.select.clone(), l.cursor, l.from, l.to), (1200..3400, 2000, 1000.0, 6000.0));
        let again = Split::new(1, &r, &Way::default(), st.split.as_ref());
        assert_eq!((&again.list, again.all.album.as_str(), again.note.as_str()), (&w.list, "Live", ""));
        // Saved over itself; nothing is left beside it.
        save(&r, State::new(&r, &l, None), &p, &Progress::default()).unwrap();
        assert!(state(&p).unwrap().unwrap().split.is_none());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        // Stopped: the old file is untouched.
        let old = std::fs::read(&p).unwrap();
        let stop = Progress::default();
        stop.cancel.store(true, Relaxed);
        assert_eq!(save(&r, State::new(&r, &l, None), &p, &stop), Err(String::new()));
        assert!(std::fs::read(&p).unwrap() == old && std::fs::read_dir(&d).unwrap().count() == 1);
        // A player that knows only FLAC reads it, too; an ordinary FLAC file is no project.
        let f = d.join("x.flac");
        crate::save::save(&r, &crate::save::Options { format: crate::save::Format::Flac, ..Default::default() }, &f, &Progress::default()).unwrap();
        assert_eq!(state(&f), Ok(None));
    }
    #[test]
    fn too_loud_is_not_cut_off() {
        let p = folder("project-loud").join("a.sonus");
        for top in [1.0f32, 1.5, 7.3, 900.0] {
            let s = Sound::new(8000, vec![(0..20_000).map(|i| (i as f32 * 0.1).sin() * top).collect()]);
            save(&s, State::new(&s, &Look::all(s.len()), None), &p, &Progress::default()).unwrap();
            let (r, _) = open(&p);
            let off = r.ch[0].data.iter().zip(s.ch[0].data.iter()).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(off <= top * 2.0 / 8_388_608.0, "{top}: {off}");
            // Saving again and again loses nothing more.
            save(&r, State::new(&r, &Look::all(r.len()), None), &p, &Progress::default()).unwrap();
            assert!(open(&p).0.ch[0].data[..] == r.ch[0].data[..]);
        }
    }
    #[test]
    fn damaged_or_strange_projects() {
        let p = folder("project-bad").join("a.sonus");
        let s = crate::sound::demo(1.0);
        let put = |json: &str| {
            let b = [&ID[..], json.as_bytes()].concat();
            let more = [&[0x82][..], &(b.len() as u32).to_be_bytes()[1..], &b].concat();
            let mut w = File::create(&p).unwrap();
            crate::flac::write(&mut w, 1, s.len(), s.rate, 24, false, &more, |_, i| (s.ch[0].data[i] as f64 * FULL) as i32, |_| Ok(())).unwrap();
        };
        put("{broken");
        let (r, note) = open(&p);
        assert!(r.len() == s.len() && note.unwrap().contains("damaged"));
        put(r#"{"version":9,"softer":99,"marks":[{"at":99999999999,"name":"far"},{"at":7},{"at":3}],"select":[50,10],"cursor":99999999999,"view":[9,-5],"more":1,
            "split":{"len":5,"list":[{"at":{"start":9999999999,"end":3}},{"at":{"start":500,"end":9999999999},"title":"T"}]}}"#);
        let (r, note) = open(&p);
        assert!(note.unwrap().contains("newer"));
        assert_eq!(*r.marks, [3, 7]);
        let st = state(&p).unwrap().unwrap();
        let l = st.look(r.len());
        assert_eq!((l.select.clone(), l.cursor), (0..0, r.len()));
        let w = Split::new(1, &r, &Way::default(), st.split.as_ref());
        assert_eq!((w.list.len(), w.list[0].at.clone(), w.list[0].title.as_str()), (1, 500..r.len(), "T"));
        assert!(!w.note.is_empty());
    }
}
