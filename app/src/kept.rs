//! A safety copy of a recording, written to disk while it runs. It goes away when the recording is saved or thrown away on
//! purpose; if the program or the computer fails, the next start finds it and offers it.
//! Of a long recording the older part lies only here: the memory holds no more than `MOST` samples.

use crate::record::Tap;
use crate::big::Maker;
use crate::sound::Sound;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HEAD: u64 = 44;
/// So many samples of all sources together stay in memory: 600 MB, 26 minutes of one stereo source.
const MOST: usize = 150_000_000;

/// The sound could not be fetched back.
pub fn lost(why: &str) -> String {
    format!("The beginning of the recording could not be read back from the disk: {why} What is there stays in the folder SonusMedicusData/recordings and is offered at the next start.")
}

/// One file. It stays locked while this program uses it, so another window of the program leaves it alone.
pub struct Kept { file: File, path: PathBuf, pub name: String }

/// Beside the program, like everything else it stores.
pub fn folder() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("recordings"))
}

fn head(rate: u32, n: usize, bytes: u64) -> Vec<u8> {
    // Longer than a WAV file can say: our own reading goes by the real length.
    let size = bytes.min(u32::MAX as u64 - 36) as u32;
    let mut b = b"RIFF".to_vec();
    b.extend((36 + size).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x03\0");
    b.extend((n as u16).to_le_bytes());
    b.extend(rate.to_le_bytes());
    b.extend((rate * n as u32 * 4).to_le_bytes());
    b.extend((n as u16 * 4).to_le_bytes());
    b.extend(b"\x20\0data");
    b.extend(size.to_le_bytes());
    b
}

impl Kept {
    fn create(folder: &Path, name: &str, i: usize, rate: u32, n: usize) -> std::io::Result<Kept> {
        std::fs::create_dir_all(folder)?;
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let plain: String = name.chars().map(|c| if c.is_alphanumeric() || " -()".contains(c) { c } else { '_' }).take(60).collect();
        let path = folder.join(format!("{time}-{i} {}.wav", plain.trim()));
        let mut file = File::options().read(true).write(true).create_new(true).open(&path)?;
        file.try_lock().map_err(std::io::Error::from)?;
        file.write_all(&head(rate, n, 0))?;
        Ok(Kept { file, path, name: plain })
    }
    /// Several songs can come from one copy: it goes when the last of them is saved or closed.
    pub fn delete_last(k: Arc<Kept>) {
        if let Some(k) = Arc::into_inner(k) {
            k.delete();
        }
    }
    /// The recording is safe elsewhere, or not wanted.
    pub fn delete(self) {
        let Kept { file, path, .. } = self;
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    fn kind(&mut self) -> Option<(u32, usize, u64)> {
        let mut h = [0; HEAD as usize];
        self.file.seek(SeekFrom::Start(0)).ok()?;
        self.file.read_exact(&mut h).ok()?;
        let n = u16::from_le_bytes([h[22], h[23]]) as usize;
        let rate = u32::from_le_bytes(h[24..28].try_into().ok()?);
        let bytes = self.file.metadata().ok()?.len() - HEAD;
        (h.starts_with(b"RIFF") && h[20] == 3 && (1..=8).contains(&n) && rate > 0).then_some((rate, n, bytes / (4 * n as u64)))
    }
    pub fn seconds(&mut self) -> f64 {
        self.kind().map_or(0.0, |(rate, _, len)| len as f64 / rate as f64)
    }
    pub fn read(&mut self) -> Result<Sound, String> {
        let (rate, n, len) = self.kind().ok_or("This recording is damaged.")?;
        let mut ch: Vec<Maker> = (0..n).map(|_| Maker::new(len as usize)).collect();
        self.load(len as usize, rate, n, |p| ch.iter_mut().zip(p).for_each(|(c, p)| c.add(p)))?;
        Ok(Sound { ch: ch.into_iter().map(Maker::done).collect(), ..Sound::new(rate, vec![]) })
    }
    /// The first frames, in pieces, channel by channel.
    pub fn load(&mut self, frames: usize, rate: u32, n: usize, mut to: impl FnMut(&[Vec<f32>])) -> Result<(), String> {
        if self.kind().is_none_or(|k| (k.0, k.1) != (rate, n) || k.2 < frames as u64) {
            return Err("The safety copy is damaged.".into());
        }
        self.file.seek(SeekFrom::Start(HEAD)).map_err(crate::files::plain)?;
        let mut b = vec![0; 4 * n * 65536];
        let mut ch = vec![Vec::with_capacity(65536); n];
        let mut left = frames * 4 * n;
        while left > 0 {
            let k = left.min(b.len());
            self.file.read_exact(&mut b[..k]).map_err(crate::files::plain)?;
            ch.iter_mut().for_each(Vec::clear);
            for f in b[..k].chunks_exact(4 * n) {
                ch.iter_mut().zip(f.chunks_exact(4)).for_each(|(c, v)| {
                    let v = f32::from_le_bytes(v.try_into().unwrap());
                    c.push(if v.is_finite() { v } else { 0.0 });
                });
            }
            to(&ch);
            left -= k;
        }
        Ok(())
    }
}

/// Recordings a former run could not finish. Files another window is writing now are locked and left out.
pub fn left_over(folder: &Path) -> Vec<Kept> {
    let mut l: Vec<Kept> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| {
        let path = e.path();
        let stem = path.file_stem()?.to_str()?;
        // Only names this program gives.
        let (time, name) = stem.split_once(' ')?;
        if path.extension()? != "wav" || !time.chars().all(|c| c.is_ascii_digit() || c == '-') {
            return None;
        }
        let name = name.to_string();
        let file = File::options().read(true).write(true).open(&path).ok()?;
        file.try_lock().ok()?;
        Some(Kept { file, path, name })
    }).collect();
    l.sort_by(|a, b| a.path.cmp(&b.path));
    l
}

/// Writes what the sources bring, once a second, in a thread of its own.
pub struct Keeper {
    stop: Arc<AtomicBool>,
    pub problem: Arc<Mutex<Option<String>>>,
    /// Seconds the disk can still hold; the largest number: not known.
    pub left: Arc<AtomicU64>,
    thread: std::thread::JoinHandle<Vec<Option<Kept>>>,
}

impl Keeper {
    /// Name, rate and channels of each source.
    pub fn start(folder: PathBuf, list: Vec<(String, u32, usize, Arc<Tap>)>) -> Keeper {
        Keeper::start_with(folder, list, MOST)
    }
    pub fn start_with(folder: PathBuf, list: Vec<(String, u32, usize, Arc<Tap>)>, most: usize) -> Keeper {
        let left = Arc::new(AtomicU64::new(u64::MAX));
        let room = left.clone();
        let (stop, problem) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let (s, p) = (stop.clone(), problem.clone());
        let thread = std::thread::spawn(move || {
            let bad = |e: std::io::Error| *p.lock().unwrap() = Some(format!("No safety copy on the disk: {} The recording itself goes on.", crate::files::plain(e)));
            let mut to: Vec<Option<Kept>> = list.iter().enumerate().map(|(i, l)| Kept::create(&folder, &l.0, i, l.1, l.2).map_err(bad).ok()).collect();
            let mut done = vec![0usize; list.len()];
            let mut turn = 0;
            let second: u64 = list.iter().map(|l| l.1 as u64 * l.2 as u64 * 4).sum();
            loop {
                let last = s.load(Relaxed);
                if turn % 5 == 0 && let Some(free) = crate::system::free(&folder) {
                    room.store(free / second.max(1), Relaxed);
                }
                for ((k, l), done) in to.iter_mut().zip(&list).zip(&mut done) {
                    let Some(f) = k else { continue };
                    if *done == usize::MAX {
                        continue;
                    }
                    if last { l.3.settle() } else { l.3.rest() }
                    let new = l.3.since(*done);
                    *done += new.len() / l.2;
                    let r = (|| {
                        if !new.is_empty() {
                            f.file.seek(SeekFrom::End(0))?;
                            f.file.write_all(&new.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
                            f.file.seek(SeekFrom::Start(0))?;
                            f.file.write_all(&head(l.1, l.2, (*done * l.2 * 4) as u64))?;
                        }
                        // Now and then all the way to the disk, in case the power fails.
                        if turn % 5 == 4 {
                            f.file.sync_data()?;
                            // Only now may the memory forget it.
                            l.3.release(*done, most / list.len());
                        }
                        Ok(())
                    })();
                    if let Err(e) = r {
                        bad(e);
                        // What was written so far stays.
                        *done = usize::MAX;
                    }
                }
                if last {
                    return to;
                }
                turn += 1;
                std::thread::park_timeout(Duration::from_secs(1));
            }
        });
        Keeper { stop, problem, left, thread }
    }
    /// The last pieces are written; then the files, one for each source.
    pub fn finish(self) -> Vec<Option<Kept>> {
        self.stop.store(true, Relaxed);
        self.thread.thread().unpark();
        self.thread.join().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_recording_survives() {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("sound-tests").join(format!("kept-{}", std::process::id()));
        let tap = Arc::new(Tap::default());
        let begin = std::time::Instant::now();
        tap.open(1000, 2);
        let k = Keeper::start(d.clone(), vec![("Mic: \"A/B\"".into(), 1000, 2, tap.clone())]);
        let data: Vec<f32> = (0..3000).map(|i| i as f32 / 3000.0).collect();
        tap.push(&data[..1000], 2);
        std::thread::sleep(Duration::from_millis(1200));
        // Already on the disk, but in use: nobody else may take it.
        let f = std::fs::read_dir(&d).unwrap().next().unwrap().unwrap();
        assert_eq!(std::fs::metadata(f.path()).unwrap().len(), HEAD + 4000);
        assert!(left_over(&d).is_empty());
        // When it came is told, not measured: a busy computer must not change the result.
        tap.push_at(&data[1000..], 2, begin + Duration::from_millis(1500));
        // The program ends without saving: the file stays.
        assert!(k.problem.lock().unwrap().is_none());
        drop(k.finish());
        let mut l = left_over(&d);
        assert_eq!((l.len(), l[0].seconds()), (1, 1.5));
        assert_eq!(l[0].name, "Mic_ _A_B_");
        let s = l[0].read().unwrap();
        assert!((0..1500).all(|i| s.ch[0].data[i] == data[i * 2] && s.ch[1].data[i] == data[i * 2 + 1]));
        // Other programs can read it, too.
        drop(l);
        let (o, note) = crate::files::open(&std::fs::read_dir(&d).unwrap().next().unwrap().unwrap().path(), &Default::default()).unwrap();
        assert_eq!((o.len(), note), (1500, None));
        left_over(&d).into_iter().for_each(Kept::delete);
        assert!(left_over(&d).is_empty() && std::fs::read_dir(&d).unwrap().next().is_none());
        std::fs::remove_dir(&d).unwrap();
        // Much longer than the memory may hold: the beginning leaves it, and after Stop everything is there again.
        let tap = Arc::new(Tap::default());
        let begin = std::time::Instant::now();
        tap.open(44100, 2);
        let k = Keeper::start_with(d.clone(), vec![("long".into(), 44100, 2, tap.clone())], 300_000);
        let data: Vec<f32> = (0..1_400_000u64).map(|i| (i * 7919 % 100_003) as f32 / 100_003.0).collect();
        for (i, p) in data.chunks(8820).enumerate() {
            // By a calculated clock: a busy computer must not look like a silent device.
            tap.push_at(p, 2, begin + Duration::from_millis(100 * (i as u64 + 1)));
            if i > 30 { std::thread::sleep(Duration::from_millis(48)) }
        }
        // On a busy computer the writer is a little late.
        for _ in 0..100 { if tap.held() >= 1_000_000 { std::thread::sleep(Duration::from_millis(50)) } }
        assert!(tap.held() < 1_000_000, "{}", tap.held());
        assert!(k.left.load(Relaxed) < u64::MAX);
        let mut copy = k.finish().remove(0).unwrap();
        let (t, rising) = tap.taken();
        assert_eq!(rising, 700_000);
        let s = t.track(Some(&mut copy)).unwrap().sound;
        assert!(s.len() == 700_000 && (0..700_000).all(|i| s.ch[0].data[i] == data[i * 2] && s.ch[1].data[i] == data[i * 2 + 1]));
        copy.delete();
        std::fs::remove_dir(&d).unwrap();
        // A folder that cannot be made: told, and nothing else happens.
        let k = Keeper::start(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml").join("x"), vec![("a".into(), 1000, 1, tap)]);
        assert!(k.finish()[0].is_none());
    }
    /// More than 4 GB, in the folder named by SE_BIG (needs 5 GB there and in memory): cargo test more_than_4_gb -- --ignored
    #[test]
    #[ignore]
    fn more_than_4_gb() {
        let d = PathBuf::from(std::env::var_os("SE_BIG").unwrap()).join("kept-big");
        let tap = Arc::new(Tap::default());
        tap.open(192_000, 2);
        let k = Keeper::start(d.clone(), vec![("big".into(), 192_000, 2, tap.clone())]);
        let frames = 560_000_000usize;
        let v = |i: usize| (i % 16_777_213) as f32;
        let (mut at, mut most) = (0, 0);
        let mut b = vec![0.0; 2 << 20];
        while at < frames {
            let n = (1 << 20).min(frames - at);
            b.chunks_exact_mut(2).take(n).enumerate().for_each(|(i, f)| { f[0] = v(at + i); f[1] = -f[0]; });
            tap.push(&b[..n * 2], 2);
            at += n;
            most = most.max(tap.held());
            std::thread::sleep(Duration::from_millis(40));
        }
        // Released only every fifth second, here a hundred times faster than real sound.
        std::thread::sleep(Duration::from_secs(6));
        eprintln!("at most {} MB in memory, {} MB at the end", most * 4 / 1_000_000, tap.held() * 4 / 1_000_000);
        assert!(tap.held() <= MOST);
        let mut copy = k.finish().remove(0).unwrap();
        let t = std::time::Instant::now();
        let s = tap.taken().0.track(Some(&mut copy)).unwrap().sound;
        eprintln!("put together in {:.1} s", t.elapsed().as_secs_f32());
        assert!(s.len() == frames && (0..frames).all(|i| s.ch[0].data[i] == v(i) && s.ch[1].data[i] == -v(i)));
        copy.delete();
        std::fs::remove_dir(&d).unwrap();
    }
}
