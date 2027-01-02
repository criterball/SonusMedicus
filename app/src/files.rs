//! Opening and saving sound files, in the background, with progress.

use crate::old;
use crate::big::Maker;
use crate::sound::{Channel, Mark, Sound};
use crate::tags::Tags;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;

pub const READS: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "ogg", "oga", "opus", "aiff", "aif", "aifc", "mp4", "mp2", "mp1", "caf", "mka", "mkv", "webm", "m4b", "m4r", "mov",
    "au", "snd", "voc", "8svx", "iff", "svx", "3gp", "3g2", "3gpp", "amr", "awb", "mod", "xm", "s3m", "it", "wma", "asf", "wmv", "avi", "ac3", "eac3", "ec3", "vob", "mpg", "mpeg", "ts", "m2ts", "mts", "m2t", "tod", crate::project::END];

#[derive(Default)]
pub struct Progress {
    /// 0 to 1000; more: cannot be told.
    pub done: AtomicU32,
    pub cancel: AtomicBool,
    /// A line under the bar.
    pub says: std::sync::Mutex<String>,
}

pub enum Done {
    /// Files with their sounds, what the user should know about them, and a file nobody knows.
    /// A project comes with what else was in it.
    Opened(Vec<(PathBuf, Sound, Option<Box<crate::project::State>>)>, Vec<String>, Option<PathBuf>),
    Saved(PathBuf),
    /// The sound with this number, as a project.
    Project(usize, PathBuf),
    /// The sound with this number was changed: what was done, the new sound, the changed stretch, a remark.
    Changed(usize, &'static str, Sound, std::ops::Range<usize>, String, crate::past::Step),
    /// The same for cutting, pasting and undoing.
    Edited(usize, Box<crate::app::Edited>),
    /// A piece for listening before anything is changed, and a remark.
    Trial(Sound, String),
    /// A cover picture was chosen.
    Cover(String, Vec<u8>),
    /// New sounds from a recording, each with its safety copies.
    Recorded(Vec<(crate::live::Made, Vec<Arc<crate::kept::Kept>>)>),
    /// New sounds, made from an old one: their names, and what to say.
    Parts(Vec<(String, Sound)>, String),
    /// A folder was chosen.
    Folder(PathBuf),
    /// All pieces were saved there: how many.
    Pieces(usize, PathBuf),
    /// Files or a folder for the list of files to convert.
    Chosen(Vec<PathBuf>),
    /// What became of each file, and whether it was stopped.
    Converted(Vec<(PathBuf, crate::convert::State)>, bool),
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

pub fn plain(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "The file is not there any more.".into(),
        std::io::ErrorKind::PermissionDenied => "The system or another program does not allow this. Is the file open somewhere else, or the folder protected?".into(),
        std::io::ErrorKind::StorageFull => "The disk is full.".into(),
        _ => format!("The disk reported a problem: {e}"),
    }
}

const UNKNOWN: &str = "This does not look like a sound file.";

/// Opens any file with sound in it: the usual kinds, then old ones, then what the system itself can read.
pub fn open(path: &Path, p: &Progress) -> old::Opened {
    let mut file = File::open(path).map_err(plain)?;
    let mut head = vec![];
    (&mut file).take(2048).read_to_end(&mut head).map_err(plain)?;
    if head.is_empty() {
        return Err("This file is empty.".into());
    }
    let len = file.metadata().map_err(plain)?.len();
    let all = |file: &mut File| -> Result<Vec<u8>, String> {
        let mut b = vec![];
        file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut b)).map_err(plain)?;
        Ok(b)
    };
    let end = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let film = crate::film::shape(&head);
    if film.is_none() && len < 2 << 30 && let Some(read) = old::reader(&head, &end) {
        return read(&all(&mut file)?, p);
    }
    if len < 2 << 30 && crate::ac3::is(&head) {
        return crate::ac3::open(&all(&mut file)?, p);
    }
    let e = match film.map(|f| crate::film::open(path, f, p)) {
        Some(Ok(r)) => return r,
        Some(Err(crate::film::Failed::Final(e))) => return Err(e),
        Some(Err(crate::film::Failed::Unknown(e))) => e,
        None => match usual(path, p, head.starts_with(b"OggS")) {
        // A project of our own: a FLAC file with more in it.
        Ok((s, note)) if head.starts_with(b"fLaC") => {
            let (s, more) = match crate::project::state(path) {
                Ok(None) => (s, None),
                Ok(Some(st)) => (st.finish(s), st.newer().then(|| "This project was made by a newer version; something in it may be missing here.".to_string())),
                Err(e) => (s, Some(e)),
            };
            return Ok((s, match (note, more) { (Some(a), Some(b)) => Some(format!("{a} {b}")), (a, b) => a.or(b) }));
        }
        Err(e) if !e.is_empty() => e,
        r => return r,
        },
    };
    if len < 2 << 30 && head.get(4..8) == Some(b"ftyp") && let Some(s) = old::speech_in_3gp(&all(&mut file)?) {
        return old::amr(&s, p);
    }
    match crate::system::open(path, p) {
        Ok(mut s) => {
            // The system gives the sound only.
            if head.starts_with(&[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11]) {
                let size = head.get(16..24).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap())).min(16 << 20);
                let mut b = vec![];
                if file.seek(SeekFrom::Start(0)).and_then(|_| (&mut file).take(size).read_to_end(&mut b)).is_ok() {
                    s.tags = Arc::new(Tags::asf(&b));
                }
            }
            Ok((s, None))
        }
        Err(x) if x.is_empty() => Err(x),
        Err(_) => Err(e),
    }
}

/// OPUS sound, whatever file it is in.
struct Opus { d: opus_pure::OpusDecoder, n: usize, skip: usize, block: Vec<f32> }

impl Opus {
    /// The head has version 0 and big numbers first in an MP4 file, version 1 and small ones first elsewhere.
    fn new(params: &symphonia::core::codecs::audio::AudioCodecParameters) -> Option<Opus> {
        let n = params.channels.as_ref().map_or(2, |c| c.count());
        let head = params.extra_data.as_ref().filter(|h| h.starts_with(b"OpusHead") && h.len() >= 19);
        // More than two channels are bound together in another way; the system may know it.
        if n > 2 || head.is_some_and(|h| h[18] != 0) {
            return None;
        }
        Some(Opus { d: opus_pure::OpusDecoder::new(48000, n).ok()?, n, skip: head.map_or(0, |h| if h[8] == 0 { u16::from_be_bytes([h[10], h[11]]) } else { u16::from_le_bytes([h[10], h[11]]) } as usize), block: vec![0.0; opus_pure::MAX_PACKET_SAMPLES * n] })
    }
    fn decode(&mut self, data: &[u8], ch: &mut Vec<Vec<f32>>) -> bool {
        ch.clear();
        let Ok(got) = self.d.decode(data, opus_pure::MAX_PACKET_SAMPLES, &mut self.block) else { return false };
        ch.resize(self.n, vec![]);
        // The first moments are only there to warm up.
        let off = self.skip.min(got);
        self.skip -= off;
        for f in self.block[off * self.n..got * self.n].chunks_exact(self.n) {
            ch.iter_mut().zip(f).for_each(|(c, v)| c.push(*v));
        }
        true
    }
}

/// Sound that arrives in pieces, put together channel by channel; a long one lies on the disk.
pub struct Pile {
    ch: Vec<Maker>,
    pub rate: u32,
    guess: usize,
    /// The part that belongs to the sound, in seconds: where it begins and how long it is.
    pub real: Option<(f64, f64)>,
    skip: usize,
    pub left: usize,
    /// The number of channels was not always the same.
    pub changed: bool,
}

impl Pile {
    pub fn new(guess: usize) -> Pile {
        Pile { ch: vec![], rate: 0, guess, real: None, skip: 0, left: usize::MAX, changed: false }
    }
    /// False: the sample rate is another one; then nothing is added.
    pub fn add(&mut self, rate: u32, piece: &[Vec<f32>]) -> bool {
        let n = piece.first().map_or(0, Vec::len);
        if n == 0 {
            return true;
        }
        if self.ch.is_empty() {
            self.rate = rate;
            self.ch = piece.iter().map(|_| Maker::new(self.guess)).collect();
            if let Some((from, len)) = self.real {
                (self.skip, self.left) = ((from * rate as f64).round() as usize, ((len * rate as f64) as usize).max(1));
            }
        } else if self.rate != rate {
            return false;
        }
        let other = (piece.len() != self.ch.len()).then(|| fit(piece, self.ch.len()));
        self.changed |= other.is_some();
        for (to, from) in self.ch.iter_mut().zip(other.as_deref().unwrap_or(piece)) {
            to.add_each(from.iter().skip(self.skip).take(self.left).map(|v| if v.is_finite() { *v } else { 0.0 }));
        }
        let k = self.skip.min(n);
        self.skip -= k;
        self.left -= (n - k).min(self.left);
        true
    }
    pub fn done(self) -> Option<Sound> {
        let ch: Vec<Channel> = self.ch.into_iter().map(Maker::done).collect();
        if self.rate == 0 || ch.first().is_none_or(|c| c.data.is_empty()) {
            return None;
        }
        Some(Sound { ch, ..Sound::new(self.rate, vec![]) })
    }
}

/// The same sound with another number of channels. Order: left, right, middle, deep, then left and right again and again.
fn fit(p: &[Vec<f32>], n: usize) -> Vec<Vec<f32>> {
    let len = p[0].len();
    match (p.len(), n) {
        (1, _) => (0..n).map(|c| if c < 2 { p[0].clone() } else { vec![0.0; len] }).collect(),
        (_, 1) => { let two = fit(p, 2); vec![two[0].iter().zip(&two[1]).map(|(a, b)| (a + b) / 2.0).collect()] }
        (2, 2) => p.to_vec(),
        (m, 2) => (0..2).map(|side| {
            let mut out = p[side].clone();
            for (c, from) in p.iter().enumerate().skip(2) {
                // The deep channel is only an addition; the others go to their side, the middle to both.
                let here = if m == 4 { c % 2 == side } else { c == 2 || c > 2 && !(c == 3 && m >= 6) && (c + (m == 5) as usize) % 2 == side };
                if here {
                    out.iter_mut().zip(from).for_each(|(o, v)| *o += v * 0.707);
                }
            }
            out
        }).collect(),
        _ => (0..n).map(|c| p.get(c).cloned().unwrap_or_else(|| vec![0.0; len])).collect(),
    }
}

/// What the user should know about a file that was not quite in order.
pub fn remark(early: bool, damaged: usize, changed: bool) -> Option<String> {
    let mut l = vec![];
    if early { l.push("Only the first part of this file could be read; the rest is damaged or of another kind.".to_string()) }
    else if damaged > 0 { l.push(if damaged == 1 { "One damaged piece was left out.".into() } else { format!("{damaged} damaged pieces were left out.") }) }
    if changed { l.push("The number of channels changes on the way; all of it was brought to the number at the beginning.".into()) }
    (!l.is_empty()).then(|| l.join(" "))
}

fn usual(path: &Path, p: &Progress, ogg: bool) -> old::Opened {
    let file = File::open(path).map_err(plain)?;
    let len = file.metadata().map_err(plain)?.len();
    let read = Arc::new(AtomicU32::new(0));
    let stream = MediaSourceStream::new(Box::new(Counted { file, len, progress: read.clone() }), Default::default());
    decode(stream, path.extension().and_then(|e| e.to_str()).unwrap_or(""), read, Some(path), len, p, ogg)
}

/// Sound that can only be read forwards, out of a film.
pub fn stream(from: crate::film::Forwards, end: &str, read: Arc<AtomicU32>, p: &Progress) -> old::Opened {
    decode(MediaSourceStream::new(Box::new(ReadOnlySource::new(from)), Default::default()), end, read, None, 0, p, false)
}

/// `read` tells how far it is; `path` is the file if it holds nothing but this sound.
fn decode(stream: MediaSourceStream<'static>, end: &str, read: Arc<AtomicU32>, path: Option<&Path>, len: u64, p: &Progress, ogg: bool) -> old::Opened {
    let mut hint = Hint::new();
    hint.with_extension(end);
    let mut format = symphonia::default::get_probe().probe(&hint, stream, FormatOptions::default(), MetadataOptions::default()).map_err(|_| UNKNOWN)?;
    let track = format.default_track(TrackType::Audio).ok_or("There is no sound in this file.")?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|c| c.audio()).ok_or(UNKNOWN)?;
    let mut opus = if params.codec == symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS { Opus::new(params) } else { None };
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).ok();
    use symphonia::core::codecs::audio::well_known::{CODEC_ID_AC3, CODEC_ID_EAC3};
    // Known only from its first piece.
    let dolby = decoder.is_none() && [CODEC_ID_AC3, CODEC_ID_EAC3].contains(&params.codec);
    let mut ac3: Option<crate::ac3::Ac3> = None;
    if opus.is_none() && decoder.is_none() && !dolby {
        return Err("This kind of sound is not known here yet.".into());
    }
    // An Ogg file counts the warm-up as well; other files say nothing exact.
    let frames = track.num_frames.filter(|_| ogg).map(|n| (n as usize).saturating_sub(opus.as_ref().map_or(0, |o| o.skip)));
    let (mut damaged, mut early) = (0usize, false);
    let mut piece: Vec<Vec<f32>> = vec![];
    // A file may claim any length: never reserve more than it could hold.
    let mut pile = Pile::new(track.num_frames.map_or(0, |n| n.min(1 << 34) as usize).min(len as usize * 64));
    match &opus {
        // What was only added to fill the last packet is left out.
        Some(_) => pile.left = frames.map_or(usize::MAX, |n| n.max(1)),
        None => pile.real = path.and_then(|p| File::open(p).ok()).and_then(|mut f| old::real_part(&mut f)),
    }
    let (mut tags, mut marks) = (Tags::default(), vec![]);
    tags.collect(format.metadata());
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
        if let Some(o) = &mut opus {
            if o.decode(&packet.data, &mut piece) { pile.add(48000, &piece); } else { damaged += 1 }
            continue;
        }
        if dolby {
            if ac3.is_none() {
                ac3 = crate::ac3::Ac3::new(&packet.data);
            }
            match &mut ac3 {
                Some(d) => d.give(&packet.data, &mut pile),
                None => damaged += 1,
            }
            continue;
        }
        match decoder.as_mut().unwrap().decode(&packet) {
            Ok(b) => {
                if b.frames() == 0 {
                    continue;
                }
                b.copy_to_vecs_planar(&mut piece);
                if !pile.add(b.spec().rate(), &piece) {
                    early = true;
                    break;
                }
            }
            Err(Error::DecodeError(_) | Error::IoError(_)) => damaged += 1,
            Err(_) => { early = true; break }
        }
    }
    if let Some(d) = &mut ac3 {
        d.end(&mut pile);
        damaged += d.damaged;
    }
    let (rate, changed) = (pile.rate, pile.changed);
    let Sound { ch, .. } = pile.done().ok_or("No sound could be read from this file. It may be damaged.")?;
    let note = remark(early, damaged, changed);
    // Some files keep it at the end. A damaged list is no reason not to open the sound.
    tags.collect(format.metadata());
    if let Some(g) = format.chapters() {
        crate::tags::chapters(g, &mut marks);
    }
    let _ = path.map_or(Err(std::io::ErrorKind::NotFound.into()), File::open).and_then(|mut f| { let _ = tags.collect_chunks(&mut f, &mut marks); crate::tags::more_marks(&mut f, &mut marks) });
    let len = ch[0].data.len();
    let mut marks: Vec<Mark> = marks.into_iter().map(|(t, name)| Mark { at: (t * rate as f64).round() as usize, name }).filter(|m| m.at < len).collect();
    marks.sort_by_key(|m| m.at);
    // Some were found twice, perhaps only once with a name.
    marks.dedup_by(|a, b| {
        let same = a.at.abs_diff(b.at) <= rate as usize / 1000;
        if same && b.name.is_empty() { b.name = std::mem::take(&mut a.name) }
        same
    });
    Ok((Sound { tags: Arc::new(tags), marks: Arc::new(marks), rate, ch }, note))
}

/// Opens several files, one after the other. One that cannot be opened does not stop the rest.
pub fn open_all(files: Vec<PathBuf>, p: &Progress) -> Result<Done, String> {
    let (mut good, mut notes, mut strange) = (vec![], vec![], None);
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match open(&f, p) {
            Ok((s, note)) => {
                let own = f.extension().is_some_and(|e| e.eq_ignore_ascii_case(crate::project::END));
                let state = if own { crate::project::state(&f).ok().flatten().map(Box::new) } else { None };
                good.push((f, s, state));
                notes.extend(note.map(|n| format!("{name}: {n}")));
            }
            Err(e) if e.is_empty() => return Err(e),
            Err(e) => {
                if e == UNKNOWN {
                    strange = Some(f);
                }
                notes.push(format!("{name}: {e}"));
            }
        }
    }
    Ok(Done::Opened(good, notes, strange))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save::{Format, Options};

    fn save(s: &Sound, format: Format, path: &Path, p: &Progress) -> Result<(), String> {
        crate::save::save(s, &Options { format, ..Options::default() }, path, p)
    }
    fn whole(v: f32) -> i32 {
        (v as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32
    }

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
    fn fewer_bits() {
        let d = folder("bits");
        let demo = crate::sound::demo(1.0);
        // A sound of 16 bits stays exactly the same, however it is written.
        let plain = Sound::new(44100, demo.ch.iter().map(|c| c.data.iter().map(|v| (v * 32768.0).round() / 32768.0).collect()).collect());
        for (s, exact) in [(&demo, false), (&plain, true)] {
            for o in [Options { format: Format::Wav, wav_bits: 16, ..Options::default() }, Options { format: Format::Wav, wav_bits: 32, ..Options::default() }, Options { format: Format::Wav, wav_bits: 8, ..Options::default() },
                Options { format: Format::Flac, flac_bits: 16, ..Options::default() }, Options { format: Format::Flac, flac_bits: 16, flac_effort: 0, ..Options::default() }, Options { format: Format::Aiff, aiff_bits: 16, ..Options::default() }] {
                let p = d.join(format!("{exact}-{:?}-{}-{}.{}", o.format, o.wav_bits, o.flac_effort, if o.format == Format::Wav { "wav" } else if o.format == Format::Flac { "flac" } else { "aiff" }));
                crate::save::save(s, &o, &p, &Progress::default()).unwrap();
                let (r, note) = open(&p, &Progress::default()).unwrap();
                assert_eq!((r.len(), note), (s.len(), None));
                let worst = s.ch[1].data.iter().zip(r.ch[1].data.iter()).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                let limit = if o.format == Format::Wav && o.wav_bits == 8 { 2.0 / 128.0 } else if exact || o.format == Format::Wav && o.wav_bits == 32 { 0.0 } else { 1.6 / 32768.0 };
                assert!(worst <= limit, "{}: {worst}", p.display());
            }
        }
    }
    #[test]
    fn small_files_sound_the_same() {
        let len = 44100 * 2;
        let s = Sound::new(44100, vec![(0..len).map(|i| (i as f32 * 0.05).sin() * 0.5).collect(), (0..len).map(|i| (i as f32 * 0.02).sin() * 0.3).collect()]);
        let d = folder("small");
        let base = Options::default();
        let mut list = vec![("cbr.mp3", Options { mp3_rate: 192, mp3_joint: false, ..base.clone() }), ("vbr.mp3", Options { mp3_variable: true, ..base.clone() }), ("low.mp3", Options { rate: 22050, channels: 1, mp3_rate: 320, ..base.clone() }),
            ("a.ogg", Options { format: Format::Ogg, ..base.clone() }), ("mono.ogg", Options { format: Format::Ogg, channels: 1, ogg_quality: 3.0, ..base.clone() }),
            ("a.opus", Options { format: Format::Opus, ..base.clone() }), ("even.opus", Options { format: Format::Opus, opus_way: 2, opus_rate: 96, ..base.clone() }), ("speech.opus", Options { format: Format::Opus, opus_for: 1, channels: 1, opus_rate: 48, ..base.clone() })];
        if crate::system::m4a() {
            list.push(("a.m4a", Options { format: Format::M4a, ..base.clone() }));
            list.push(("mono.m4a", Options { format: Format::M4a, channels: 1, m4a_rate: 96, ..base }));
        }
        for (name, o) in list {
            let p = d.join(name);
            crate::save::save(&s, &o, &p, &Progress::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let (r, note) = open(&p, &Progress::default()).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((r.rate, r.ch.len(), note), (o.final_rate(44100), o.final_channels(2), None), "{name}");
            let slack = if name.ends_with("m4a") { 0.06 } else { 0.0005 };
            assert!((r.seconds(r.len()) - 2.0).abs() < slack, "{name}: {}", r.seconds(r.len()));
            let want = s.in_channels(r.ch.len()).at_rate(r.rate);
            for c in 0..r.ch.len() {
                let (best, late) = (0..3000).map(|k| (differ(&want.ch[c].data, &r.ch[c].data, k), k)).fold((1.0, 0), |a, b| if b.0 < a.0 { b } else { a });
                eprintln!("{name}: {late} samples late");
                // The maker inside ffmpeg (Linux) is less exact with bare tones than those of Windows and macOS.
                let most = if cfg!(target_os = "linux") && name.ends_with("m4a") { 0.25 } else { 0.05 };
                assert!(best < most, "{name}, channel {c}: {best}");
            }
            let size = std::fs::metadata(&p).unwrap().len() as f64;
            eprintln!("{name}: {size} bytes, expected {}, length {:.3}", o.size(&s), r.seconds(r.len()));
        }
    }
    /// Every kind of file keeps the title and the rest, also with letters from all over the world.
    #[test]
    fn title_and_artist_stay() {
        let d = folder("tags");
        let t = |s: &str| s.to_string();
        // The smallest PNG there is.
        let png = [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\rIDATx\x9cc\xf8\xcf\xc0\xf0\x1f\0\x05\0\x01\xff\x89\x99=\x1d\0\0\0\0IEND\xaeB`\x82"[..]].concat();
        let full = Tags { title: t("Grüße aus Łódź"), artist: t("東京 Band"), album: t("Odd"), album_artist: t("Various"), composer: t("J. S. Bach"), year: t("1987"), track: t("7"), genre: t("Folk"), comment: t("Two\nlines"), cover: Some((t("image/png"), png)) };
        let few = Tags { title: t("Only this"), ..Tags::default() };
        for (n, tags) in [("full", &full), ("few", &few), ("none", &Tags::default())] {
            let named = |at, name: &str| Mark { at, name: name.into() };
            let marks = if n == "few" { vec![] } else { vec![named(0, ""), named(4410, "Łódź = 東京"), named(22050, ""), named(40000, "The end")] };
            let s = Sound { tags: Arc::new(tags.clone()), marks: Arc::new(marks.clone()), ..crate::sound::demo(1.0) };
            for (f, e) in [(Format::Mp3, "mp3"), (Format::Wav, "wav"), (Format::Aiff, "aiff"), (Format::Flac, "flac"), (Format::Ogg, "ogg"), (Format::Opus, "opus"), (Format::M4a, "m4a")] {
                if f == Format::M4a && !crate::system::m4a() { continue }
                let p = d.join(format!("{n}.{e}"));
                save(&s, f, &p, &Progress::default()).unwrap();
                let (r, note) = open(&p, &Progress::default()).unwrap();
                assert_eq!(note, None, "{n}.{e}");
                assert!((r.seconds(r.len()) - 1.0).abs() < 0.06, "{n}.{e}");
                assert_eq!(*r.tags, *tags, "{n}.{e}");
                // Not one more, not one less, right to a thousandth of a second.
                assert_eq!(r.marks.len(), marks.len(), "{n}.{e}");
                assert!(r.marks.iter().zip(&marks).all(|(a, b)| a.name == b.name && (a.at as f64 / r.rate as f64 - b.at as f64 / 44100.0).abs() < 0.0011), "{n}.{e}: {:?}", r.marks);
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
