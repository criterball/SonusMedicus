//! What can be undone. Of every step only what it changed is kept: a small cut in a long recording costs next to nothing.
//! When it becomes much all the same, the oldest steps move from memory to the disk until the program ends.

use crate::big::{Maker, Samples, FREE};
use crate::sound::{Channel, Sound};
use crate::tags::Tags;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// So many samples of all steps together stay in memory: 600 MB.
const MOST: usize = 150_000_000;

static HELD: AtomicUsize = AtomicUsize::new(0);

enum Place {
    /// The third is what was counted for it.
    Here(Arc<Samples>, Range<usize>, usize),
    /// The file vanishes by itself when it is closed, even if the program crashes.
    Disk(File, usize),
}
impl Drop for Place {
    fn drop(&mut self) {
        if let Place::Here(_, _, n) = self {
            HELD.fetch_sub(*n, Relaxed);
        }
    }
}

/// One channel as it was: `before` samples like now, then `own`, then `after` samples like now.
#[derive(Clone)]
struct Change {
    before: usize,
    after: usize,
    own: Arc<Mutex<Place>>,
}

#[derive(Clone)]
pub struct Step {
    pub what: String,
    pub select: Range<usize>,
    rate: u32,
    tags: Arc<Tags>,
    marks: Arc<Vec<crate::sound::Mark>>,
    ch: Vec<Change>,
}

fn same(a: &f32, b: &f32) -> bool {
    a.to_bits() == b.to_bits()
}

impl Step {
    /// Everything needed to come from `now` back to `old`.
    pub fn new(what: &str, select: Range<usize>, old: &Sound, now: &Sound) -> Step {
        let ch = old.ch.iter().enumerate().map(|(i, c)| {
            let (d, n) = (&c.data, now.ch.get(i).map_or(&[][..], |c| &c.data[..]));
            if now.ch.get(i).is_some_and(|n| Arc::ptr_eq(&n.data, d)) {
                return Change { before: d.len(), after: 0, own: Arc::new(Mutex::new(Place::Here(Channel::new(vec![]).data, 0..0, 0))) };
            }
            let before = d.iter().zip(n).take_while(|(a, b)| same(a, b)).count();
            let after = d[before..].iter().rev().zip(n[before..].iter().rev()).take_while(|(a, b)| same(a, b)).count();
            let r = before..d.len() - after;
            // Nearly all of it: the old samples themselves, without a copy.
            let (data, r) = if r.len() > d.len() / 2 { (d.clone(), r) } else { ({ let mut m = Maker::new(r.len()); m.add(&d[r.clone()]); m.done().data }, 0..r.len()) };
            // What lies on the disk costs nothing here.
            let n = if data.on_disk() { 0 } else { data.len() };
            HELD.fetch_add(n, Relaxed);
            Change { before, after, own: Arc::new(Mutex::new(Place::Here(data, r, n))) }
        }).collect();
        Step { what: what.into(), select, rate: old.rate, tags: old.tags.clone(), marks: old.marks.clone(), ch }
    }

    pub fn apply(&self, now: &Sound) -> Result<Sound, String> {
        let ch = self.ch.iter().enumerate().map(|(i, c)| {
            let n = now.ch.get(i).map_or(&[][..], |c| &c.data[..]);
            let mut own = c.own.lock().unwrap();
            let len = match &*own { Place::Here(_, r, _) => r.len(), Place::Disk(_, n) => *n };
            if len == 0 && c.before == n.len() && c.after == 0 {
                return Ok(now.ch[i].clone());
            }
            if let Place::Here(d, r, _) = &*own && *r == (0..d.len()) && c.before + c.after == 0 {
                return Ok(Channel::shared(d.clone()));
            }
            let mut all = Maker::new(c.before + len + c.after);
            all.add(&n[..c.before]);
            match &mut *own {
                Place::Here(d, r, _) => all.add(&d[r.clone()]),
                Place::Disk(f, n) => each(f, *n, |p| all.add(p)).map_err(|e| format!("This step could not be read back from the disk: {e}"))?,
            }
            all.add(&n[n.len() - c.after..]);
            Ok(all.done())
        }).collect::<Result<_, String>>()?;
        Ok(Sound { rate: self.rate, ch, tags: self.tags.clone(), marks: self.marks.clone() })
    }
}

pub fn load(f: &mut File, n: usize, to: &mut Vec<f32>) -> std::io::Result<()> {
    each(f, n, |p| to.extend_from_slice(p))
}
fn each(f: &mut File, n: usize, mut to: impl FnMut(&[f32])) -> std::io::Result<()> {
    f.seek(SeekFrom::Start(0))?;
    let mut b = vec![0u8; 1 << 20];
    let mut left = n * 4;
    while left > 0 {
        let k = left.min(b.len());
        f.read_exact(&mut b[..k])?;
        to(&b[..k].as_chunks::<4>().0.iter().map(|v| f32::from_le_bytes(*v)).collect::<Vec<f32>>());
        left -= k;
    }
    Ok(())
}

/// A file that nobody finds later.
pub fn passing(folder: &Path) -> std::io::Result<File> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    std::fs::create_dir_all(folder)?;
    let p = folder.join(format!("{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Relaxed)));
    let mut o = File::options();
    o.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_DELETE_ON_CLOSE
        o.custom_flags(0x0400_0000);
    }
    let f = o.open(&p)?;
    #[cfg(unix)]
    std::fs::remove_file(&p)?;
    Ok(f)
}

fn store(folder: &Path, d: &[f32], spare: u64) -> std::io::Result<File> {
    if crate::system::free(folder).is_none_or(|f| f < spare + d.len() as u64 * 4) {
        return Err(std::io::Error::other("too little room"));
    }
    let mut f = passing(folder)?;
    for part in d.chunks(1 << 18) {
        f.write_all(&part.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
    }
    Ok(f)
}

/// Moves the oldest steps to the disk if there are too many samples in memory. In the background; a step can be used meanwhile.
pub fn tidy<'a>(steps: impl Iterator<Item = &'a Step>, folder: Option<std::path::PathBuf>) -> Option<std::thread::JoinHandle<()>> {
    tidy_above(steps, folder, MOST, FREE)
}
fn tidy_above<'a>(steps: impl Iterator<Item = &'a Step>, folder: Option<std::path::PathBuf>, most: usize, spare: u64) -> Option<std::thread::JoinHandle<()>> {
    let folder = folder?.join("undo");
    let mut over = HELD.load(Relaxed).saturating_sub(most);
    let mut list = vec![];
    for c in steps.flat_map(|s| &s.ch) {
        if over == 0 {
            break;
        }
        if let Place::Here(_, _, n) = &*c.own.lock().unwrap() && *n > 100_000 {
            over = over.saturating_sub(*n);
            list.push(c.own.clone());
        }
    }
    (!list.is_empty()).then(|| std::thread::spawn(move || {
        for own in list {
            let (d, r) = match &*own.lock().unwrap() { Place::Here(d, r, _) => (d.clone(), r.clone()), _ => continue };
            // No room, or it cannot be written: then it stays in memory, as before.
            let Ok(f) = store(&folder, &d[r.clone()], spare) else { return };
            drop(d);
            *own.lock().unwrap() = Place::Disk(f, r.len());
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn equal(a: &Sound, b: &Sound) -> bool {
        a.rate == b.rate && a.ch.len() == b.ch.len() && a.marks == b.marks && a.ch.iter().zip(&b.ch).all(|(a, b)| a.data.len() == b.data.len() && a.data.iter().zip(b.data.iter()).all(|(a, b)| same(a, b)) && a.range(0..usize::MAX) == b.range(0..usize::MAX))
    }
    fn kept(s: &Step) -> usize {
        s.ch.iter().map(|c| match &*c.own.lock().unwrap() { Place::Here(_, _, n) => *n, _ => 0 }).sum()
    }
    #[test]
    fn steps_bring_everything_back_and_stay_small() {
        let a = Sound { marks: Arc::new([5, 70000].map(crate::sound::Mark::new).to_vec()), ..crate::sound::demo(5.0) };
        let n = a.len();
        let silent = Sound::new(44100, vec![vec![0.0; 1000]; 2]);
        // Cut, put in, replaced, at both ends, everything gone, another rate, one channel, only a marker.
        for (name, b, most) in [
            ("cut", a.without(50000..51000), 2000), ("put in", a.with(40000..40000, &silent), 0), ("replaced", a.with(9000..10000, &silent), 2000),
            ("start", a.without(0..500), 1000), ("end", a.without(n - 500..n), 1000), ("nothing left", a.without(0..n), n * 2),
            ("rate", a.at_rate(22050), n * 2), ("mono", a.in_channels(1), n * 2), ("same", Sound { marks: Arc::default(), ..a.clone() }, 0),
        ] {
            let back = Step::new("x", 0..0, &a, &b);
            let forth = Step::new("x", 0..0, &b, &a);
            assert!(kept(&back) <= most, "{name}: {}", kept(&back));
            assert!(equal(&back.apply(&b).unwrap(), &a), "{name} back");
            assert!(equal(&forth.apply(&a).unwrap(), &b), "{name} forth");
        }
    }
    #[test]
    fn old_steps_go_to_the_disk() {
        let d = std::env::temp_dir().join(format!("sonus-past-{}", std::process::id()));
        let a = crate::sound::demo(4.0);
        let b = a.shaped(0..a.len(), |v, _| v * 0.5);
        let s = Step::new("x", 0..0, &a, &b);
        if std::env::var_os("SE_DISK").is_some() {
            return; // Everything is there from the start.
        }
        // A full disk is left alone.
        tidy_above([&s].into_iter(), Some(d.clone()), 0, u64::MAX / 2).unwrap().join().unwrap();
        assert_eq!(kept(&s), a.len() * 2);
        tidy_above([&s].into_iter(), Some(d.clone()), 0, 0).unwrap().join().unwrap();
        assert_eq!(kept(&s), 0, "it is on the disk");
        assert!(equal(&s.apply(&b).unwrap(), &a) && equal(&s.apply(&b).unwrap(), &a));
        drop(s);
        // Nothing stays behind.
        assert_eq!(std::fs::read_dir(d.join("undo")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
