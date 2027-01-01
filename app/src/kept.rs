//! A safety copy of a recording, written to disk while it runs. It goes away when the recording is saved or thrown away on
//! purpose; if the program or the computer fails, the next start finds it and offers it.

use crate::record::Tap;
use crate::sound::Sound;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HEAD: u64 = 44;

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
        let mut ch = vec![Vec::with_capacity(len as usize); n];
        let mut b = vec![0; 4 * n * 16384];
        let mut left = len as usize * 4 * n;
        while left > 0 {
            let k = left.min(b.len());
            self.file.read_exact(&mut b[..k]).map_err(crate::files::plain)?;
            for f in b[..k].chunks_exact(4 * n) {
                ch.iter_mut().zip(f.chunks_exact(4)).for_each(|(c, v)| {
                    let v = f32::from_le_bytes(v.try_into().unwrap());
                    c.push(if v.is_finite() { v } else { 0.0 });
                });
            }
            left -= k;
        }
        Ok(Sound::new(rate, ch))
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
    thread: std::thread::JoinHandle<Vec<Option<Kept>>>,
}

impl Keeper {
    /// Name, rate and channels of each source.
    pub fn start(folder: PathBuf, list: Vec<(String, u32, usize, Arc<Tap>)>) -> Keeper {
        let (stop, problem) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let (s, p) = (stop.clone(), problem.clone());
        let thread = std::thread::spawn(move || {
            let bad = |e: std::io::Error| *p.lock().unwrap() = Some(format!("No safety copy on the disk: {} The recording itself goes on.", crate::files::plain(e)));
            let mut to: Vec<Option<Kept>> = list.iter().enumerate().map(|(i, l)| Kept::create(&folder, &l.0, i, l.1, l.2).map_err(bad).ok()).collect();
            let mut done = vec![0usize; list.len()];
            let mut turn = 0;
            loop {
                let last = s.load(Relaxed);
                for ((k, l), done) in to.iter_mut().zip(&list).zip(&mut done) {
                    let Some(f) = k else { continue };
                    let new = l.3.since(*done);
                    if new.is_empty() {
                        continue;
                    }
                    *done += new.len() / l.2;
                    let r = (|| {
                        f.file.seek(SeekFrom::End(0))?;
                        f.file.write_all(&new.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())?;
                        f.file.seek(SeekFrom::Start(0))?;
                        f.file.write_all(&head(l.1, l.2, (*done * l.2 * 4) as u64))?;
                        // Now and then all the way to the disk, in case the power fails.
                        if turn % 5 == 4 { f.file.sync_data() } else { Ok(()) }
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
        Keeper { stop, problem, thread }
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
        tap.open(1000, 2);
        let k = Keeper::start(d.clone(), vec![("Mic: \"A/B\"".into(), 1000, 2, tap.clone())]);
        let data: Vec<f32> = (0..3000).map(|i| i as f32 / 3000.0).collect();
        tap.push(&data[..1000], 2);
        std::thread::sleep(Duration::from_millis(1200));
        // Already on the disk, but in use: nobody else may take it.
        let f = std::fs::read_dir(&d).unwrap().next().unwrap().unwrap();
        assert_eq!(std::fs::metadata(f.path()).unwrap().len(), HEAD + 4000);
        assert!(left_over(&d).is_empty());
        tap.push(&data[1000..], 2);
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
        // A folder that cannot be made: told, and nothing else happens.
        let k = Keeper::start(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml").join("x"), vec![("a".into(), 1000, 1, tap)]);
        assert!(k.finish()[0].is_none());
    }
}
