//! Recording from one or several sources at once: microphones and line in, everything the computer plays, single programs.
//! Every source shows how loud it is right now, so that the right one is easy to find.

use crate::big::Maker;
use crate::kept::{self, Keeper, Kept};
use crate::rising::Rising;
use crate::live::{Live, Options, Track};
use crate::meter::{Dial, Needle};
use crate::picture::Visual;
use crate::player::Shared;
use crate::sound::{from_db, Sound};
use std::collections::VecDeque;
#[cfg(windows)]
use win as programs;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod programs;
#[path = "guard.rs"]
mod guard;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Mic, Speakers, Program(u32) }

/// Frames in one part of a recording.
const PART: usize = 1 << 16;

/// Sound that comes after a break, until it flows steadily again.
struct Crowd { since: Instant, steady: Instant, frames: usize, data: Vec<f32> }

/// The time, without the hours the computer slept: a recording rests meanwhile. On Linux and macOS the usual clock is like that
/// already; the one of Windows goes on.
fn awake_now() -> Instant {
    #[cfg(windows)]
    {
        static FIRST: std::sync::OnceLock<(Instant, u64)> = std::sync::OnceLock::new();
        let t = || unsafe { windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTimePrecise() };
        let f = FIRST.get_or_init(|| (Instant::now(), t()));
        f.0 + Duration::from_nanos(t().saturating_sub(f.1) * 100)
    }
    #[cfg(not(windows))]
    Instant::now()
}

/// How long the computer has slept, in seconds, counted from any fixed moment.
fn slept() -> f64 {
    #[cfg(windows)]
    {
        static FIRST: std::sync::OnceLock<(Instant, Instant)> = std::sync::OnceLock::new();
        let f = FIRST.get_or_init(|| (Instant::now(), awake_now()));
        f.0.elapsed().as_secs_f64() - awake_now().saturating_duration_since(f.1).as_secs_f64()
    }
    #[cfg(unix)]
    {
        let read = |id| {
            let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            unsafe { libc::clock_gettime(id, &mut t) };
            t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
        };
        #[cfg(target_os = "macos")]
        let (all, awake) = (libc::CLOCK_MONOTONIC, libc::CLOCK_UPTIME_RAW);
        #[cfg(not(target_os = "macos"))]
        let (all, awake) = (libc::CLOCK_BOOTTIME, libc::CLOCK_MONOTONIC);
        read(all) - read(awake)
    }
}

struct Store {
    n: usize,
    /// The newest parts, channel by channel in turn; all but the last are full. Small parts: a long recording never has to be
    /// moved to a larger place while sound comes in.
    parts: VecDeque<Vec<f32>>,
    /// So many frames before them lie only in the safety copy.
    gone: usize,
    /// All frames, also those.
    len: usize,
    /// The picture of all of it.
    rising: Rising,
    start: Instant,
    /// When sound came in last.
    last: Instant,
    /// After a moment without sound: what has come since. Only when the crowd has passed is it known whether something is missing,
    /// or was only late.
    crowd: Option<Crowd>,
    /// How many frames the clock of the sound card is behind the clock of the computer.
    lag: f64,
    rate: u32,
    holes: Holes,
    /// Where a pause was: there the sound is faded for a moment, or it would click.
    joins: Vec<usize>,
}

/// Listens for places where the sound breaks off, and for long silence.
#[derive(Default)]
struct Holes {
    /// How loud the last few thousandths of a second were.
    near: f32,
    /// Silent frames in a row, and how loud it was just before them.
    quiet: usize,
    cut: f32,
    at: usize,
    /// First frame, length, broke off in the middle of the sound.
    found: Vec<(usize, usize, bool)>,
}

impl Holes {
    fn hear(&mut self, data: &[f32], n: usize, rate: u32) {
        let fall = (-500.0 / rate as f32).exp();
        for f in data.chunks_exact(n) {
            let top = f.iter().fold(0f32, |m, v| m.max(v.abs()));
            if top < 1e-5 {
                if self.quiet == 0 { self.cut = self.near }
                self.quiet += 1;
            } else if self.quiet > 0 {
                self.end(rate);
            }
            self.near = top.max(self.near * fall);
            self.at += 1;
        }
    }
    /// So many frames never came.
    fn nothing(&mut self, frames: usize) {
        if self.quiet == 0 { self.cut = self.near }
        self.quiet += frames;
        self.at += frames;
    }
    fn end(&mut self, rate: u32) {
        // A song that fades out is not broken off.
        let broken = self.cut > 0.003 && self.quiet > rate as usize / 20;
        if (broken || self.quiet > rate as usize * 20) && self.found.len() < 1000 {
            self.found.push((self.at - self.quiet, self.quiet, broken));
        }
        self.quiet = 0;
    }
}

impl Store {
    fn new(rate: u32, n: usize, start: Instant) -> Store {
        Store { n, parts: VecDeque::new(), gone: 0, len: 0, rising: Rising::default(), start, last: start, crowd: None, lag: 0.0, rate, holes: Holes::default(), joins: vec![] }
    }
    /// Whole frames.
    fn add(&mut self, mut data: &[f32]) {
        self.len += data.len() / self.n;
        self.holes.hear(data, self.n, self.rate);
        while !data.is_empty() {
            if self.parts.back().is_none_or(|p| p.len() == PART * self.n) {
                self.parts.push_back(Vec::with_capacity(PART * self.n));
            }
            let to = self.parts.back_mut().unwrap();
            let k = data.len().min(PART * self.n - to.len());
            to.extend_from_slice(&data[..k]);
            data = &data[k..];
        }
    }
    /// So many frames should have come until then.
    fn due(&self, t: Instant) -> f64 {
        t.saturating_duration_since(self.start).as_secs_f64() * self.rate as f64
    }
    /// Sound from the device.
    fn take(&mut self, data: &[f32], now: Instant) {
        let gap = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        if gap > 0.1 && self.crowd.is_none() {
            self.crowd = Some(Crowd { since: self.last, steady: self.last, frames: 0, data: vec![] });
        }
        let Some(c) = &mut self.crowd else {
            self.add(data);
            // Follows slowly: clocks drift apart in a long recording, and that is no hole.
            self.lag += (self.due(now) - self.len as f64 - self.lag) * 0.02;
            return;
        };
        c.data.extend_from_slice(data);
        let flowed = (now - c.steady).as_secs_f64();
        if gap > 0.05 {
            // The computer stood still once more.
            (c.steady, c.frames) = (self.last, 0);
        } else {
            c.frames += data.len() / self.n;
            if flowed > 0.15 {
                // Faster than it is played: there is still something in the queue.
                if c.frames as f64 > flowed * self.rate as f64 * 1.3 {
                    (c.steady, c.frames) = (self.last, 0);
                } else {
                    self.settle(true);
                    return;
                }
            }
        }
        // A device that brings its sound in large lumps is never steady.
        if (now - c.since).as_secs() >= 3 {
            self.settle(true);
        }
    }
    /// The crowd has passed: what is still missing really never came, and becomes silence. `sure` is false when the recording ends
    /// before that is known: then half a second may just as well still be in the queue.
    fn settle(&mut self, sure: bool) {
        let Some(Crowd { data, .. }) = self.crowd.take() else { return };
        let missing = self.due(self.last) - (self.len + data.len() / self.n) as f64 - self.lag;
        if missing > self.rate as f64 * if sure { 0.05 } else { 0.5 } {
            self.silence(missing as usize);
        }
        self.add(&data);
    }
    fn silence(&mut self, mut frames: usize) {
        let none = vec![0.0; PART.min(frames) * self.n];
        while frames > 0 {
            let k = frames.min(PART);
            self.add(&none[..k * self.n]);
            frames -= k;
        }
    }
    /// The stretches of memory with everything since this frame.
    fn since(&self, from: usize) -> impl Iterator<Item = &[f32]> {
        let from = from.max(self.gone) - self.gone;
        self.parts.iter().enumerate().skip(from / PART).map(move |(i, p)| &p[(from.saturating_sub(i * PART) * self.n).min(p.len())..])
    }
    fn grow(&mut self) {
        let mut r = std::mem::take(&mut self.rising);
        self.since(r.frames()).for_each(|p| r.more(p, self.n, self.rate));
        self.rising = r;
    }
}

/// A recorded source after Stop. Its beginning may lie only in the safety copy.
pub struct Taken { name: String, store: Store, len: usize, gain: f32, mic: bool, room: Option<Sound> }

impl Taken {
    /// Puts it together. This takes a while for long recordings.
    pub fn track(self, copy: Option<&mut Kept>) -> Result<Track, String> {
        let Taken { name, store: mut st, len, gain, mic, room } = self;
        st.settle(false);
        let mut ch: Vec<Maker> = (0..st.n).map(|_| Maker::new(len)).collect();
        // Softly over the place of a pause.
        let soft = st.rate as usize / 200;
        let joins: Vec<usize> = st.joins.iter().copied().filter(|j| *j >= soft && *j + soft <= len).collect();
        let put = |c: &mut Maker, p: &mut [f32]| {
            let at = c.len();
            let n = (len - at).min(p.len());
            let p = &mut p[..n];
            for j in &joins {
                for i in (j - soft).max(at)..(j + soft).min(at + p.len()) {
                    p[i - at] *= if i >= *j { i - j } else { j - 1 - i } as f32 / soft as f32;
                }
            }
            c.add(p);
        };
        if st.gone > 0 {
            let copy = copy.ok_or_else(|| kept::lost("The safety copy is missing."))?;
            copy.load(st.gone, st.rate, st.n, |p| ch.iter_mut().zip(p).for_each(|(c, p)| put(c, &mut p.clone()))).map_err(|e| kept::lost(&e))?;
        }
        while let Some(p) = st.parts.pop_front() {
            ch.iter_mut().enumerate().for_each(|(c, to)| put(to, &mut p.iter().skip(c).step_by(st.n).copied().collect::<Vec<f32>>()));
        }
        ch.iter_mut().for_each(|c| c.silence(len.saturating_sub(c.len())));
        let sound = Sound { ch: ch.into_iter().map(Maker::done).collect(), ..Sound::new(st.rate, vec![]) };
        Ok(Track { name, sound, gain, mic, room })
    }
}

/// At least so many frames are kept for the meters and for the moment before the start.
const RECENT: usize = 48000;

/// The newest frames, how many there have ever been, and when the last ones came.
#[derive(Default)]
struct Recent { f: VecDeque<[f32; 2]>, count: u64, last: Option<Instant> }

impl Recent {
    /// Windows sends nothing while nothing plays: then silence goes in, so that the time stays right.
    fn rest(&mut self, rate: u32, most: usize) {
        let gone = self.last.map_or(0.0, |l| awake_now().saturating_duration_since(l).as_secs_f64());
        if gone > 0.1 && rate > 0 {
            let n = ((gone * rate as f64) as usize).min(most);
            self.f.extend(std::iter::repeat_n([0.0; 2], n));
            self.count += n as u64;
            self.last = Some(awake_now());
        }
    }
}

/// When it began, how long it rested, when it ended by itself.
#[derive(Default)]
struct Clock { start: Option<Instant>, paused: Option<Instant>, rested: Duration, ended: Option<Instant>, heard: Option<Instant>, now: f32, border: f32, own: f32 }

impl Clock {
    fn seconds(&self) -> f64 {
        let now = self.ended.or(self.paused).unwrap_or_else(awake_now);
        self.start.map_or(0.0, |s| now.saturating_duration_since(s).saturating_sub(self.rested).as_secs_f64())
    }
}

/// Where the sound of a source arrives.
#[derive(Default)]
pub struct Tap {
    top: AtomicU32,
    store: Mutex<Option<Store>>,
    recent: Mutex<Recent>,
    /// Frames to keep there, and their rate; 0: not told yet.
    most: AtomicUsize,
    rate: AtomicU32,
    /// Pause, or over.
    hold: AtomicBool,
    /// The device says that nothing will come any more.
    lost: AtomicBool,
    /// It is gone, and the program tries to find it again.
    away: AtomicBool,
    /// What happened, and at which second.
    log: Mutex<Vec<(f64, String)>>,
    /// Somebody wants to hear it at once.
    ears: Mutex<Option<Arc<Ring>>>,
}

/// Between the device and the storing: whoever takes sound from a device must never wait, or the next sound is lost. So it is only
/// handed over here, with its time, and stored by a thread of its own, which ends when this is dropped.
pub struct Feeder { to: std::sync::mpsc::Sender<(Vec<f32>, Instant)>, tap: Arc<Tap>, n: usize }

impl Feeder {
    pub fn new(tap: Arc<Tap>, n: usize) -> Feeder {
        let (to, from) = std::sync::mpsc::channel::<(Vec<f32>, Instant)>();
        let t = tap.clone();
        std::thread::spawn(move || from.iter().for_each(|(d, at)| t.push_at(&d, n, at)));
        Feeder { to, tap, n }
    }
    pub fn give(&self, data: Vec<f32>) {
        self.tap.to_ears(&data, self.n);
        let _ = self.to.send((data, awake_now()));
    }
}

impl Tap {
    #[cfg(test)]
    pub fn push(&self, data: &[f32], n: usize) {
        self.to_ears(data, n);
        self.push_at(data, n, awake_now());
    }
    fn to_ears(&self, data: &[f32], n: usize) {
        if let Ok(e) = self.ears.try_lock() && let Some(e) = e.as_ref() && let Ok(mut q) = e.try_lock() {
            q.extend(data.chunks_exact(n).map(|f| [f[0], f[1.min(n - 1)]]));
            let more = q.len().saturating_sub(RECENT);
            q.drain(..more);
        }
    }
    /// `at`: when it came from the device.
    pub fn push_at(&self, data: &[f32], n: usize, at: Instant) {
        let top = data.iter().fold(0f32, |m, v| m.max(v.abs()));
        self.top.fetch_max(top.to_bits(), Relaxed);
        if let Ok(mut r) = self.recent.lock() {
            let most = self.most.load(Relaxed).max(RECENT);
            r.rest(self.rate.load(Relaxed), most);
            r.f.extend(data.chunks_exact(n).map(|f| [f[0], f[1.min(n - 1)]]));
            let more = r.f.len().saturating_sub(most);
            r.f.drain(..more);
            r.count += (data.len() / n) as u64;
            r.last = Some(awake_now());
        }
        let Ok(mut s) = self.store.lock() else { return };
        if self.hold.load(Relaxed) {
            return;
        }
        let Some(s) = s.as_mut() else { return };
        let frames = data.len() / n;
        // Windows sends nothing while nothing plays: such gaps become silence, so that several sources stay together.
        if n == s.n {
            s.take(&data[..frames * n], at);
        } else {
            s.take(&data.chunks_exact(n).flat_map(|f| (0..s.n).map(|c| f[c.min(n - 1)])).collect::<Vec<f32>>(), at);
        }
    }
    /// For a source that has been silent for long: the silence goes in little by little, not all at once at the next sound.
    /// The last two seconds stay open, because sound may still be on its way.
    pub fn rest(&self) {
        let mut s = self.store.lock().unwrap();
        if self.hold.load(Relaxed) {
            return;
        }
        if let Some(s) = s.as_mut() && awake_now().saturating_duration_since(s.last).as_secs() >= 5 {
            s.settle(true);
            let due = (s.due(awake_now()) - s.lag - 2.0 * s.rate as f64).max(0.0) as usize;
            s.silence(due.saturating_sub(s.len));
        }
    }
    /// The safety copy holds everything up to this frame, safely on the disk: what is more than `most` samples leaves the memory.
    pub fn release(&self, safe: usize, most: usize) {
        let mut s = self.store.lock().unwrap();
        let Some(s) = s.as_mut() else { return };
        s.grow();
        let mut old = vec![];
        while s.parts.len() * PART * s.n > most && s.gone + PART <= safe && s.parts.len() > 1 {
            old.extend(s.parts.pop_front());
            s.gone += PART;
        }
    }
    fn note(&self, what: &str) {
        let at = self.store.lock().unwrap().as_ref().map(|s| awake_now().saturating_duration_since(s.start).as_secs_f64());
        let mut l = self.log.lock().unwrap();
        if let Some(at) = at && l.len() < 1000 {
            l.push((at, what.into()));
        }
    }
    /// What a device reports while it runs.
    fn told(&self, e: &cpal::Error) {
        use cpal::ErrorKind::*;
        match e.kind() {
            Xrun => self.note("The computer was too busy, a little sound was lost."),
            DeviceChanged | RealtimeDenied => {}
            _ => {
                self.note(&format!("The system reports: {e}."));
                self.lost.store(true, Relaxed);
            }
        }
    }
    /// From now on everything is kept.
    pub fn open(&self, rate: u32, channels: usize) {
        self.open_since(rate, channels, 0.0);
    }
    /// The same, beginning a moment ago.
    fn open_since(&self, rate: u32, channels: usize, before: f64) {
        let mut store = self.store.lock().unwrap();
        let mut r = self.recent.lock().unwrap();
        r.rest(rate, self.most.load(Relaxed).max(RECENT));
        let n = (rate as f64 * before) as usize;
        let have = n.min(r.f.len());
        let now = awake_now();
        let mut s = Store::new(rate, channels, now - Duration::from_secs_f64(before));
        s.last = now;
        s.silence(n - have);
        s.add(&r.f.iter().skip(r.f.len() - have).flat_map(|f| (0..channels).map(|c| f[c.min(1)])).collect::<Vec<f32>>());
        self.hold.store(false, Relaxed);
        *store = Some(s);
    }
    /// Nothing more will come: what waited for the rest is taken in.
    pub fn settle(&self) {
        if let Some(s) = self.store.lock().unwrap().as_mut() {
            s.settle(false);
        }
    }
    /// Samples in memory.
    #[cfg(test)]
    pub fn held(&self) -> usize {
        self.store.lock().unwrap().as_ref().map_or(0, |s| s.parts.iter().map(Vec::len).sum())
    }
    /// Everything, and how far the picture reaches.
    #[cfg(test)]
    pub fn taken(&self) -> (Taken, usize) {
        let mut store = self.store.lock().unwrap().take().unwrap();
        store.grow();
        let (n, len) = (store.rising.frames(), store.len);
        (Taken { name: String::new(), store, len, gain: 0.0, mic: false, room: None }, n)
    }
    fn pause(&self) {
        let mut s = self.store.lock().unwrap();
        self.hold.store(true, Relaxed);
        if let Some(s) = s.as_mut() {
            s.settle(false);
            s.joins.push(s.len);
        }
    }
    fn go_on(&self, rested: Duration) {
        let mut s = self.store.lock().unwrap();
        if let Some(s) = s.as_mut() {
            s.start += rested;
            s.last = awake_now();
        }
        self.hold.store(false, Relaxed);
    }
    /// What has come since the last question; `seen` remembers how far that was.
    fn fresh(&self, seen: &mut u64) -> Vec<[f32; 2]> {
        let r = self.recent.lock().unwrap();
        let n = (r.count - *seen).min(r.f.len() as u64) as usize;
        *seen = r.count;
        r.f.iter().skip(r.f.len() - n).copied().collect()
    }
    /// The last seconds, as far as they are there.
    fn newest(&self, rate: u32, secs: f32) -> Vec<[f32; 2]> {
        let r = self.recent.lock().unwrap();
        r.f.iter().skip(r.f.len().saturating_sub((rate as f32 * secs) as usize)).copied().collect()
    }
    /// What has come since this frame, channel by channel in turn.
    pub fn since(&self, from: usize) -> Vec<f32> {
        let s = self.store.lock().unwrap();
        s.as_ref().map(|s| s.since(from).flatten().copied().collect()).unwrap_or_default()
    }
    /// Loudest sample since the last question.
    fn level(&self) -> f32 {
        f32::from_bits(self.top.swap(0, Relaxed))
    }
}

pub struct Source {
    pub kind: Kind,
    pub name: String,
    pub sub: String,
    pub chosen: bool,
    pub problem: Option<String>,
    /// Shown level, falling slowly.
    pub level: f32,
    /// Seconds since there was sound; large: never.
    pub quiet: f32,
    best: f32,
    least: f32,
    /// Level chosen by the user, dB.
    pub gain: f32,
    /// The room without speech or music.
    pub room: Option<Sound>,
    seen: u64,
    /// Seconds without anything new.
    idle: f32,
    chain: Option<Live>,
    /// The picture of what was recorded so far.
    rising: Rising,
    window: VecDeque<[f32; 2]>,
    tap: Arc<Tap>,
    rate: u32,
    channels: usize,
    stream: Option<cpal::Stream>,
    /// The one the computer plays on.
    usual: bool,
    id: Option<String>,
    #[cfg(any(windows, target_os = "linux"))]
    program: Option<programs::Capture>,
}

/// Another rate for sound that comes in pieces: a curve through four samples.
struct Fit { step: f64, at: f64, n: usize, last: Vec<f32> }

impl Fit {
    fn new(from: u32, to: u32, n: usize) -> Fit {
        Fit { step: from as f64 / to as f64, at: 1.0, n, last: vec![0.0; 3 * n] }
    }
    fn run(&mut self, data: &[f32]) -> Vec<f32> {
        let mut all = std::mem::take(&mut self.last);
        all.extend_from_slice(data);
        let (n, have) = (self.n, all.len() / self.n);
        let mut out = vec![];
        while self.at as usize + 2 < have {
            let (i, t) = (self.at as usize, self.at.fract() as f32);
            for c in 0..n {
                let v = |k: usize| all[(i + k - 1) * n + c];
                let (a, b, p, q) = (v(0), v(1), v(2), v(3));
                out.push(b + 0.5 * t * (p - a + t * (2.0 * a - 5.0 * b + 4.0 * p - q + t * (3.0 * (b - p) + q - a))));
            }
            self.at += self.step;
        }
        // Three frames stay for the next piece.
        let gone = have - 3;
        self.at -= gone as f64;
        self.last = all.split_off(gone * n);
        out
    }
}

fn listen<T: cpal::SizedSample>(d: &cpal::Device, c: cpal::StreamConfig, tap: Arc<Tap>, want: Option<u32>) -> Result<cpal::Stream, cpal::Error>
where f32: cpal::FromSample<T> {
    let n = c.channels as usize;
    let mut fit = want.filter(|w| *w != c.sample_rate).map(|w| Fit::new(c.sample_rate, w, n));
    let bad = tap.clone();
    let feed = Feeder::new(tap, n);
    d.build_input_stream(c, move |data: &[T], _: &cpal::InputCallbackInfo| {
        let b: Vec<f32> = data.iter().map(|v| <f32 as cpal::FromSample<T>>::from_sample_(*v)).collect();
        feed.give(match &mut fit { Some(f) => f.run(&b), None => b });
    }, move |e| bad.told(&e), None)
}

/// Starts listening. `want`: the rate it must have, if a recording is running already. Gives the device's own rate and channels, too.
fn open(kind: Kind, d: &cpal::Device, tap: &Arc<Tap>, want: Option<u32>) -> (Option<(u32, usize)>, Result<cpal::Stream, cpal::Error>) {
    let mut is = None;
    let r = (|| {
        // Listening on a device for playing gives what it plays.
        let c = if kind == Kind::Mic || cfg!(target_os = "linux") { d.default_input_config() } else { d.default_output_config() }?;
        let f = c.sample_format();
        #[allow(unused_mut)]
        let mut c: cpal::StreamConfig = c.into();
        is = Some((c.sample_rate, (c.channels as usize).min(2)));
        // The sound server would bring it in lumps of seconds: the meters would stand still, and gaps would be seen where none are.
        #[cfg(target_os = "linux")]
        {
            c.buffer_size = cpal::BufferSize::Fixed(c.sample_rate / 50);
        }
        let t = tap.clone();
        let st = match f {
            cpal::SampleFormat::F32 => listen::<f32>(d, c, t, want),
            cpal::SampleFormat::I16 => listen::<i16>(d, c, t, want),
            cpal::SampleFormat::I32 => listen::<i32>(d, c, t, want),
            cpal::SampleFormat::U8 => listen::<u8>(d, c, t, want),
            cpal::SampleFormat::U16 => listen::<u16>(d, c, t, want),
            _ => Err(cpal::ErrorKind::UnsupportedConfig.into()),
        }?;
        st.play()?;
        Ok(st)
    })();
    (is, r)
}

type Ring = Mutex<VecDeque<[f32; 2]>>;

/// Takes what the microphones have just heard and gives it to the headphones, as late as needed and no later.
struct Ear {
    from: Vec<(Arc<Ring>, f64, f64, bool)>,
    volume: Arc<AtomicU32>,
    howls: Arc<AtomicBool>,
    rate: f32,
    loud: f32,
}

impl Ear {
    fn next(&mut self) -> [f32; 2] {
        let mut sum = [0f32; 2];
        for (ring, step, at, runs) in &mut self.from {
            let Ok(mut q) = ring.lock() else { continue };
            let hundredth = (*step * self.rate as f64 / 100.0) as usize;
            // Enough must be there before it starts; too much would be an echo.
            if !*runs && q.len() < hundredth * 2 {
                continue;
            }
            *runs = true;
            if q.len() > hundredth * 8 {
                let more = q.len() - hundredth * 2;
                q.drain(..more);
            }
            if q.len() < 3 {
                *runs = false;
                continue;
            }
            let (a, b, k) = (q[0], q[1], *at as f32);
            sum = [0, 1].map(|c| sum[c] + a[c] + (b[c] - a[c]) * k);
            *at += *step;
            let gone = (*at as usize).min(q.len());
            q.drain(..gone);
            *at -= gone as f64;
        }
        let v = f32::from_bits(self.volume.load(Relaxed));
        // A whistle from the speakers back into the microphone grows until it is as loud as it can be.
        let top = sum[0].abs().max(sum[1].abs());
        // Half a second of it, not one shout.
        self.loud += (top - self.loud) * 2.0 / self.rate;
        if self.loud > 0.55 {
            self.howls.store(true, Relaxed);
        }
        if self.howls.load(Relaxed) { [0.0; 2] } else { sum.map(|x| (x * v).clamp(-0.9, 0.9)) }
    }
}

struct Ears {
    _stream: cpal::Stream,
    taps: Vec<Arc<Tap>>,
    volume: Arc<AtomicU32>,
    howls: Arc<AtomicBool>,
}
impl Drop for Ears {
    fn drop(&mut self) {
        self.taps.iter().for_each(|t| *t.ears.lock().unwrap() = None);
    }
}

impl Ears {
    fn start(mics: Vec<(Arc<Tap>, u32)>, volume: f32) -> Result<Ears, String> {
        let bad = |e: cpal::Error| format!("The headphones do not answer: {e}");
        let d = cpal::default_host().default_output_device().ok_or("No headphones were found.")?;
        let c = d.default_output_config().map_err(bad)?;
        let format = c.sample_format();
        let c: cpal::StreamConfig = c.into();
        let (volume, howls) = (Arc::new(AtomicU32::new(volume.to_bits())), Arc::new(AtomicBool::new(false)));
        let rings: Vec<Arc<Ring>> = mics.iter().map(|_| Arc::default()).collect();
        let from = rings.iter().zip(&mics).map(|(r, m)| (r.clone(), m.1 as f64 / c.sample_rate as f64, 0.0, false)).collect();
        let e = Ear { from, volume: volume.clone(), howls: howls.clone(), rate: c.sample_rate as f32, loud: 0.0 };
        fn out<T: cpal::SizedSample + cpal::FromSample<f32>>(d: &cpal::Device, c: cpal::StreamConfig, mut e: Ear) -> Result<cpal::Stream, cpal::Error> {
            let n = c.channels as usize;
            d.build_output_stream(c, move |data: &mut [T], _: &cpal::OutputCallbackInfo| for f in data.chunks_mut(n) {
                let v = e.next();
                f.iter_mut().enumerate().for_each(|(i, o)| *o = T::from_sample(if n == 1 { (v[0] + v[1]) / 2.0 } else if i < 2 { v[i] } else { 0.0 }));
            }, |_| {}, None)
        }
        let s = match format {
            cpal::SampleFormat::F32 => out::<f32>(&d, c, e),
            cpal::SampleFormat::I16 => out::<i16>(&d, c, e),
            cpal::SampleFormat::I32 => out::<i32>(&d, c, e),
            _ => return Err("The headphones want a kind of sound that is not known here.".into()),
        }.map_err(bad)?;
        s.play().map_err(bad)?;
        for (m, r) in mics.iter().zip(rings) {
            *m.0.ears.lock().unwrap() = Some(r);
        }
        Ok(Ears { _stream: s, taps: mics.into_iter().map(|m| m.0).collect(), volume, howls })
    }
}

impl Source {
    fn new(kind: Kind, name: String, sub: &str) -> Source {
        Source { kind, name, sub: sub.into(), chosen: false, problem: None, level: 0.0, quiet: 1e9, best: 0.0, least: 1.0, gain: 0.0, room: None, seen: 0, idle: 1.0, chain: None, window: VecDeque::new(), rising: Rising::default(), tap: Arc::default(), rate: 48000, channels: 2, stream: None, usual: false, id: None, #[cfg(any(windows, target_os = "linux"))] program: None }
    }
    fn device(kind: Kind, d: &cpal::Device, usual: bool) -> Source {
        let name = d.description().map(|d| d.name().trim_start_matches("Monitor of ").to_string()).unwrap_or_else(|_| "Unknown device".into());
        let sub = match (kind, usual) {
            (Kind::Mic, true) => "Microphone or line in, the usual one",
            (Kind::Mic, false) => "Microphone or line in",
            (_, true) => "Everything the computer plays",
            _ => "Everything played on this device",
        };
        let mut s = Source::new(kind, name, sub);
        (s.usual, s.id) = (usual && kind == Kind::Speakers, d.id().ok().map(|i| i.to_string()));
        let (is, r) = open(kind, d, &s.tap, None);
        if let Some(is) = is {
            (s.rate, s.channels) = is;
        }
        match r {
            Ok(st) => s.stream = Some(st),
            Err(e) => s.problem = Some(match e.kind() {
                cpal::ErrorKind::PermissionDenied => "Not allowed: switch on microphone access in the privacy settings of the system".into(),
                cpal::ErrorKind::DeviceBusy => "Another program uses it alone".into(),
                _ => "Does not answer".into(),
            }),
        }
        s
    }
}

pub struct Recorder {
    pub list: Vec<Source>,
    pub since: Option<Instant>,
    /// Looking for the source with sound, since then.
    pub finding: Option<Instant>,
    pub found: String,
    pub separate: bool,
    /// Where the safety copy goes; None: no copy.
    keep_in: Option<PathBuf>,
    keeper: Option<Keeper>,
    clock: Arc<Mutex<Clock>>,
    /// Ends the thread that starts and stops by itself.
    off: Arc<AtomicBool>,
    /// Seconds.
    pub marks: Vec<f64>,
    guard: Option<guard::Guard>,
    /// After Stop: what went wrong, in one sentence.
    pub report: String,
    /// The sound check began then.
    pub checking: Option<Instant>,
    /// Learning the noise of the room since then.
    pub learning: Option<Instant>,
    /// The meters show the sound as it was before the processing.
    pub before: bool,
    pub open_options: bool,
    /// How loud it is now, for the line of the automatic start.
    pub loud: f32,
    /// Hearing oneself: never remembered, it must be switched on each time.
    pub ears_on: bool,
    /// 0 to 100.
    pub ears_volume: f32,
    pub ears_note: String,
    ears: Option<Ears>,
    chain_of: Option<Options>,
    pub dials: [Dial; 2],
    pub needles: [Needle; 2],
    pub visual: Visual,
    pub view: Vec<f32>,
    #[cfg(any(windows, target_os = "linux"))]
    watch: Option<programs::Watch>,
}

/// Can this system record what the computer plays? macOS can since 14.6.
fn hears_itself() -> bool {
    #[cfg(target_os = "macos")]
    return crate::system::newer(14, 6);
    #[cfg(not(target_os = "macos"))]
    true
}

/// Linux has a passing "monitor" beside every device for playing: what comes out of it is what is played.
fn echoes(d: &cpal::Device) -> bool {
    cfg!(target_os = "linux") && d.id().is_ok_and(|i| i.to_string().ends_with(".monitor"))
}

/// Devices whose playing can be recorded; the usual one is marked.
fn heard(h: &cpal::Host) -> Vec<(cpal::Device, bool)> {
    let out = h.default_output_device().and_then(|d| d.id().ok()).map(|i| i.to_string());
    let id = |d: &cpal::Device| d.id().ok().map(|i| i.to_string());
    if cfg!(target_os = "linux") {
        let want = out.map(|o| o + ".monitor");
        return h.input_devices().into_iter().flatten().filter(echoes).map(|d| { let u = id(&d) == want; (d, u) }).collect();
    }
    h.output_devices().into_iter().flatten().filter(|_| hears_itself()).map(|d| { let u = id(&d) == out; (d, u) }).collect()
}

impl Recorder {
    pub fn new() -> Recorder {
        let mut r = Recorder { list: vec![], since: None, finding: None, found: String::new(), separate: false, keep_in: kept::folder(), keeper: None, clock: Arc::default(), off: Arc::default(), marks: vec![], guard: None, report: String::new(), checking: None, learning: None, before: false, open_options: false, loud: 0.0, ears_on: false, ears_volume: 60.0, ears_note: String::new(), ears: None, chain_of: None, dials: Default::default(), needles: Default::default(), visual: Visual::default(), view: vec![], #[cfg(any(windows, target_os = "linux"))] watch: Some(programs::Watch::start()) };
        r.scan();
        r
    }
    /// A made-up list, for pictures and tests.
    pub fn demo() -> Recorder {
        let mut list = vec![Source::new(Kind::Program(1), "Web browser".into(), "Program"), Source::new(Kind::Program(2), "Super Game".into(), "Program"),
            Source::new(Kind::Speakers, "Speakers (Sound Card)".into(), "Everything the computer plays"), Source::new(Kind::Mic, "Microphone (Webcam)".into(), "Microphone or line in, the usual one"),
            Source::new(Kind::Mic, "Line In (Sound Card)".into(), "Microphone or line in")];
        for (s, l) in list.iter_mut().zip([0.4, 0.0, 0.4, 0.01, 0.0]) {
            s.level = l;
            s.quiet = if l > 0.1 { 0.0 } else { 1e9 };
        }
        list[0].chosen = true;
        list[3].chosen = true;
        list[4].problem = Some("Another program uses it alone".into());
        let mut r = Recorder { list, since: None, finding: None, found: String::new(), separate: false, keep_in: None, keeper: None, clock: Arc::default(), off: Arc::default(), marks: vec![], guard: None, report: String::new(), checking: None, learning: None, before: false, open_options: false, loud: 0.0, ears_on: false, ears_volume: 60.0, ears_note: String::new(), ears: None, chain_of: None, dials: Default::default(), needles: Default::default(), visual: Visual::default(), view: vec![], #[cfg(any(windows, target_os = "linux"))] watch: None };
        let d = crate::sound::demo(4.0);
        for i in 0..60 {
            let a = 80000 + i * 882;
            let f: Vec<[f32; 2]> = (a..a + 2048).map(|i| [d.ch[0].data[i], d.ch[1].data[i]]).collect();
            r.meters(&f, 44100, 0.02);
        }
        r
    }
    /// Looks for devices again; keeps what was chosen.
    pub fn scan(&mut self) {
        let chosen: Vec<(String, bool)> = self.list.iter().filter(|s| s.chosen).map(|s| (s.name.clone(), s.kind == Kind::Mic)).collect();
        let first = self.list.is_empty();
        self.list.clear();
        let h = cpal::default_host();
        let mic = h.default_input_device().and_then(|d| d.id().ok());
        for (d, usual) in heard(&h) {
            self.list.push(Source::device(Kind::Speakers, &d, usual));
        }
        // Listening to the speakers of a Mac makes a passing device that is no microphone.
        for d in h.input_devices().into_iter().flatten().filter(|d| !d.description().is_ok_and(|d| d.name().starts_with("Cpal loopback")) && !echoes(d)) {
            self.list.push(Source::device(Kind::Mic, &d, d.id().ok() == mic));
        }
        // The usual devices first.
        self.list.sort_by_key(|s| (s.kind == Kind::Mic, !(s.sub.ends_with("usual one") || s.sub.ends_with("computer plays"))));
        for s in &mut self.list {
            s.chosen = chosen.contains(&(s.name.clone(), s.kind == Kind::Mic)) || first && s.sub.ends_with("usual one") && s.problem.is_none();
        }
    }
    /// Needles and picture for these newest frames.
    fn meters(&mut self, f: &[[f32; 2]], rate: u32, dt: f32) {
        for c in 0..2 {
            let mean = f.iter().map(|v| v[c].abs()).sum::<f32>() / f.len().max(1) as f32;
            self.needles[c].step(mean, f.iter().fold(0.0, |m, v| m.max(v[c].abs())), dt);
        }
        self.view = f.iter().map(|v| (v[0] + v[1]) / 2.0).collect();
        self.visual.feed((!f.is_empty()).then_some(&self.view[..]), rate, dt);
    }
    /// All chosen sources together, with their levels and the processing, for the eyes.
    fn look(&mut self, o: &Options, dt: f32) {
        const N: usize = 2048;
        if self.chain_of.as_ref() != Some(o) {
            self.list.iter_mut().for_each(|s| s.chain = None);
            self.chain_of = Some(o.clone());
        }
        let mut sum = vec![[0f32; 2]; N];
        let (mut main, mut any) = (0, false);
        for s in self.list.iter_mut() {
            let mut f = s.tap.fresh(&mut s.seen);
            if !s.chosen {
                s.window.clear();
                continue;
            }
            s.idle = if f.is_empty() { s.idle + dt } else { 0.0 };
            let g = from_db(s.gain);
            f.iter_mut().for_each(|v| *v = [v[0] * g, v[1] * g]);
            let rate = s.rate;
            if !self.before {
                s.chain.get_or_insert_with(|| Live::new(o, rate, o.hum.then_some(o.mains as f64))).run(&mut f);
                if o.limit {
                    f.iter_mut().flatten().for_each(|v| *v = v.clamp(-0.891, 0.891));
                }
            }
            s.window.extend(f);
            let more = s.window.len().saturating_sub(N * 5);
            s.window.drain(..more);
            // Nothing new for a while: nothing is playing.
            if s.idle > 0.25 || s.window.len() < 2 {
                continue;
            }
            if main == 0 { main = rate }
            any = true;
            let step = rate as f64 / main as f64;
            let last = s.window.len() - 1;
            for (i, v) in sum.iter_mut().rev().enumerate() {
                let back = (i as f64 * step) as usize;
                if back <= last {
                    let w = s.window[last - back];
                    *v = [v[0] + w[0], v[1] + w[1]];
                }
            }
        }
        self.meters(if any { &sum } else { &[] }, main.max(8000), dt);
    }
    /// The picture of what has been recorded so far: exactly what is being kept, also after a pause.
    fn grow(&mut self) {
        for s in self.list.iter_mut() {
            match s.tap.store.lock().unwrap().as_mut() {
                Some(st) => {
                    st.grow();
                    s.rising.clone_from(&st.rising);
                }
                None if self.keep_in.is_some() && s.rising.frames() > 0 => s.rising = Rising::default(),
                None => {}
            }
        }
    }
    /// Every recorded source with its level.
    pub fn risings(&self) -> Vec<(&Rising, f32)> {
        self.list.iter().filter(|s| s.chosen && s.rising.frames() > 0).map(|s| (&s.rising, from_db(s.gain))).collect()
    }
    /// For pictures: recording for more than a minute.
    pub fn demo_running() -> Recorder {
        let mut r = Recorder::demo();
        let d = crate::sound::demo(75.0);
        r.list[0].rising.more(&d.ch[0].data.iter().zip(d.ch[1].data.iter()).flat_map(|(a, b)| [*a, *b]).collect::<Vec<f32>>(), 2, d.rate);
        r.list[3].rising.more(&d.ch[0].data.iter().enumerate().map(|(i, v)| if i / 90000 % 3 == 1 { v * 0.8 } else { 0.0 }).collect::<Vec<f32>>(), 1, d.rate);
        let start = awake_now() - Duration::from_secs_f64(75.0);
        r.since = Some(start);
        *r.clock.lock().unwrap() = Clock { start: Some(start), ended: None, ..Clock::default() };
        r.marks = vec![12.0, 41.5];
        r
    }
    fn hear(&mut self) {
        let mics: Vec<(Arc<Tap>, u32)> = self.list.iter().filter(|s| s.chosen && s.kind == Kind::Mic && s.problem.is_none()).map(|s| (s.tap.clone(), s.rate)).collect();
        if !self.ears_on || mics.is_empty() {
            self.ears = None;
            if self.ears_on { self.ears_note = "Tick a microphone to hear it.".into() }
            return;
        }
        let v = self.ears_volume / 100.0;
        if let Some(e) = &self.ears {
            e.volume.store(v.to_bits(), Relaxed);
            if e.howls.load(Relaxed) {
                (self.ears, self.ears_on) = (None, false);
                self.found = "It became far too loud, perhaps a howling between speakers and microphone, so \"Hear yourself\" was switched off. Use headphones.".into();
                return;
            }
            if e.taps.len() == mics.len() && e.taps.iter().zip(&mics).all(|(a, b)| Arc::ptr_eq(a, &b.0)) {
                return;
            }
        }
        self.ears = None;
        self.ears_note.clear();
        match Ears::start(mics, v) {
            Ok(e) => self.ears = Some(e),
            Err(e) => { self.ears_on = false; self.found = e }
        }
    }
    pub fn step(&mut self, dt: f32, o: &mut Options) {
        if self.keep_in.is_some() {
            self.hear();
        }
        for s in self.list.iter() {
            s.tap.rate.store(s.rate, Relaxed);
            // Long moments are kept only if the user wants them.
            s.tap.most.store((s.rate as f32 * o.before.max(ROOM + 0.2)) as usize, Relaxed);
        }
        #[cfg(any(windows, target_os = "linux"))]
        if self.watch.is_some() {
            // A ticked program is listened to at once, so that its sound can be seen before the start.
            for s in self.list.iter_mut() {
                if let Kind::Program(pid) = s.kind {
                    if !s.chosen { s.program = None } else if s.program.is_none() && s.problem.is_none() {
                        s.program = Some(programs::Capture::start(pid, s.tap.clone()));
                    }
                }
            }
        }
        #[cfg(any(windows, target_os = "linux"))]
        let peaks = {
            let now = self.watch.as_ref().map(|w| w.list()).unwrap_or_default();
            if self.since.is_none() && self.watch.is_some() {
                self.list.retain(|s| !matches!(s.kind, Kind::Program(p) if !s.chosen && !now.iter().any(|n| n.0 == p)));
                // A ticked program may be silent for now; only when it has ended is it of no use.
                self.list.retain(|s| !matches!(s.kind, Kind::Program(p) if !now.iter().any(|n| n.0 == p) && !programs::lives(p)));
            }
            for (i, (pid, name, _)) in now.iter().enumerate() {
                if !self.list.iter().any(|s| s.kind == Kind::Program(*pid)) && self.since.is_none() {
                    self.list.insert(i.min(self.list.len()), Source::new(Kind::Program(*pid), name.clone(), "Program"));
                }
            }
            now
        };
        for s in &mut self.list {
            if self.since.is_none() && s.stream.is_some() && s.tap.lost.swap(false, Relaxed) {
                s.stream = None;
                s.problem = Some("It went away. Press \"Look for devices again\"".into());
            }
            #[allow(unused_mut)]
            let mut l = s.tap.level();
            #[cfg(any(windows, target_os = "linux"))]
            if let Kind::Program(p) = s.kind {
                l = l.max(peaks.iter().find(|n| n.0 == p).map_or(0.0, |n| n.2));
                if let Some(c) = &s.program {
                    s.problem = c.problem();
                }
            }
            s.quiet = if l > 0.004 { 0.0 } else { s.quiet + dt };
            s.level = l.max(s.level - dt * 1.5);
            (s.best, s.least) = (s.best.max(l), s.least.min(s.level));
        }
        self.grow();
        self.clock.lock().unwrap().own = o.start_at;
        if dt > 0.0 {
            // As the automatic start measures it: a tenth of a second.
            let l = self.list.iter().filter(|s| s.chosen).map(|s| crate::live::loudness(&s.tap.newest(s.rate, 0.1)) * from_db(s.gain)).fold(0.0, f32::max);
            self.loud = l.max(self.loud * from_db(-20.0 * dt));
            self.look(o, dt);
        }
        if self.checking.is_some_and(|t| awake_now().saturating_duration_since(t).as_secs_f32() > CHECK) {
            self.checking = None;
            self.found = self.list.iter_mut().filter(|s| s.chosen).map(suggest).collect::<Vec<_>>().join(" ");
            self.set_gate(o);
        }
        if self.learning.is_some_and(|t| awake_now().saturating_duration_since(t).as_secs_f32() > ROOM) {
            self.learning = None;
            self.found = self.list.iter_mut().filter(|s| s.chosen).map(room).collect::<Vec<_>>().join(" ");
            if self.list.iter().any(|s| s.chosen && s.room.is_some()) {
                if o.noise == 0.0 {
                    o.noise = 12.0;
                }
                self.set_gate(o);
            }
        }
        if self.finding.is_some_and(|t| awake_now().saturating_duration_since(t).as_secs_f32() > 5.0) {
            self.finding = None;
            self.pick();
        }
    }
    pub fn find(&mut self) {
        self.finding = Some(awake_now());
        self.found.clear();
        for s in &mut self.list {
            (s.best, s.least) = (0.0, 1.0);
        }
    }
    /// Puts the border between pause and speech a little above the noise of the room.
    fn set_gate(&self, o: &mut Options) {
        let l = self.list.iter().filter(|s| s.chosen).filter_map(|s| Some(room_loudness(s.room.as_ref()?) * from_db(s.gain))).fold(0.0, f32::max);
        if l > 0.0 {
            o.gate = (20.0 * l.log10() + 14.0).clamp(-70.0, -20.0).round();
        }
    }
    /// The user speaks as loudly as later; then the levels are set.
    pub fn check(&mut self) {
        self.find();
        self.finding = None;
        self.checking = Some(awake_now());
    }
    /// Takes the most exact source that was heard: a program before the whole computer, that before a microphone.
    fn pick(&mut self) {
        let loud = |s: &Source| if s.kind == Kind::Mic { s.best - s.least } else { s.best };
        let of = |f: fn(&Kind) -> bool, over: f32| self.list.iter().enumerate().filter(|(_, s)| f(&s.kind) && s.problem.is_none() && loud(s) > over).max_by(|a, b| loud(a.1).total_cmp(&loud(b.1))).map(|v| v.0);
        let i = of(|k| matches!(k, Kind::Program(_)), 0.002).or(of(|k| *k == Kind::Speakers, 0.002)).or(of(|k| *k == Kind::Mic, 0.02));
        for (j, s) in self.list.iter_mut().enumerate() {
            if i.is_some() {
                s.chosen = Some(j) == i;
            }
        }
        self.found = match i {
            Some(i) => format!("Found it: {}", self.list[i].name),
            None => "No sound was heard. Is it really playing? Is a cable loose, or the microphone switched off?".into(),
        };
    }
    pub fn start(&mut self, o: &Options) {
        let now = awake_now();
        // As much as there is, if the window has not been open that long.
        let have = self.list.iter().filter(|s| s.chosen).map(|s| {
            let mut r = s.tap.recent.lock().unwrap();
            r.rest(s.rate, s.tap.most.load(Relaxed).max(RECENT));
            r.f.len() as f64 / s.rate as f64
        }).fold(0.0, f64::max);
        let before = (o.before as f64).min(have);
        *self.clock.lock().unwrap() = Clock { start: (!o.wait).then(|| now - Duration::from_secs_f64(before)), own: o.start_at, ..Clock::default() };
        self.marks.clear();
        (self.checking, self.learning) = (None, None);
        for s in self.list.iter_mut().filter(|s| s.chosen) {
            if !o.wait {
                s.tap.open_since(s.rate, s.channels, before);
            }
            #[cfg(any(windows, target_os = "linux"))]
            if let Kind::Program(pid) = s.kind && s.program.is_none() {
                s.program = Some(programs::Capture::start(pid, s.tap.clone()));
            }
        }
        self.keeper = self.keep_in.clone().map(|f| Keeper::start(f, self.list.iter().filter(|s| s.chosen).map(|s| (s.name.clone(), s.rate, s.channels, s.tap.clone())).collect()));
        if o.automatic() {
            self.off = Arc::new(AtomicBool::new(false));
            let taps = self.list.iter().filter(|s| s.chosen).map(|s| Heard { tap: s.tap.clone(), rate: s.rate, channels: s.channels, gain: from_db(s.gain), room: s.kind == Kind::Mic, before: VecDeque::new() }).collect();
            let (clock, off, o) = (self.clock.clone(), self.off.clone(), o.clone());
            // Not in the window's own turn: a window made small may rest.
            std::thread::spawn(move || by_itself(taps, &clock, &off, &o));
        }
        let list: Vec<guard::Guarded> = self.list.iter_mut().filter(|s| s.chosen && s.stream.is_some()).map(|s| guard::Guarded { tap: s.tap.clone(), kind: s.kind, usual: s.usual, id: s.id.clone(), rate: s.rate, stream: s.stream.take(), told: 0 }).collect();
        if self.keep_in.is_some() || !list.is_empty() {
            self.guard = Some(guard::Guard::start(list));
        }
        self.list.iter().for_each(|s| s.tap.log.lock().unwrap().clear());
        self.report.clear();
        self.since = Some(now);
        self.finding = None;
        self.found.clear();
    }
    pub fn seconds(&self) -> f64 {
        self.clock.lock().unwrap().seconds()
    }
    /// Record was pressed, but no sound has come yet.
    pub fn waiting(&self) -> bool {
        self.since.is_some() && self.clock.lock().unwrap().start.is_none()
    }
    /// While waiting: how loud it is and how loud it must be, dB.
    pub fn heard(&self) -> (f32, f32) {
        let c = self.clock.lock().unwrap();
        let db = |v: f32| 20.0 * v.max(1e-6).log10();
        (db(c.now), db(c.border))
    }
    /// The user does not want to wait.
    pub fn begin(&mut self) {
        let mut c = self.clock.lock().unwrap();
        if self.since.is_some() && c.start.is_none() {
            let now = awake_now();
            self.list.iter().filter(|s| s.chosen).for_each(|s| s.tap.open(s.rate, s.channels));
            (c.start, c.heard) = (Some(now), Some(now));
        }
    }
    /// It stopped by itself.
    pub fn ended(&self) -> bool {
        self.clock.lock().unwrap().ended.is_some()
    }
    pub fn paused(&self) -> bool {
        self.clock.lock().unwrap().paused.is_some()
    }
    pub fn pause(&mut self) {
        let mut c = self.clock.lock().unwrap();
        if c.start.is_none() || c.ended.is_some() {
            return;
        }
        let taps = self.list.iter().filter(|s| s.chosen).map(|s| &s.tap);
        match c.paused.take() {
            Some(t) => {
                let rest = awake_now().saturating_duration_since(t);
                c.rested += rest;
                c.heard = c.heard.map(|h| h + rest);
                taps.for_each(|t| t.go_on(rest));
            }
            None => {
                c.paused = Some(awake_now());
                taps.for_each(|t| t.pause());
            }
        }
    }
    pub fn mark(&mut self) {
        let t = self.seconds();
        if self.since.is_some() && !self.waiting() {
            self.marks.push(t);
        }
    }
    /// Why there is no safety copy.
    pub fn trouble(&self) -> Option<String> {
        self.keeper.as_ref()?.problem.lock().unwrap().clone()
    }
    /// What the user should know at once: a device that is gone, or a long silence.
    pub fn worry(&self) -> Option<String> {
        if self.since.is_none() || self.waiting() || self.paused() {
            return None;
        }
        let secs = self.seconds() as f32;
        self.list.iter().filter(|s| s.chosen).find_map(|s| if s.tap.away.load(Relaxed) {
            Some(format!("{} went away. The recording goes on with silence and continues as soon as it is back.", s.name))
        } else if s.kind != Kind::Mic && s.quiet.min(secs) > 15.0 {
            Some(format!("Nothing has been heard from {} for {}. Is it still playing?", s.name, crate::picture::clock(s.quiet.min(secs) as f64, 0)))
        } else { None })
    }
    /// Writes down what happened, and keeps a short version for the line of remarks.
    fn tell(&mut self, lines: Vec<(f64, String)>) {
        let mut text = format!("The last recording with {} {}, {} long\r\n\r\n", crate::NAME, env!("CARGO_PKG_VERSION"), crate::picture::clock(self.seconds(), 0));
        if lines.is_empty() {
            text += "Nothing unusual happened.\r\n";
        }
        lines.iter().for_each(|(t, l)| text += &format!("{}  {l}\r\n", crate::picture::clock(*t, 1)));
        if let Some(f) = self.keep_in.as_ref().and_then(|f| f.parent()) {
            let _ = std::fs::write(f.join("last-recording.txt"), text);
        }
        if let Some((t, l)) = lines.first() {
            let more = if lines.len() > 1 { format!(" {} more in SonusMedicusData/last-recording.txt.", lines.len() - 1) } else { String::new() };
            self.report = format!("At {}: {l}{more}", crate::picture::clock(*t, 0));
        }
    }
    /// How many seconds the disk can still hold.
    pub fn room_left(&self) -> Option<u64> {
        self.keeper.as_ref().map(|k| k.left.load(Relaxed)).filter(|s| *s < u64::MAX)
    }
    /// The same as `stop`, with the sounds put together.
    fn stop_all(&mut self) -> (Vec<Track>, Vec<Option<Kept>>) {
        let (list, mut copies) = self.stop();
        let none = list.len().saturating_sub(copies.len());
        copies.extend((0..none).map(|_| None));
        (list.into_iter().zip(&mut copies).map(|(t, k)| t.track(k.as_mut()).unwrap()).collect(), copies)
    }
    /// The recorded sources with their levels, all of the same length, and their safety copies.
    pub fn stop(&mut self) -> (Vec<Taken>, Vec<Option<Kept>>) {
        let Some(_) = self.since.take() else { return (vec![], vec![]) };
        let copies = self.keeper.take().map(Keeper::finish).unwrap_or_default();
        self.off.store(true, Relaxed);
        self.guard = None;
        let secs = self.seconds();
        let mut out = vec![];
        let mut lines: Vec<(f64, String)> = vec![];
        for s in self.list.iter_mut() {
            #[cfg(any(windows, target_os = "linux"))]
            {
                s.program = None;
            }
            lines.append(&mut s.tap.log.lock().unwrap().iter().map(|(t, l)| (*t, format!("{}: {l}", s.name))).collect());
            if let Some(mut store) = s.tap.store.lock().unwrap().take() {
                store.settle(false);
                // A pause of the user is no fault; neither is what comes after the end.
                let missing = ((secs * store.rate as f64) as usize).saturating_sub(store.len);
                store.holes.nothing(missing);
                store.holes.end(store.rate);
                let rate = store.rate as f64;
                lines.extend(store.holes.found.iter().filter(|h| s.kind != Kind::Mic && !store.joins.iter().any(|j| (h.0..=h.0 + h.1).contains(j))).map(|(a, n, broken)| {
                    let long = if *n as f64 / rate < 10.0 { format!("{:.2} seconds", *n as f64 / rate) } else { crate::picture::clock(*n as f64 / rate, 0) };
                    (*a as f64 / rate, format!("{}: {} for {long}.", s.name, if *broken { "the sound broke off and was silent" } else { "silence" }))
                }));
                let len = (secs * store.rate as f64) as usize;
                out.push(Taken { name: s.name.clone(), store, len, gain: s.gain, mic: s.kind == Kind::Mic, room: s.room.clone() });
            }
        }
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.tell(lines);
        // It waited for a sound that never came.
        if out.is_empty() {
            copies.into_iter().flatten().for_each(Kept::delete);
            return (out, vec![]);
        }
        (out, copies)
    }
}

/// So many seconds of the room are listened to.
pub const ROOM: f32 = 3.0;

fn blocks(s: &Sound) -> Vec<f32> {
    let f: Vec<[f32; 2]> = (0..s.len()).map(|i| [s.ch[0].data[i], s.ch[s.ch.len() - 1].data[i]]).collect();
    let mut l: Vec<f32> = f.chunks((s.rate as usize / 10).max(1)).map(crate::live::loudness).collect();
    l.sort_by(f32::total_cmp);
    l
}
fn room_loudness(s: &Sound) -> f32 {
    let l = blocks(s);
    l.get(l.len() / 2).copied().unwrap_or(0.0)
}

/// Takes the last seconds as the noise of the room, unless somebody spoke.
fn room(s: &mut Source) -> String {
    let f = s.tap.newest(s.rate, ROOM - 0.2);
    let r = Sound::new(s.rate, (0..s.channels.min(2)).map(|c| f.iter().map(|v| v[c]).collect()).collect());
    let l = blocks(&r);
    if l.len() < 10 {
        s.room = None;
        return format!("{}: nothing came in, so there is nothing to learn.", s.name);
    }
    let (middle, top) = (l[l.len() / 2], l[l.len() - 1]);
    if top > middle * 5.0 && top > 0.003 {
        s.room = None;
        return format!("{}: there was more than the noise of the room. Please try again and be quiet for three seconds.", s.name);
    }
    s.room = Some(r);
    if middle < 1e-5 { format!("{}: this room is silent.", s.name) } else { format!("{}: noise of the room learned, {:.0} dB.", s.name, 20.0 * middle.log10()) }
}

/// Length of the sound check, seconds.
pub const CHECK: f32 = 10.0;

/// Sets the level after the sound check: the loudest moment comes to -10 dB, which leaves room for louder ones.
fn suggest(s: &mut Source) -> String {
    let db = 20.0 * s.best.max(1e-6).log10();
    if s.best >= 0.99 {
        s.gain = 0.0;
        format!("{}: too loud at the entrance. Turn it down at the device or in the sound settings of the system, then check again.", s.name)
    } else if db < -50.0 {
        s.gain = 0.0;
        format!("{}: hardly anything was heard.", s.name)
    } else {
        s.gain = (-10.0 - db).clamp(-20.0, 30.0).round();
        format!("{}: level set to {:+.0} dB.{}", s.name, s.gain, if s.gain > 20.0 { " That is a lot: going nearer to the microphone gives less noise." } else { "" })
    }
}

/// One source, as the automatic start and stop hears it.
const LOW: f32 = 0.001;

struct Heard {
    tap: Arc<Tap>,
    rate: u32,
    channels: usize,
    gain: f32,
    /// A microphone or a cable, which always has some noise. What a program plays is really silent in between.
    room: bool,
    /// The last tenths of a second before the start.
    before: VecDeque<f32>,
}

impl Heard {
    /// What is louder is the first sound: well above the noise that is there anyway.
    /// `own`: the user's choice in dB, or 0.
    fn border(&self, quiet: f32, own: f32) -> f32 {
        if own < 0.0 {
            return from_db(own);
        }
        let quiet = from_db(quiet).max(LOW);
        if !self.room || self.before.is_empty() {
            return LOW;
        }
        let mut l: Vec<f32> = self.before.iter().copied().collect();
        l.sort_by(f32::total_cmp);
        (l[l.len() / 5] * 4.0).clamp(LOW, quiet)
    }
    fn remember(&mut self, l: f32) {
        // Exactly nothing is a device that has not woken up yet.
        if l > 1e-6 {
            self.before.push_back(l);
            if self.before.len() > 60 {
                self.before.pop_front();
            }
        }
    }
}

/// Starts with the first sound, and stops after silence or when the time is over.
fn by_itself(mut list: Vec<Heard>, clock: &Mutex<Clock>, off: &AtomicBool, o: &Options) {
    /// The start comes from the memory of the last moments, so that no first note is lost.
    const BEFORE: f64 = 0.5;
    let mut seen: Vec<u64> = list.iter().map(|t| t.tap.recent.lock().unwrap().count).collect();
    let mut some: Vec<Vec<[f32; 2]>> = vec![vec![]; list.len()];
    // The noise of the room is known already from before Record was pressed.
    for h in &mut list {
        for b in h.tap.newest(h.rate, ROOM).chunks_exact((h.rate as usize / 10).max(1)) {
            h.remember(crate::live::loudness(b) * h.gain);
        }
    }
    while !off.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(30));
        // The line may be moved while it waits.
        let (waiting, own) = { let c = clock.lock().unwrap(); (c.start.is_none(), c.own) };
        // Loud enough for the start; loud enough not to be the silence at the end.
        let (mut first, mut loud) = (false, false);
        let mut show: Option<(f32, f32)> = None;
        for ((h, seen), some) in list.iter_mut().zip(&mut seen).zip(&mut some) {
            some.extend(h.tap.fresh(seen));
            let n = (h.rate as usize / 10).max(1);
            while some.len() >= n {
                let l = crate::live::loudness(&some[..n]) * h.gain;
                some.drain(..n);
                let border = h.border(o.quiet, own);
                first |= l > border;
                loud |= l > if h.room { from_db(o.quiet) } else { LOW };
                if show.is_none_or(|s| l / border > s.0 / s.1) {
                    show = Some((l, border));
                }
                if waiting {
                    h.remember(l);
                }
            }
        }
        let now = awake_now();
        let mut c = clock.lock().unwrap();
        if off.load(Relaxed) {
            return;
        }
        if let Some(s) = show {
            (c.now, c.border) = s;
        } else if c.border == 0.0 || own < 0.0 {
            c.border = list.iter().map(|h| h.border(o.quiet, own)).fold(1.0, f32::min);
        }
        if c.paused.is_some() {
            continue;
        }
        if c.start.is_none() {
            if first {
                list.iter().for_each(|h| h.tap.open_since(h.rate, h.channels, BEFORE));
                c.start = Some(now - Duration::from_secs_f64(BEFORE));
                c.heard = Some(now);
            }
            continue;
        }
        if loud {
            c.heard = Some(now);
        }
        let end = if o.minutes > 0.0 && c.seconds() >= o.minutes as f64 * 60.0 { Some(now) }
            // One second of the silence stays.
            else if o.silence > 0.0 { c.heard.filter(|h| now.duration_since(*h).as_secs_f32() >= o.silence).map(|h| (h + Duration::from_secs(1)).min(now)) } else { None };
        if end.is_some() {
            c.ended = end;
            list.iter().for_each(|h| h.tap.hold.store(true, Relaxed));
            return;
        }
    }
}

/// All together; quieter where it would become too loud.
pub fn mix(list: &[(String, Sound)]) -> Option<Sound> {
    let rate = list.iter().map(|s| s.1.rate).max()?;
    let all: Vec<Sound> = list.iter().map(|s| s.1.at_rate(rate)).collect();
    let (len, n) = (all.iter().map(Sound::len).max()?, all.iter().map(|s| s.ch.len()).max()?);
    // Piece by piece, so that the memory need not hold all of it.
    let piece = |c: usize, from: usize| {
        let mut to = vec![0.0f32; PART.min(len - from)];
        for s in &all {
            let d = &s.ch[c.min(s.ch.len() - 1)].data;
            to.iter_mut().zip(&d[from.min(d.len())..]).for_each(|(a, b)| *a += b);
        }
        to
    };
    let pieces = || (0..len).step_by(PART);
    let top = (0..n).flat_map(|c| pieces().map(move |a| (c, a))).map(|(c, a)| piece(c, a).iter().fold(0f32, |m, v| m.max(v.abs()))).fold(1f32, f32::max);
    let ch = (0..n).map(|c| {
        let mut m = Maker::new(len);
        pieces().for_each(|a| m.add(&piece(c, a).iter().map(|v| v / top).collect::<Vec<f32>>()));
        m.done()
    }).collect();
    Some(Sound { ch, ..Sound::new(rate, vec![]) })
}

/// The sound of single programs (Windows 10 version 2004 and later).
#[cfg(windows)]
mod win {
    use super::{awake_now, Feeder, Tap};
    use std::mem::ManuallyDrop;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::core::{implement, Interface, Owned, Ref, Result, PWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, BLOB, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::System::Threading::{CreateEventW, GetCurrentThread, OpenProcess, QueryFullProcessImageNameW, SetThreadPriority, WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_TIME_CRITICAL};
    use windows::Win32::System::Variant::VT_BLOB;

    /// Number of the process, name, loudness now.
    type Heard = Vec<(u32, String, f32)>;

    /// Keeps the list of programs with sound up to date.
    pub struct Watch {
        list: Arc<Mutex<Heard>>,
        stop: Arc<AtomicBool>,
    }

    fn name(pid: u32) -> Option<String> {
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
            let _ = CloseHandle(h);
            r.ok()?;
        }
        let path = String::from_utf16_lossy(&b[..n as usize]);
        let stem = std::path::Path::new(&path).file_stem()?.to_string_lossy().into_owned();
        Some(match stem.to_lowercase().as_str() {
            "chrome" => "Google Chrome".into(),
            "msedge" => "Microsoft Edge".into(),
            "msedgewebview2" => "Web page inside a program".into(),
            "firefox" => "Firefox".into(),
            "vlc" => "VLC".into(),
            _ => stem[..1].to_uppercase() + &stem[1..],
        })
    }

    /// Is this program still running?
    pub fn lives(pid: u32) -> bool {
        name(pid).is_some()
    }
    unsafe fn sessions() -> Result<Vec<(u32, String, IAudioMeterInformation)>> {
        let mut out: Vec<(u32, String, IAudioMeterInformation)> = vec![];
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devices = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for i in 0..devices.GetCount()? {
                let Ok(m) = devices.Item(i)?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let e = m.GetSessionEnumerator()?;
                for j in 0..e.GetCount()? {
                    let Ok(c) = e.GetSession(j) else { continue };
                    let (Ok(c2), Ok(meter)) = (c.cast::<IAudioSessionControl2>(), c.cast::<IAudioMeterInformation>()) else { continue };
                    let pid = c2.GetProcessId().unwrap_or(0);
                    if pid == 0 || pid == std::process::id() || c.GetState() == Ok(AudioSessionStateExpired) {
                        continue;
                    }
                    if let Some(n) = name(pid) {
                        out.push((pid, n, meter));
                    }
                }
            }
        }
        Ok(out)
    }

    impl Watch {
        pub fn start() -> Watch {
            let w = Watch { list: Arc::default(), stop: Arc::default() };
            let (list, stop) = (w.list.clone(), w.stop.clone());
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let mut now = vec![];
                let mut last: Option<Instant> = None;
                while !stop.load(Relaxed) {
                    if last.is_none_or(|t| awake_now().saturating_duration_since(t) > Duration::from_secs(1)) {
                        now = unsafe { sessions() }.unwrap_or_default();
                        last = Some(awake_now());
                    }
                    let mut heard: Heard = vec![];
                    for (pid, name, m) in &now {
                        let v = unsafe { m.GetPeakValue() }.unwrap_or(0.0);
                        match heard.iter_mut().find(|h| h.0 == *pid) {
                            Some(h) => h.2 = h.2.max(v),
                            None => heard.push((*pid, name.clone(), v)),
                        }
                    }
                    *list.lock().unwrap() = heard;
                    std::thread::sleep(Duration::from_millis(40));
                }
            });
            w
        }
        pub fn list(&self) -> Heard {
            self.list.lock().unwrap().clone()
        }
    }
    impl Drop for Watch {
        fn drop(&mut self) {
            self.stop.store(true, Relaxed);
        }
    }

    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct Ready(mpsc::Sender<()>);
    impl IActivateAudioInterfaceCompletionHandler_Impl for Ready_Impl {
        fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
            let _ = self.0.send(());
            Ok(())
        }
    }

    /// Records one program with everything it started, until dropped.
    pub struct Capture {
        stop: Arc<AtomicBool>,
        problem: Arc<Mutex<Option<String>>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    unsafe fn client(pid: u32) -> Result<IAudioClient> {
        let mut p = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 { ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } },
        };
        // Never dropped: dropping would hand memory of this function back to Windows.
        let v = ManuallyDrop::new(PROPVARIANT { Anonymous: PROPVARIANT_0 { Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
            vt: VT_BLOB, wReserved1: 0, wReserved2: 0, wReserved3: 0,
            Anonymous: PROPVARIANT_0_0_0 { blob: BLOB { cbSize: size_of_val(&p) as u32, pBlobData: (&raw mut p).cast() } },
        }) } });
        let (tx, rx) = mpsc::channel();
        let ready: IActivateAudioInterfaceCompletionHandler = Ready(tx).into();
        unsafe {
            let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*v), &ready)?;
            // `p` must live until Windows is done with it.
            let _ = rx.recv();
            let (mut hr, mut got) = (windows::core::HRESULT(0), None);
            op.GetActivateResult(&mut hr, &mut got)?;
            hr.ok()?;
            got.ok_or(windows::core::Error::empty())?.cast()
        }
    }

    unsafe fn run(pid: u32, feed: &Feeder, stop: &AtomicBool, problem: &Mutex<Option<String>>) -> Result<()> {
        let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: 48000, nAvgBytesPerSec: 48000 * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let c = client(pid)?;
            c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 4_000_000, 0, &f, None)?;
            let get: IAudioCaptureClient = c.GetService()?;
            let signal = Owned::new(CreateEventW(None, false, false, None)?);
            c.SetEventHandle(*signal)?;
            // Windows keeps only a few hundredths of a second: whoever comes late loses sound.
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            c.Start()?;
            *problem.lock().unwrap() = None;
            while !stop.load(Relaxed) {
                while get.GetNextPacketSize()? > 0 {
                    let (mut data, mut n, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                    get.GetBuffer(&mut data, &mut n, &mut flags, None, None)?;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        feed.give(vec![0.0; n as usize * 2]);
                    } else {
                        feed.give(std::slice::from_raw_parts(data.cast::<f32>(), n as usize * 2).to_vec());
                    }
                    get.ReleaseBuffer(n)?;
                }
                WaitForSingleObject(*signal, 100);
            }
            c.Stop()
        }
    }

    impl Capture {
        pub fn start(pid: u32, tap: Arc<Tap>) -> Capture {
            let (stop, problem) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
            let (s, p) = (stop.clone(), problem.clone());
            let thread = std::thread::spawn(move || {
                // It may have been interrupted only: again and again, until the recording ends.
                let feed = Feeder::new(tap.clone(), 2);
                while let Err(e) = unsafe { run(pid, &feed, &s, &p) } {
                    if p.lock().unwrap().replace(format!("Cannot be recorded alone ({:#010x}). Choose \"Everything the computer plays\"", e.code().0)).is_none() {
                        tap.note("The connection to the program broke.");
                    }
                    for _ in 0..10 {
                        if s.load(Relaxed) { return }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            });
            Capture { stop, problem, thread: Some(thread) }
        }
        pub fn problem(&self) -> Option<String> {
            self.problem.lock().unwrap().clone()
        }
    }
    impl Drop for Capture {
        fn drop(&mut self) {
            self.stop.store(true, Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

/// Records what the computer plays, without a window. Opens no microphone. `stall`: for tests, every two seconds nothing can be
/// stored for so many seconds.
pub fn unseen(secs: f64, stall: f64) -> Result<(Sound, String), String> {
    let d = heard(&cpal::default_host()).into_iter().find(|d| d.1).ok_or("Nothing to listen to.")?.0;
    let mut s = Source::device(Kind::Speakers, &d, true);
    if let Some(e) = s.problem { return Err(e) }
    s.chosen = true;
    let mut r = Recorder { list: vec![s], keep_in: kept::folder(), ..Recorder::demo() };
    let mut o = Options::default();
    r.start(&o);
    let mut said = None;
    let mut next = 2.0;
    while r.seconds() < secs {
        if stall > 0.0 && r.seconds() > next {
            next += 2.0;
            let _held = r.list[0].tap.store.lock().unwrap();
            std::thread::sleep(Duration::from_secs_f64(stall));
        }
        std::thread::sleep(Duration::from_millis(50));
        r.step(0.05, &mut o);
        let w = r.worry();
        if w.is_some() != said.is_some() {
            println!("{:.1} s: {}", r.seconds(), w.as_deref().unwrap_or("all well again"));
            said = w;
        }
    }
    let (mut l, copies) = r.stop_all();
    copies.into_iter().flatten().for_each(Kept::delete);
    Ok((l.remove(0).sound, r.report))
}

/// Plays a tone nobody can hear (80 dB below full loudness) and records it: from the speakers and from this program alone.
/// Never opens a microphone.
pub fn selftest() -> Result<String, String> {
    use crate::player::Player;
    let tone: Vec<f32> = (0..48000 * 9).map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / 48000.0).sin() * 1e-4).collect();
    let h = cpal::default_host();
    let d = heard(&h).into_iter().find(|d| d.1).ok_or("no speakers")?.0;
    let mut list = vec![Source::device(Kind::Speakers, &d, true)];
    if cfg!(any(windows, target_os = "linux")) {
        list.push(Source::new(Kind::Program(std::process::id()), "this program".into(), ""));
    }
    list.iter_mut().for_each(|s| s.chosen = true);
    let mut r = Recorder { list, ..Recorder::demo() };
    r.start(&Options::default());
    std::thread::sleep(std::time::Duration::from_millis(1000));
    let s = Arc::new(Shared::default());
    s.set(0..tone.len(), false, 1.0, 0.0, 1.0);
    let p = Player::start(Sound::new(48000, vec![tone]), s)?;
    std::thread::sleep(std::time::Duration::from_millis(8000));
    drop(p);
    r.step(0.1, &mut Options::default());
    let problems: Vec<String> = r.list.iter().filter_map(|s| s.problem.clone()).collect();
    let mut text = String::new();
    let mut good = problems.is_empty();
    for Track { name: n, sound: s, .. } in r.stop_all().0 {
        // Strength and phase of the 1000 Hz tone in this 50th of a second.
        let at = |i: usize| {
            let (n, from) = (s.rate as usize / 50, i * s.rate as usize / 50);
            let (a, b) = s.ch[0].data[from..from + n].iter().enumerate().fold((0f64, 0f64), |(a, b), (k, v)| { let w = std::f64::consts::TAU * 1000.0 * (from + k) as f64 / s.rate as f64; (a + *v as f64 * w.cos(), b + *v as f64 * w.sin()) });
            (a.hypot(b) * 2.0 / n as f64, b.atan2(a))
        };
        let before = (10..40).map(|i| at(i).0).fold(0.0, f64::max);
        let during: Vec<(f64, f64)> = (100..400).map(at).collect();
        let level = during.iter().map(|v| v.0).sum::<f64>() / during.len() as f64;
        // Lost sound makes the phase jump; a hole makes the tone weak.
        let holes = during.windows(2).filter(|w| (w[0].1 - w[1].1).cos() < 0.95 || w[1].0 < level * 0.8).count();
        good &= (5e-5..2e-4).contains(&level) && before < level / 10.0 && holes == 0;
        text += &format!("{n}: {:.2} s at {} Hz, tone before {before:.1e}, while playing {level:.2e}, holes {holes}\n", s.seconds(s.len()), s.rate);
    }
    text += &problems.join("\n");
    if good { Ok(text) } else { Err(text) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gaps_become_silence_and_all_have_one_length() {
        let t = Tap::default();
        let ago = Instant::now() - std::time::Duration::from_secs(1);
        *t.store.lock().unwrap() = Some(Store::new(1000, 2, ago));
        t.push(&[0.5, -0.5].repeat(100), 2);
        t.store.lock().unwrap().as_mut().unwrap().settle(true);
        // A clock that runs behind, without a pause: nothing is put in.
        t.store.lock().unwrap().as_mut().unwrap().start = ago - std::time::Duration::from_secs(1);
        t.push(&[], 2);
        let mut s = t.store.lock().unwrap().take().unwrap();
        s.settle(false);
        assert!((999..1100).contains(&s.len));
        let p = &s.parts[0];
        assert_eq!((p[10], &p[p.len() - 2..]), (0.0, &[0.5, -0.5][..]));
    }
    /// Feeds a tap like a sound card does, in real time.
    fn feed(t: &Arc<Tap>, secs: f32, k: f32) {
        let now = Instant::now();
        for i in 0..(secs * 100.0) as usize {
            let b: Vec<f32> = (0..80).map(|j| ((i * 80 + j) as f32 * 0.7).sin() * k).collect();
            // By the clock: a short sleep can take half as long again.
            std::thread::sleep(Duration::from_millis(10 * (i as u64 + 1)).saturating_sub(now.elapsed()));
            t.push(&b, 1);
        }
    }
    fn one() -> (Recorder, Arc<Tap>) {
        let mut s = Source::new(Kind::Mic, "m".into(), "");
        (s.chosen, s.rate, s.channels) = (true, 8000, 1);
        let t = s.tap.clone();
        (Recorder { list: vec![s], ..Recorder::demo() }, t)
    }
    #[test]
    fn starts_and_stops_by_itself() {
        let (mut r, t) = one();
        r.start(&Options { wait: true, silence: 0.6, ..Options::default() });
        feed(&t, 0.8, 0.0005);
        assert!(r.waiting() && r.seconds() == 0.0);
        feed(&t, 0.8, 0.5);
        assert!(!r.waiting() && !r.ended());
        feed(&t, 1.6, 0.0005);
        assert!(r.ended());
        let (l, _) = r.stop_all();
        let s = &l[0].sound;
        let first = s.ch[0].data.iter().position(|v| v.abs() > 0.1).unwrap() as f32 / 8000.0;
        let last = s.ch[0].data.iter().rposition(|v| v.abs() > 0.1).unwrap() as f32 / 8000.0;
        eprintln!("first sound at {first:.2} s, last at {last:.2} s, length {:.2} s", s.seconds(s.len()));
        // The very first note is there, with a little quiet before it.
        assert!(first > 0.1 && first < 0.5 && last - first > 0.7);
        // It waited, and nothing came: nothing is left behind.
        let (mut r, _) = one();
        r.start(&Options { wait: true, ..Options::default() });
        assert!(r.stop().0.is_empty());
    }
    /// The user's own level decides, also when it is moved while the program waits; and the picture grows with the recording.
    #[test]
    fn own_level_starts_it() {
        let (mut r, t) = one();
        let mut o = Options { wait: true, start_at: -12.0, silence: 0.5, ..Options::default() };
        r.start(&o);
        // A peak of 0.1 is about -23 dB: too soft for -12.
        feed(&t, 0.6, 0.1);
        r.step(0.0, &mut o);
        assert!(r.waiting() && (r.heard().1 + 12.0).abs() < 0.1 && r.risings().is_empty());
        o.start_at = -30.0;
        r.step(0.0, &mut o);
        feed(&t, 0.5, 0.1);
        assert!(!r.waiting());
        r.step(0.0, &mut o);
        let kept = r.list[0].tap.store.lock().unwrap().as_ref().unwrap().len;
        assert!(r.risings()[0].0.frames() > 8000 / 2 && r.risings()[0].0.frames() <= kept);
        r.stop();
    }
    /// Soft playing starts it, the noise of the room does not.
    #[test]
    fn soft_sounds_start_it() {
        // Microphone or program, before the sound, the sound (peaks).
        for (room, noise, sound) in [(true, 0.002, 0.012), (false, 0.0, 0.004), (true, 0.03, 0.2)] {
            let (mut r, t) = one();
            if !room { r.list[0].kind = Kind::Speakers }
            feed(&t, 0.6, noise);
            r.start(&Options { wait: true, ..Options::default() });
            feed(&t, 0.6, noise);
            assert!(r.waiting() == (noise < 0.02), "noise {noise}");
            feed(&t, 0.5, sound);
            let (now, border) = r.heard();
            eprintln!("start: noise {noise}, sound {sound}: {now:.0} dB, border {border:.0} dB");
            assert!(!r.waiting(), "sound {sound}");
            r.stop();
        }
        let (mut r, _) = one();
        r.start(&Options { wait: true, ..Options::default() });
        r.begin();
        assert!(!r.waiting());
        r.stop();
    }
    #[test]
    fn pause_leaves_the_middle_out() {
        let (mut r, t) = one();
        r.start(&Options::default());
        feed(&t, 0.4, 0.2);
        r.pause();
        let at = r.seconds();
        feed(&t, 0.5, 0.9);
        assert!(r.paused() && r.seconds() == at);
        r.pause();
        r.mark();
        let now = Instant::now();
        feed(&t, 0.4, 0.2);
        let second = now.elapsed().as_secs_f64();
        let (l, _) = r.stop_all();
        let s = &l[0].sound;
        assert!(s.loudest(0..s.len()) < 0.21, "the pause was recorded");
        assert!((s.seconds(s.len()) - at - second).abs() < 0.05, "{} of {at} + {second}", s.seconds(s.len()));
        assert!((r.marks[0] - at).abs() < 0.05);
    }
    #[test]
    fn keeps_what_was_before_the_start() {
        let (mut r, t) = one();
        let mut o = Options { before: 1.0, ..Options::default() };
        r.step(0.01, &mut o);
        feed(&t, 0.8, 0.3);
        // Nothing comes for a while, as when a player stops: that time counts, too.
        std::thread::sleep(Duration::from_millis(400));
        r.start(&o);
        let s = r.stop_all().0.remove(0).sound;
        let end = s.ch[0].data.iter().rposition(|v| *v != 0.0).unwrap() as f64 / 8000.0;
        eprintln!("before: {:.2} s, sound until {end:.2}", s.seconds(s.len()));
        assert!((s.seconds(s.len()) - 1.0).abs() < 0.05 && (end - 0.6).abs() < 0.1);
        // Switched off: nothing from before.
        r.start(&Options::default());
        assert!(r.stop_all().0[0].sound.len() < 400);
    }
    #[test]
    fn headphones_hear_the_microphone() {
        let ring: Arc<Ring> = Arc::default();
        let howls = Arc::new(AtomicBool::new(false));
        let mut e = Ear { from: vec![(ring.clone(), 44100.0 / 48000.0, 0.0, false)], volume: Arc::new(AtomicU32::new(0.5f32.to_bits())), howls: howls.clone(), rate: 48000.0, loud: 0.0 };
        let mut out = vec![];
        // The microphone gives a hundredth of a second at a time; the headphones take as much.
        for b in 0..100 {
            ring.lock().unwrap().extend((0..441).map(|i| [((b * 441 + i) as f32 * 0.0626).sin() * 0.4; 2]));
            out.extend((0..480).map(|_| e.next()[0]));
        }
        let first = out.iter().position(|v| *v != 0.0).unwrap();
        // 440 Hz at half volume without holes, and hardly late.
        let worst = out[first..].windows(3).map(|w| (w[0] + w[2] - 2.0 * w[1]).abs()).fold(0.0, f32::max);
        eprintln!("headphones: starts after {:.0} ms, roughness {worst:.4}", first as f32 / 48.0);
        assert!(first < 1500 && worst < 0.003 && !howls.load(Relaxed));
        // It lags behind: the old is dropped, not played late.
        ring.lock().unwrap().extend(vec![[0.0; 2]; 20000]);
        e.next();
        assert!(ring.lock().unwrap().len() < 900);
        // A howl ends it.
        for _ in 0..200 {
            ring.lock().unwrap().extend(vec![[1.0; 2]; 441]);
            (0..480).for_each(|_| { e.next(); });
        }
        assert!(howls.load(Relaxed) && e.next() == [0.0; 2]);
    }
    #[test]
    fn learns_the_room() {
        let (mut r, t) = one();
        t.push(&(0..24000).map(|i| (i * 7919 % 1000) as f32 / 50000.0 - 0.01).collect::<Vec<_>>(), 1);
        assert!(room(&mut r.list[0]).contains("learned") && r.list[0].room.as_ref().unwrap().ch.len() == 1);
        let mut o = Options::default();
        r.list[0].gain = 10.0;
        r.set_gate(&mut o);
        // Noise at -45 dB, 10 dB more level, 14 dB distance.
        assert!((o.gate + 21.0).abs() < 1.5, "{}", o.gate);
        t.push(&[0.4; 4000], 1);
        assert!(room(&mut r.list[0]).contains("try again") && r.list[0].room.is_none());
    }
    #[test]
    fn sound_check_and_meters() {
        let (mut r, t) = one();
        r.list[0].best = 0.05;
        assert!(suggest(&mut r.list[0]).contains("+16 dB") && r.list[0].gain == 16.0);
        r.list[0].best = 1.0;
        assert!(suggest(&mut r.list[0]).contains("too loud") && r.list[0].gain == 0.0);
        // The needles see the sound with its level.
        t.push(&vec![0.05; 4000], 1);
        r.list[0].gain = 20.0;
        r.step(0.01, &mut Options::default());
        assert!((r.view[1000] - 0.5).abs() < 1e-4);
        r.list[0].chosen = false;
        r.step(0.01, &mut Options::default());
        assert!(r.view.is_empty());
    }
    #[test]
    fn mix_of_different_rates() {
        let tone = |rate: u32| Sound::new(rate, vec![(0..rate).map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / rate as f32).sin() * 0.4).collect()]);
        let m = mix(&[("a".into(), tone(48000)), ("b".into(), tone(44100))]).unwrap();
        assert_eq!((m.rate, m.len()), (48000, 48000));
        let worst = m.ch[0].data.iter().enumerate().skip(50).take(47000).map(|(i, v)| (v - 0.8 * (std::f32::consts::TAU * 440.0 * i as f32 / 48000.0).sin()).abs()).fold(0.0, f32::max);
        assert!(worst < 0.005, "{worst}");
        let loud = Sound::new(1000, vec![vec![0.9; 10]]);
        assert!(mix(&[("a".into(), loud.clone()), ("b".into(), loud)]).unwrap().loudest(0..10) <= 1.0);
    }
    /// Sound of one device, packet by packet of 10 ms, in a time that is only calculated. `heard`: when this packet is taken, in ms, if
    /// it was ready at that time; None: it never comes.
    fn simulate(packets: usize, drift: f64, heard: impl Fn(f64) -> Option<f64>) -> (Store, Vec<f32>) {
        let begin = Instant::now();
        let mut s = Store::new(8000, 1, begin);
        let (mut all, mut last) = (vec![], 0f64);
        for i in 0..packets {
            let ready = (i + 1) as f64 * 10.0 * (1.0 + drift);
            let b: Vec<f32> = (0..80).map(|j| ((i * 80 + j) as f32 * 0.3).sin() * 0.3 + 0.35).collect();
            if let Some(at) = heard(ready) {
                last = last.max(at);
                s.take(&b, begin + Duration::from_secs_f64(last / 1000.0));
                all.extend(b);
            }
        }
        (s, all)
    }
    /// The computer stands still for a moment, and then everything comes at once: nothing is missing, so nothing may be put in.
    #[test]
    fn a_late_burst_adds_no_silence() {
        let stall = |list: &'static [(f64, f64)]| move |t: f64| Some(list.iter().find(|s| t >= s.0 && t < s.1).map_or(t, |s| s.1));
        // One stall; a second one while the first is being caught up with; several; clocks that drift apart for 20 minutes before.
        for (n, drift, list) in [(300, 0.0, &[(1000.0, 1230.0)][..]), (300, 0.0, &[(1000.0, 1230.0), (1240.0, 1600.0)]), (600, 0.0, &[(1000.0, 1120.0), (1130.0, 1250.0), (1300.0, 1420.0), (3000.0, 3390.0)]), (120_000, 0.0002, &[(1_190_000.0, 1_190_250.0)])] {
            let (mut s, all) = simulate(n, drift, stall(list));
            s.settle(false);
            assert!(s.len == all.len() && s.holes.found.is_empty(), "{list:?}: {} instead of {}, {:?}", s.len, all.len(), s.holes.found);
            assert!(n > 1000 || s.since(0).flatten().eq(all.iter()));
        }
        // It ends in the middle of it.
        let (mut s, all) = simulate(100, 0.0, |t| Some(if t > 800.0 { 1200.0 } else { t }));
        s.settle(false);
        assert_eq!(s.len, all.len());
    }
    /// A source that really stops for a while: the silence has the right length, also when the clocks have drifted apart.
    #[test]
    fn a_real_break_keeps_its_length() {
        for (n, drift, a, b) in [(300, 0.0, 1000.0, 1300.0), (300, 0.0, 0.0, 700.0), (120_000, 0.0002, 1_190_000.0, 1_193_000.0), (120_000, -0.0002, 1_190_000.0, 1_190_300.0)] {
            let (mut s, all) = simulate(n, drift, |t| (t < a || t > b).then_some(t));
            s.settle(false);
            let silent = (s.len - all.len()) as f64 / 8.0;
            assert!((silent - (b - a)).abs() < 25.0, "{silent} ms instead of {}", b - a);
        }
    }
    #[test]
    fn holes_are_found_and_told() {
        let (mut r, t) = one();
        r.list[0].kind = Kind::Speakers;
        r.start(&Options::default());
        let tone = |n: usize, k: f32| (0..n).map(|i| (i as f32 * 0.3).sin() * k).collect::<Vec<f32>>();
        // Breaks off for a quarter of a second; fades out before a pause; then long silence.
        t.push(&tone(8000, 0.3), 1);
        t.push(&[0.0; 2000], 1);
        t.push(&tone(4000, 0.3), 1);
        t.push(&(0..8000).map(|i| (i as f32 * 0.3).sin() * 0.3 * (1.0 - i as f32 / 8000.0).powi(4)).collect::<Vec<_>>(), 1);
        t.push(&[0.0; 16000], 1);
        t.push(&tone(800, 0.3), 1);
        t.told(&cpal::ErrorKind::Xrun.into());
        assert!(!t.lost.load(Relaxed));
        t.told(&cpal::ErrorKind::DeviceNotAvailable.into());
        assert!(t.lost.load(Relaxed));
        {
            let s = t.store.lock().unwrap();
            let f = &s.as_ref().unwrap().holes.found;
            assert!(f.len() == 1 && f[0].2 && (f[0].0 as i32 - 8000).abs() < 4 && (f[0].1 as i32 - 2000).abs() < 4, "{f:?}");
        }
        r.stop();
        assert!(r.report.contains("more in") || r.report.contains("broke off"), "{}", r.report);
    }
    #[test]
    fn another_rate_in_pieces() {
        let wave = |i: usize, rate: f32| (std::f32::consts::TAU * 1000.0 * i as f32 / rate).sin() * 0.5;
        let all: Vec<f32> = (0..44100).flat_map(|i| [wave(i, 44100.0), -wave(i, 44100.0)]).collect();
        let mut f = Fit::new(44100, 48000, 2);
        let mut out = vec![];
        let mut at = 0;
        for n in [2, 880, 882, 20, 4000].into_iter().cycle() {
            let e = (at + n).min(all.len());
            out.extend(f.run(&all[at..e]));
            at = e;
            if at == all.len() { break }
        }
        assert!((out.len() as i32 / 2 - 48000).abs() < 5, "{}", out.len() / 2);
        // Two frames late at the old rate; no seam between the pieces.
        let late = 2.0 * 48000.0 / 44100.0;
        let worst = (100..47900).map(|i| { let w = (std::f64::consts::TAU * 1000.0 * (i as f64 - late) / 48000.0).sin() as f32 * 0.5; (out[i * 2] - w).abs().max((out[i * 2 + 1] + w).abs()) }).fold(0.0, f32::max);
        assert!(worst < 0.002, "{worst}");
    }
    #[test]
    fn find_prefers_the_program() {
        let mut r = Recorder::demo();
        for (s, b) in r.list.iter_mut().zip([0.2, 0.0, 0.3, 0.5, 0.9]) {
            s.best = b;
            s.least = 0.0;
        }
        r.pick();
        assert!(r.list[0].chosen && r.list.iter().filter(|s| s.chosen).count() == 1);
        r.list.iter_mut().for_each(|s| s.best = 0.0);
        r.pick();
        assert!(r.found.starts_with("No sound") && r.list[0].chosen);
    }
}
