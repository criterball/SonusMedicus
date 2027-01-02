//! Plays a sound through the sound card.

use crate::sound::Sound;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;

/// What the window and the sound card share while playing.
#[derive(Default)]
pub struct Shared {
    at: AtomicUsize,
    /// A place to jump to, plus one; 0: none.
    jump: AtomicUsize,
    from: AtomicUsize,
    to: AtomicUsize,
    again: AtomicBool,
    left: AtomicU32,
    right: AtomicU32,
    speed: AtomicU32,
    pub over: AtomicBool,
    pub lost: AtomicBool,
}

const TAPS: usize = 16;
const PHASES: usize = 512;

/// Reads a sound at any speed, with a smooth curve between the samples.
pub struct Reader {
    sound: Sound,
    s: Arc<Shared>,
    pos: f64,
    step: f64,
    gain: [f32; 2],
    table: Vec<f32>,
}

impl Reader {
    pub fn new(sound: Sound, s: Arc<Shared>, card: u32) -> Reader {
        let step = sound.rate as f64 / card as f64;
        // Going down in rate, everything the card cannot play is filtered away.
        let cut = (1.0 / step).min(1.0) * 0.97;
        let mut table = Vec::with_capacity(PHASES * TAPS);
        for p in 0..PHASES {
            let row: Vec<f64> = (0..TAPS).map(|t| {
                let x = t as f64 - (TAPS / 2 - 1) as f64 - p as f64 / PHASES as f64;
                let w = 0.5 + 0.5 * (std::f64::consts::PI * x / (TAPS / 2) as f64).clamp(-std::f64::consts::PI, std::f64::consts::PI).cos();
                let y = std::f64::consts::PI * x * cut;
                w * if y.abs() < 1e-9 { 1.0 } else { y.sin() / y }
            }).collect();
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|v| (v / sum) as f32));
        }
        let pos = s.at.load(Relaxed) as f64;
        Reader { sound, s, pos, step, gain: [0.0; 2], table }
    }
    pub fn next(&mut self) -> [f32; 2] {
        let s = &self.s;
        if s.over.load(Relaxed) {
            return [0.0; 2];
        }
        let jump = s.jump.swap(0, Relaxed);
        if jump > 0 {
            self.pos = (jump - 1) as f64;
        }
        let end = s.to.load(Relaxed).min(self.sound.len());
        if self.pos >= end as f64 {
            if s.again.load(Relaxed) && s.from.load(Relaxed) < end {
                self.pos = s.from.load(Relaxed) as f64;
            } else {
                s.at.store(end, Relaxed);
                s.over.store(true, Relaxed);
                return [0.0; 2];
            }
        }
        let i = self.pos as usize;
        let row = ((self.pos - i as f64) * PHASES as f64) as usize * TAPS;
        let row = &self.table[row..row + TAPS];
        let mut out = [0.0; 2];
        for (c, o) in out.iter_mut().enumerate() {
            let d = &self.sound.ch[c.min(self.sound.ch.len() - 1)].data;
            let first = i as isize - (TAPS / 2 - 1) as isize;
            for (t, k) in row.iter().enumerate() {
                let j = first + t as isize;
                if j >= 0 && (j as usize) < d.len() {
                    *o += d[j as usize] * k;
                }
            }
            // Volume moves softly, without clicks.
            let want = f32::from_bits([&s.left, &s.right][c].load(Relaxed));
            self.gain[c] += (want - self.gain[c]) * 0.004;
            *o = (*o * self.gain[c]).clamp(-1.0, 1.0);
        }
        self.pos += self.step * f32::from_bits(s.speed.load(Relaxed)) as f64;
        s.at.store(self.pos as usize, Relaxed);
        out
    }
}

pub struct Player {
    pub s: Arc<Shared>,
    _stream: cpal::Stream,
    _ahead: Option<Ahead>,
}

/// Reads what will be played in the next seconds from the disk: the sound card must never wait for it. Ends when it is dropped.
struct Ahead(Arc<AtomicBool>);

impl Ahead {
    fn new(sound: &Sound, s: &Arc<Shared>) -> Option<Ahead> {
        if !sound.ch.iter().any(|c| c.data.on_disk()) {
            return None;
        }
        let read = |sound: &Sound, at: usize| sound.ch.iter().for_each(|c| c.data.fetch(at.saturating_sub(TAPS)..at + sound.rate as usize * 20));
        read(sound, s.at());
        let over = Arc::new(AtomicBool::new(false));
        let (o, sound, s) = (over.clone(), sound.clone(), s.clone());
        std::thread::spawn(move || while !o.load(Relaxed) {
            read(&sound, s.at());
            // Repeating: the beginning is needed again.
            if s.again.load(Relaxed) {
                read(&sound, s.from.load(Relaxed));
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        });
        Some(Ahead(over))
    }
}
impl Drop for Ahead {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

impl Shared {
    pub fn set(&self, part: Range<usize>, again: bool, volume: f32, balance: f32, speed: f32) {
        self.from.store(part.start, Relaxed);
        self.to.store(part.end, Relaxed);
        self.again.store(again, Relaxed);
        self.left.store((volume * (1.0 - balance.max(0.0))).to_bits(), Relaxed);
        self.right.store((volume * (1.0 + balance.min(0.0))).to_bits(), Relaxed);
        self.speed.store(speed.to_bits(), Relaxed);
    }
    pub fn at(&self) -> usize {
        self.at.load(Relaxed)
    }
    pub fn start_at(&self, at: usize) {
        self.at.store(at, Relaxed);
    }
    pub fn jump(&self, to: usize) {
        self.at.store(to, Relaxed);
        self.jump.store(to + 1, Relaxed);
    }
}

fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(d: &cpal::Device, c: cpal::StreamConfig, mut r: Reader) -> Result<cpal::Stream, cpal::Error> {
    let n = c.channels as usize;
    let s = r.s.clone();
    d.build_output_stream(c, move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        for frame in data.chunks_mut(n) {
            let v = r.next();
            for (i, o) in frame.iter_mut().enumerate() {
                *o = T::from_sample(if n == 1 { (v[0] + v[1]) / 2.0 } else if i < 2 { v[i] } else { 0.0 });
            }
        }
    }, move |e: cpal::Error| {
        if !matches!(e.kind(), cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied) {
            s.lost.store(true, Relaxed);
        }
    }, None)
}

impl Player {
    pub fn start(sound: Sound, s: Arc<Shared>) -> Result<Player, String> {
        let bad = |e: cpal::Error| format!("The speakers do not answer: {e}");
        let d = cpal::default_host().default_output_device().ok_or("No speakers or headphones were found.")?;
        let c = d.default_output_config().map_err(bad)?;
        let format = c.sample_format();
        let c: cpal::StreamConfig = c.into();
        let ahead = Ahead::new(&sound, &s);
        let r = Reader::new(sound, s.clone(), c.sample_rate);
        let st = match format {
            cpal::SampleFormat::F32 => stream::<f32>(&d, c, r),
            cpal::SampleFormat::I16 => stream::<i16>(&d, c, r),
            cpal::SampleFormat::I32 => stream::<i32>(&d, c, r),
            cpal::SampleFormat::U16 => stream::<u16>(&d, c, r),
            f => return Err(format!("The speakers want a kind of sound that is not known here ({f}).")),
        }.map_err(bad)?;
        st.play().map_err(bad)?;
        Ok(Player { s, _stream: st, _ahead: ahead })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader(rate: u32, card: u32, f: f32, part: Range<usize>, again: bool) -> Reader {
        let s = Arc::new(Shared::default());
        s.set(part.clone(), again, 1.0, 0.0, 1.0);
        s.start_at(part.start);
        let mut r = Reader::new(Sound::new(rate, vec![(0..rate as usize).map(|i| (std::f32::consts::TAU * f * i as f32 / rate as f32).sin() * 0.5).collect()]), s, card);
        r.gain = [1.0; 2];
        r
    }
    #[test]
    fn other_card_rate_keeps_the_tone() {
        let mut r = reader(44100, 48000, 3000.0, 0..44100, false);
        let worst = (0..40000).map(|i| (r.next()[0] - (std::f32::consts::TAU * 3000.0 * i as f32 / 48000.0).sin() * 0.5).abs()).skip(50).fold(0.0, f32::max);
        assert!(worst < 0.004, "{worst}");
    }
    #[test]
    fn stops_repeats_and_jumps() {
        let mut r = reader(1000, 1000, 10.0, 100..200, false);
        let n = (0..500).take_while(|_| { r.next(); !r.s.over.load(Relaxed) }).count();
        assert_eq!((n, r.s.at()), (100, 200));
        let mut r = reader(1000, 1000, 10.0, 100..200, true);
        for _ in 0..250 { r.next(); }
        assert_eq!(r.s.at(), 150);
        r.s.jump(110);
        r.next();
        assert_eq!(r.s.at(), 111);
    }
}
