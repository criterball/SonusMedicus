//! Where the samples of a sound lie. Short ones in memory. When the large ones together become too much for it, in a file that
//! the system shows to the program as if it were memory: it reads what is needed, and forgets it again when others need the room.

use crate::sound::{low_high, Channel, BLOCK};
use memmap2::Mmap;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;

/// So many samples of all large channels together stay in memory: 600 MB.
const MOST: usize = 150_000_000;
/// Shorter channels are not worth a file.
const SMALL: usize = 4_000_000;
/// The disk is never filled further than this: recordings need the room more.
pub const FREE: u64 = 5_000_000_000;
/// Samples collected before they go on; whole blocks of the picture.
const PART: usize = BLOCK << 8;

static HELD: AtomicUsize = AtomicUsize::new(0);

enum Place {
    /// The number is what was counted for it.
    Memory(Vec<f32>, usize),
    /// The file vanishes by itself when it is closed, even if the program crashes. The order matters: first the view, then the file.
    Disk(Mmap, #[allow(dead_code)] File),
}
pub struct Samples(Place);

impl std::ops::Deref for Samples {
    type Target = [f32];
    fn deref(&self) -> &[f32] {
        match &self.0 {
            Place::Memory(v, _) => v,
            // The file was written by this program as plain f32 and is known to nobody else; a view begins at a whole page.
            Place::Disk(m, _) => unsafe { std::slice::from_raw_parts(m.as_ptr().cast(), m.len() / 4) },
        }
    }
}
impl Drop for Samples {
    fn drop(&mut self) {
        if let Place::Memory(_, n) = self.0 {
            HELD.fetch_sub(n, Relaxed);
        }
    }
}
impl Samples {
    pub fn on_disk(&self) -> bool {
        matches!(self.0, Place::Disk(..))
    }
    /// Waits until these samples are in memory, so that whoever reads them next need not.
    pub fn fetch(&self, r: std::ops::Range<usize>) {
        if self.on_disk() {
            let r = r.start.min(self.len())..r.end.min(self.len());
            // One sample of every page is enough.
            self[r].iter().step_by(1024).for_each(|v| { std::hint::black_box(unsafe { std::ptr::read_volatile(v) }); });
        }
    }
}
impl<T: AsRef<[f32]>> PartialEq<T> for Samples {
    fn eq(&self, o: &T) -> bool {
        **self == *o.as_ref()
    }
}
impl AsRef<[f32]> for Samples {
    fn as_ref(&self) -> &[f32] {
        self
    }
}
impl std::fmt::Debug for Samples {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} samples", self.len())
    }
}

/// Every sound on the disk, however short: cargo test with SE_DISK=1.
fn all_on_disk() -> bool {
    cfg!(test) && std::env::var_os("SE_DISK").is_some()
}

/// Builds a channel piece by piece; a long one is never in memory as a whole.
pub struct Maker { buf: Vec<f32>, peaks: Vec<(f32, f32)>, memory: Vec<f32>, counted: usize, file: Option<File>, written: usize, planned: usize }

impl Maker {
    /// For about so many samples.
    pub fn new(len: usize) -> Maker {
        let mut m = Maker::place(len);
        if m.file.is_none() {
            m.memory.reserve_exact(len);
        }
        m
    }
    fn place(len: usize) -> Maker {
        let mut m = Maker { buf: vec![], peaks: Vec::with_capacity(len / BLOCK + 1), memory: vec![], counted: 0, file: None, written: 0, planned: len };
        if all_on_disk() || len > SMALL {
            if all_on_disk() || HELD.load(Relaxed) + len > MOST {
                m.file = Maker::room(len);
            }
            if m.file.is_none() {
                m.counted = len;
                HELD.fetch_add(len, Relaxed);
            }
        }
        m
    }
    /// A file for so many samples, if the disk has the room.
    fn room(len: usize) -> Option<File> {
        crate::settings::folder().map(|f| f.join("undo")).filter(|f| {
            let _ = std::fs::create_dir_all(f);
            crate::system::free(f).is_some_and(|free| free > FREE + len as u64 * 4)
        }).and_then(|f| crate::past::passing(&f).ok())
    }
    /// It becomes longer than was said, as films do, which do not tell their length: counts it, and goes to the disk when it is too much.
    fn longer(&mut self, len: usize) {
        if self.file.is_some() {
            if len > self.planned {
                self.planned = len + SMALL;
                if Maker::room(SMALL).is_none() {
                    self.back(0);
                }
            }
        } else if len > self.counted.max(self.planned).max(SMALL) {
            self.planned = len + SMALL.max(len / 4);
            HELD.fetch_add(self.planned - self.counted, Relaxed);
            self.counted = self.planned;
            if HELD.load(Relaxed) > MOST && let Some(f) = Maker::room(self.planned) {
                let d = std::mem::take(&mut self.memory);
                self.file = Some(f);
                if self.write(&d) {
                    HELD.fetch_sub(std::mem::take(&mut self.counted), Relaxed);
                } else {
                    (self.file, self.memory, self.written) = (None, d, 0);
                }
            }
            if self.file.is_none() {
                self.memory.reserve_exact(self.planned - self.memory.len());
            }
        }
    }
    fn write(&mut self, d: &[f32]) -> bool {
        let bytes = unsafe { std::slice::from_raw_parts(d.as_ptr().cast::<u8>(), d.len() * 4) };
        let good = self.file.as_mut().is_some_and(|f| f.write_all(bytes).is_ok());
        self.written += if good { d.len() } else { 0 };
        good
    }
    /// From the disk to memory, with room for so many more.
    fn back(&mut self, more: usize) {
        let mut f = self.file.take().unwrap();
        self.memory.reserve(self.written + more);
        if let Err(e) = crate::past::load(&mut f, self.written, &mut self.memory) {
            // Ends the job with a message, and the sound stays as it was.
            panic!("the disk gives nothing back: {e}");
        }
        self.written = 0;
        self.counted = self.memory.len() + more;
        HELD.fetch_add(self.counted, Relaxed);
    }
    fn flush(&mut self, d: &[f32]) {
        self.peaks.extend(d.chunks(BLOCK).map(low_high));
        self.longer(self.memory.len() + self.written + d.len());
        if self.file.is_some() {
            if self.write(d) {
                return;
            }
            // The disk does not take it: then all of it goes back to memory.
            self.back(d.len());
        }
        self.memory.extend_from_slice(d);
    }
    pub fn add(&mut self, mut d: &[f32]) {
        while !d.is_empty() {
            if self.buf.is_empty() && d.len() >= PART {
                let k = d.len() / PART * PART;
                d[..k].chunks(PART).for_each(|p| self.flush(p));
                d = &d[k..];
                continue;
            }
            let k = d.len().min(PART - self.buf.len());
            self.buf.extend_from_slice(&d[..k]);
            d = &d[k..];
            if self.buf.len() == PART {
                let b = std::mem::take(&mut self.buf);
                self.flush(&b);
                self.buf = b;
                self.buf.clear();
            }
        }
    }
    pub fn add_each(&mut self, d: impl Iterator<Item = f32>) {
        for v in d {
            self.buf.push(v);
            if self.buf.len() == PART {
                let b = std::mem::take(&mut self.buf);
                self.flush(&b);
                self.buf = b;
                self.buf.clear();
            }
        }
    }
    pub fn len(&self) -> usize {
        self.buf.len() + self.memory.len() + self.written
    }
    pub fn silence(&mut self, mut n: usize) {
        let none = vec![0.0; n.min(PART)];
        while n > 0 {
            let k = n.min(PART);
            self.add(&none[..k]);
            n -= k;
        }
    }
    pub fn done(mut self) -> Channel {
        let b = std::mem::take(&mut self.buf);
        self.flush(&b);
        let peaks = Arc::new(std::mem::take(&mut self.peaks));
        if let Some(f) = self.file.take() {
            if self.written == 0 {
                return Channel::ready(Arc::new(Samples(Place::Memory(vec![], 0))), peaks);
            }
            match unsafe { Mmap::map(&f) } {
                Ok(m) => return Channel::ready(Arc::new(Samples(Place::Disk(m, f))), peaks),
                Err(_) => {
                    let mut f = f;
                    self.memory.reserve_exact(self.written);
                    if let Err(e) = crate::past::load(&mut f, self.written, &mut self.memory) {
                        panic!("the disk gives nothing back: {e}");
                    }
                    self.counted = self.memory.len();
                    HELD.fetch_add(self.counted, Relaxed);
                }
            }
        }
        let n = std::mem::take(&mut self.counted);
        // Room taken in advance while the length was not known.
        if self.memory.capacity() > self.memory.len() + self.memory.len() / 4 {
            self.memory.shrink_to_fit();
        }
        Channel::ready(Arc::new(Samples(Place::Memory(std::mem::take(&mut self.memory), n))), peaks)
    }
    /// From samples that are in memory already.
    pub fn of(v: Vec<f32>) -> Channel {
        let mut m = Maker::place(v.len());
        if m.file.is_some() {
            m.add(&v);
        } else {
            m.peaks = v.chunks(BLOCK).map(low_high).collect();
            m.memory = v;
        }
        m.done()
    }
}
impl Drop for Maker {
    fn drop(&mut self) {
        HELD.fetch_sub(self.counted, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pieces_make_the_same_channel() {
        let v: Vec<f32> = (0..PART * 3 + 777).map(|i| (i as f32 * 0.01).sin()).collect();
        let whole = Maker::of(v.clone());
        let mut m = Maker::new(v.len());
        // As if the disk had been chosen.
        m.file = Some(crate::past::passing(&std::env::temp_dir().join(format!("sonus-big-{}", std::process::id()))).unwrap());
        let mut d = &v[..];
        for k in [1, 255, 256, 70_000, PART, 5, usize::MAX] {
            let k = k.min(d.len());
            if k % 2 == 0 { m.add(&d[..k]) } else { m.add_each(d[..k].iter().copied()) }
            d = &d[k..];
        }
        assert_eq!(m.len(), v.len());
        let c = m.done();
        assert!(c.data.on_disk() && *c.data == v && *whole.data == v);
        c.data.fetch(0..usize::MAX);
        for r in [0..v.len(), 300..PART * 2 + 9, 5..900] {
            assert_eq!(c.range(r.clone()), whole.range(r));
        }
        drop(c);
        let d = std::env::temp_dir().join(format!("sonus-big-{}", std::process::id()));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0, "nothing stays behind");
        let _ = std::fs::remove_dir(d);
    }

    /// Nobody said how long it would be: it still goes to the disk in time.
    #[test]
    fn longer_than_expected() {
        let n = MOST + SMALL;
        let v = |i: usize| (i % 1000) as f32;
        // On a disk that is nearly full it has to stay in memory.
        let room = Maker::room(n).is_some();
        let mut m = Maker::new(0);
        m.add_each((0..n).map(v));
        assert_eq!(m.file.is_some(), room);
        assert!(!room || m.memory.capacity() == 0 && m.counted == 0);
        let c = m.done();
        assert!(c.data.len() == n && c.data.on_disk() == room && c.data.iter().enumerate().step_by(101).all(|(i, s)| *s == v(i)));
    }

    /// A recording of 90 minutes through cutting, undoing and effects, with the time for each. Needs 15 GB of disk beside the
    /// test program: cargo test ninety_minutes -- --ignored --nocapture
    #[test]
    #[ignore]
    fn ninety_minutes() {
        use crate::past::Step;
        let n = 48000 * 5400;
        let mut t = std::time::Instant::now();
        let mut told = |what: &str, s: &crate::sound::Sound| { println!("{what}: {:.1} s, on the disk: {}, counted in memory: {} MB", t.elapsed().as_secs_f32(), s.ch[0].data.on_disk(), HELD.load(Relaxed) * 4 / 1_000_000); t = std::time::Instant::now() };
        let v = |i: usize, c: usize| ((i % 48_000) as f32 * 0.01 + c as f32).sin() * 0.3 * (1.0 + (i / 48_000) as f32 / 20_000.0);
        let ch = (0..2).map(|c| { let mut m = Maker::new(n); m.add_each((0..n).map(|i| v(i, c))); m.done() }).collect();
        let a = crate::sound::Sound { ch, ..crate::sound::Sound::new(48000, vec![]) };
        told("made", &a);
        let b = a.without(n / 2..n / 2 + 1000);
        told("cut", &b);
        let back = Step::new("x", 0..0, &a, &b);
        told("step", &b);
        let c = back.apply(&b).unwrap();
        told("undone", &c);
        assert!((0..n).step_by(997).all(|i| c.ch[1].data[i] == v(i, 1)) && c.len() == n);
        drop((c, back, b));
        for (k, knobs) in [(crate::effects::Kind::Volume, &[3.0][..]), (crate::effects::Kind::Limiter, &[-1.0, 60.0]), (crate::effects::Kind::Hum, &[50.0, 6.0, 36.0])] {
            let (d, ..) = crate::fx::apply(&a, 0..n, k, knobs, &Default::default()).unwrap();
            told(&format!("{k:?}"), &d);
            let s = Step::new("x", 0..0, &a, &d);
            told("step", &d);
            drop(s);
        }
    }
}
