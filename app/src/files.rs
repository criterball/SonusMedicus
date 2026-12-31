//! Opening and saving sound files, in the background, with progress.

use crate::sound::Sound;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;

pub const READS: [&str; 16] = ["mp3", "wav", "m4a", "aac", "flac", "ogg", "oga", "aiff", "aif", "mp4", "mp2", "caf", "mka", "mkv", "webm", "m4b"];

#[derive(Default)]
pub struct Progress {
    /// 0 to 1000; more: cannot be told.
    pub done: AtomicU32,
    pub cancel: AtomicBool,
}

pub enum Done {
    /// Files with their sounds, and what the user should know about them.
    Opened(Vec<(PathBuf, Sound)>, Vec<String>),
    Saved(PathBuf),
    /// New sounds from a recording.
    Recorded(Vec<(String, Sound)>),
    /// The file window was closed without a choice.
    Nothing,
}

pub struct Job {
    pub what: String,
    pub progress: Arc<Progress>,
    pub result: mpsc::Receiver<Result<Done, String>>,
}

impl Job {
    pub fn start(what: String, ctx: eframe::egui::Context, f: impl FnOnce(&Progress) -> Result<Done, String> + Send + 'static) -> Job {
        let progress = Arc::new(Progress::default());
        let (tx, result) = mpsc::channel();
        let p = progress.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&p))).unwrap_or_else(|_| Err("This file could not be handled: something unexpected is in it.".into()));
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        Job { what, progress, result }
    }
}

/// Waits for the answer of a file window.
pub fn wait<F: Future>(f: F) -> F::Output {
    struct W(std::thread::Thread);
    impl std::task::Wake for W {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Arc::new(W(std::thread::current())).into();
    let mut f = std::pin::pin!(f);
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut std::task::Context::from_waker(&waker)) {
            return v;
        }
        std::thread::park();
    }
}

/// Tells how far the file has been read.
struct Counted {
    file: File,
    len: u64,
    progress: Arc<AtomicU32>,
}
impl Read for Counted {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(b)?;
        let at = self.file.stream_position()?;
        self.progress.store((at * 1000 / self.len.max(1)) as u32, Relaxed);
        Ok(n)
    }
}
impl Seek for Counted {
    fn seek(&mut self, p: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(p)
    }
}
impl MediaSource for Counted {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

fn plain(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "The file is not there any more.".into(),
        std::io::ErrorKind::PermissionDenied => "Windows or another program does not allow this. Is the file open somewhere else, or the folder protected?".into(),
        std::io::ErrorKind::StorageFull => "The disk is full.".into(),
        _ => format!("The disk reported a problem: {e}"),
    }
}

pub fn open(path: &Path, p: &Progress) -> Result<(Sound, Option<String>), String> {
    const UNKNOWN: &str = "This does not look like a sound file that can be opened here.";
    let file = File::open(path).map_err(plain)?;
    let len = file.metadata().map_err(plain)?.len();
    let read = Arc::new(AtomicU32::new(0));
    let stream = MediaSourceStream::new(Box::new(Counted { file, len, progress: read.clone() }), Default::default());
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let mut format = symphonia::default::get_probe().probe(&hint, stream, FormatOptions::default(), MetadataOptions::default()).map_err(|_| UNKNOWN)?;
    let track = format.default_track(TrackType::Audio).ok_or("There is no sound in this file.")?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|c| c.audio()).ok_or(UNKNOWN)?;
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(|_| "This kind of sound is not known here yet.")?;
    let (mut ch, mut rate, mut damaged, mut early) = (Vec::<Vec<f32>>::new(), 0u32, 0usize, false);
    let mut piece: Vec<Vec<f32>> = vec![];
    loop {
        if p.cancel.load(Relaxed) {
            return Err(String::new());
        }
        p.done.store(read.load(Relaxed).min(999), Relaxed);
        let packet = match format.next_packet() {
            Ok(Some(x)) => x,
            Ok(None) => break,
            Err(Error::ResetRequired) => { early = true; break }
            Err(_) => { early = true; break }
        };
        if packet.track_id != id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(b) => {
                if b.frames() == 0 {
                    continue;
                }
                if rate == 0 {
                    rate = b.spec().rate();
                    ch = vec![vec![]; b.num_planes()];
                } else if rate != b.spec().rate() || ch.len() != b.num_planes() {
                    early = true;
                    break;
                }
                b.copy_to_vecs_planar(&mut piece);
                for (to, from) in ch.iter_mut().zip(&piece) {
                    to.extend(from.iter().map(|v| if v.is_finite() { *v } else { 0.0 }));
                }
            }
            Err(Error::DecodeError(_) | Error::IoError(_)) => damaged += 1,
            Err(_) => { early = true; break }
        }
    }
    if rate == 0 || ch.is_empty() {
        return Err("No sound could be read from this file. It may be damaged.".into());
    }
    let note = if early { Some("Only the first part of this file could be read; the rest is damaged or of another kind.".to_string()) }
        else if damaged > 0 { Some(format!("{damaged} damaged pieces were left out.")) } else { None };
    Ok((Sound::new(rate, ch), note))
}

/// Opens several files, one after the other. One that cannot be opened does not stop the rest.
pub fn open_all(files: Vec<PathBuf>, p: &Progress) -> Result<Done, String> {
    let (mut good, mut notes) = (vec![], vec![]);
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match open(&f, p) {
            Ok((s, note)) => {
                good.push((f, s));
                notes.extend(note.map(|n| format!("{name}: {n}")));
            }
            Err(e) if e.is_empty() => return Err(e),
            Err(e) => notes.push(format!("{name}: {e}")),
        }
    }
    Ok(Done::Opened(good, notes))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format { Mp3, Wav, Flac, Aiff }

fn whole(v: f32) -> i32 {
    // The exact opposite of reading: a 16-bit or 24-bit file that was not changed comes out the same, bit for bit.
    (v as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32
}

/// The rate as the 80-bit number AIFF wants.
fn extended(rate: u32) -> [u8; 10] {
    let shift = rate.leading_zeros();
    let mut b = [0; 10];
    b[..2].copy_from_slice(&((16383 + 31 - shift) as u16).to_be_bytes());
    b[2..6].copy_from_slice(&(rate << shift).to_be_bytes());
    b
}

fn write(s: &Sound, f: Format, w: &mut (impl Write + Seek), p: &Progress) -> Result<(), String> {
    let (n, len) = (s.ch.len(), s.len());
    let step = |at: usize| {
        p.done.store((at as u64 * 1000 / len.max(1) as u64) as u32, Relaxed);
        if p.cancel.load(Relaxed) { Err(String::new()) } else { Ok(()) }
    };
    match f {
        Format::Wav | Format::Aiff => {
            let size = (len * n * 3) as u64;
            if size > u32::MAX as u64 - 100 {
                return Err("This sound is too long for this kind of file (4 GB at most). FLAC can hold it.".into());
            }
            let size = size as u32;
            let mut head = vec![];
            if f == Format::Wav {
                head.extend(b"RIFF");
                head.extend((36 + size + size % 2).to_le_bytes());
                head.extend(b"WAVEfmt ");
                head.extend(16u32.to_le_bytes());
                head.extend(1u16.to_le_bytes());
                head.extend((n as u16).to_le_bytes());
                head.extend(s.rate.to_le_bytes());
                head.extend((s.rate * n as u32 * 3).to_le_bytes());
                head.extend((n as u16 * 3).to_le_bytes());
                head.extend(24u16.to_le_bytes());
                head.extend(b"data");
                head.extend(size.to_le_bytes());
            } else {
                head.extend(b"FORM");
                head.extend((46 + size + size % 2).to_be_bytes());
                head.extend(b"AIFFCOMM");
                head.extend(18u32.to_be_bytes());
                head.extend((n as u16).to_be_bytes());
                head.extend((len as u32).to_be_bytes());
                head.extend(24u16.to_be_bytes());
                head.extend(extended(s.rate));
                head.extend(b"SSND");
                head.extend((size + 8).to_be_bytes());
                head.extend([0; 8]);
            }
            w.write_all(&head).map_err(plain)?;
            let mut b = vec![];
            for from in (0..len).step_by(65536) {
                step(from)?;
                b.clear();
                for i in from..(from + 65536).min(len) {
                    for c in &s.ch {
                        let v = whole(c.data[i]);
                        if f == Format::Wav { b.extend(&v.to_le_bytes()[..3]) } else { b.extend(&v.to_be_bytes()[1..]) }
                    }
                }
                w.write_all(&b).map_err(plain)?;
            }
            if size % 2 == 1 {
                w.write_all(&[0]).map_err(plain)?;
            }
        }
        Format::Flac => {
            crate::flac::write(w, n, len, s.rate, |c, i| whole(s.ch[c].data[i]), step)?;
        }
        Format::Mp3 => {
            use mp3lame_encoder::{Bitrate, Builder, DualPcm, FlushNoGap, MonoPcm, Quality};
            if n > 2 {
                return Err("MP3 can hold two channels at most. Choose WAV or FLAC.".into());
            }
            let e = |x: mp3lame_encoder::BuildError| format!("MP3 could not be set up: {x}");
            let mut b = Builder::new().ok_or("MP3 could not be set up.")?;
            b.set_num_channels(n as u8).map_err(e)?;
            b.set_sample_rate(s.rate).map_err(e)?;
            b.set_brate(if n == 1 { Bitrate::Kbps128 } else { Bitrate::Kbps256 }).map_err(e)?;
            b.set_quality(Quality::NearBest).map_err(e)?;
            let mut lame = b.build().map_err(e)?;
            let mut out: Vec<u8> = vec![];
            for from in (0..len).step_by(44100) {
                step(from)?;
                let r = from..(from + 44100).min(len);
                out.clear();
                out.reserve(mp3lame_encoder::max_required_buffer_size(r.len()));
                let l: Vec<f32> = s.ch[0].data[r.clone()].iter().map(|v| v.clamp(-1.0, 1.0)).collect();
                if n == 1 { lame.encode_to_vec(MonoPcm(&l[..]), &mut out) } else {
                    let right: Vec<f32> = s.ch[1].data[r].iter().map(|v| v.clamp(-1.0, 1.0)).collect();
                    lame.encode_to_vec(DualPcm { left: &l[..], right: &right[..] }, &mut out)
                }.map_err(|e| format!("MP3 could not be made: {e}"))?;
                w.write_all(&out).map_err(plain)?;
            }
            out.clear();
            out.reserve(7200);
            lame.flush_to_vec::<FlushNoGap>(&mut out).map_err(|e| format!("MP3 could not be made: {e}"))?;
            w.write_all(&out).map_err(plain)?;
        }
    }
    Ok(())
}

/// Writes a new file beside the target first, so that a failure never harms a file that is already there.
pub fn save(s: &Sound, f: Format, path: &Path, p: &Progress) -> Result<(), String> {
    if s.len() == 0 {
        return Err("There is nothing to save: the sound is empty.".into());
    }
    let mut name = path.file_name().ok_or("No file name.")?.to_os_string();
    name.push(".part");
    let part = path.with_file_name(name);
    // Never touches a file of this name that is already there.
    let mut w = BufWriter::new(File::options().write(true).create_new(true).open(&part).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("A left-over file is in the way: {}. Move it away, or choose another name.", part.display()),
        _ => plain(e),
    })?);
    let r = write(s, f, &mut w, p)
        .and_then(|()| w.into_inner().map_err(|e| plain(e.into_error())))
        .and_then(|file| file.sync_all().map_err(plain))
        .and_then(|()| std::fs::rename(&part, path).map_err(plain));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(n: &str) -> PathBuf {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("sound-tests").join(n);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    /// Loudest difference after moving `b` by the delay that fits best.
    fn differ(a: &[f32], b: &[f32], shift: usize) -> f32 {
        a.iter().zip(&b[shift..]).skip(2000).take(20000).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn lossless_files_come_back_the_same() {
        let d = folder("lossless");
        for rate in [44100, 48000, 96000] {
            for n in [1, 2] {
                let mut s = crate::sound::demo(1.0);
                s.rate = rate;
                s.ch.truncate(n);
                for (f, e) in [(Format::Wav, "wav"), (Format::Aiff, "aiff"), (Format::Flac, "flac")] {
                    let p = d.join(format!("{rate}-{n}.{e}"));
                    save(&s, f, &p, &Progress::default()).unwrap();
                    let (r, note) = open(&p, &Progress::default()).unwrap();
                    assert_eq!((r.rate, r.ch.len(), r.len(), note), (rate, n, s.len(), None), "{e}");
                    for c in 0..n {
                        let worst = s.ch[c].data.iter().zip(r.ch[c].data.iter()).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                        assert!(worst < 1.3e-7, "{e}: {worst}");
                    }
                }
            }
        }
    }
    #[test]
    fn flac_holds_every_kind_of_sound() {
        let d = folder("flac");
        let mut r = 1u32;
        let mut noise = |k: f32| (0..10_000).map(|_| { r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (r >> 8) as f32 / 8_388_608.0 - 1.0 }).map(|v| v * k).collect::<Vec<f32>>();
        let (loud, soft) = (noise(1.0), noise(0.001));
        let sixteen: Vec<f32> = loud.iter().map(|v| (v * 3000.0).round() / 32768.0).collect();
        let square: Vec<f32> = (0..10_000).map(|i| if i / 50 % 2 == 0 { 1.0 } else { -1.0 }).collect();
        let list = [("silence", vec![vec![0.0; 10_000]; 2]), ("one", vec![vec![0.5]]), ("few", vec![loud[..20].to_vec(); 2]), ("loud", vec![loud.clone(), square.clone()]), ("opposite", vec![square.clone(), square.iter().map(|v| -v).collect()]),
            ("sixteen", vec![sixteen.clone(), sixteen]), ("three", vec![loud, soft.clone(), square]), ("whole block", vec![soft[..8192].to_vec()])];
        for (n, ch) in list {
            let s = Sound::new(44100, ch);
            let p = d.join(format!("{n}.flac"));
            save(&s, Format::Flac, &p, &Progress::default()).unwrap();
            save(&s, Format::Wav, &p.with_extension("wav"), &Progress::default()).unwrap();
            let (r, _) = open(&p, &Progress::default()).unwrap_or_else(|e| panic!("{n}: {e}"));
            assert_eq!((r.ch.len(), r.len()), (s.ch.len(), s.len()), "{n}");
            for (a, b) in s.ch.iter().zip(&r.ch) {
                assert!(a.data.iter().zip(b.data.iter()).all(|(a, b)| whole(*a) == whole(*b)), "{n}");
            }
        }
    }
    #[test]
    fn mp3_sounds_the_same() {
        let s = Sound::new(44100, vec![(0..44100 * 2).map(|i| (i as f32 * 0.05).sin() * 0.5).collect(), (0..44100 * 2).map(|i| (i as f32 * 0.02).sin() * 0.3).collect()]);
        let p = folder("mp3").join("a.mp3");
        save(&s, Format::Mp3, &p, &Progress::default()).unwrap();
        let (r, _) = open(&p, &Progress::default()).unwrap();
        assert_eq!((r.rate, r.ch.len()), (44100, 2));
        for c in 0..2 {
            let best = (0..3000).map(|k| differ(&s.ch[c].data, &r.ch[c].data, k)).fold(1.0, f32::min);
            assert!(best < 0.03, "channel {c}: {best}");
        }
    }
    #[test]
    fn failures_leave_the_old_file_alone() {
        let d = folder("safe");
        let p = d.join("old.wav");
        std::fs::write(&p, b"precious").unwrap();
        let stop = Progress::default();
        stop.cancel.store(true, Relaxed);
        assert!(save(&crate::sound::demo(1.0), Format::Wav, &p, &stop).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"precious");
        assert!(!d.join("old.wav.part").exists());
        // A foreign file with the working name stays, too.
        std::fs::write(d.join("old.wav.part"), b"foreign").unwrap();
        assert!(save(&crate::sound::demo(1.0), Format::Wav, &p, &Progress::default()).is_err());
        assert_eq!(std::fs::read(d.join("old.wav.part")).unwrap(), b"foreign");
        std::fs::remove_file(d.join("old.wav.part")).unwrap();
        assert!(open(&p, &Progress::default()).is_err());
        assert!(open(&d.join("none.mp3"), &Progress::default()).is_err());
    }
}
