//! A sound in memory, the picture data for drawing it, and the plain edits (cut, paste, fades, louder).

use crate::big::{Maker, Samples};
use crate::tags::Tags;
use std::ops::Range;
use std::sync::Arc;

/// Samples per step of the coarse picture data.
pub const BLOCK: usize = 256;

#[derive(Clone)]
pub struct Channel {
    pub data: Arc<Samples>,
    /// Lowest and highest sample of every BLOCK samples.
    peaks: Arc<Vec<(f32, f32)>>,
}

pub fn low_high(s: &[f32]) -> (f32, f32) {
    s.iter().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)))
}

impl Channel {
    pub fn new(data: Vec<f32>) -> Channel {
        Maker::of(data)
    }
    pub fn shared(data: Arc<Samples>) -> Channel {
        let peaks = data.chunks(BLOCK).map(low_high).collect();
        Channel { data, peaks: Arc::new(peaks) }
    }
    pub fn ready(data: Arc<Samples>, peaks: Arc<Vec<(f32, f32)>>) -> Channel {
        Channel { data, peaks }
    }
    /// These stretches, one after the other.
    pub fn joined(parts: &[&[f32]]) -> Channel {
        let mut m = Maker::new(parts.iter().map(|p| p.len()).sum());
        parts.iter().for_each(|p| m.add(p));
        m.done()
    }
    /// Lowest and highest value in a stretch: exact for short stretches, from the coarse data for long ones.
    pub fn range(&self, r: Range<usize>) -> Option<(f32, f32)> {
        let r = r.start.min(self.data.len())..r.end.min(self.data.len());
        if r.is_empty() {
            return None;
        }
        Some(if r.len() < BLOCK * 4 {
            low_high(&self.data[r])
        } else {
            self.peaks[r.start / BLOCK..r.end.div_ceil(BLOCK).min(self.peaks.len())].iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.0), h.max(p.1)))
        })
    }
}

#[derive(Clone)]
pub struct Sound {
    pub rate: u32,
    pub ch: Vec<Channel>,
    /// Title, artist and so on: they stay with the sound through every change.
    pub tags: Arc<Tags>,
    /// Places the user marked, in order.
    pub marks: Arc<Vec<Mark>>,
}

/// A place the user marked. Without a name it is called by its number.
#[derive(Clone, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Mark {
    pub at: usize,
    pub name: String,
}
impl Mark {
    pub fn new(at: usize) -> Mark {
        Mark { at, name: String::new() }
    }
    fn to(&self, at: usize) -> Mark {
        Mark { at, name: self.name.clone() }
    }
}
#[cfg(test)]
impl PartialEq<usize> for Mark {
    fn eq(&self, at: &usize) -> bool {
        self.at == *at && self.name.is_empty()
    }
}

impl Sound {
    pub fn new(rate: u32, ch: Vec<Vec<f32>>) -> Sound {
        Sound { rate, ch: ch.into_iter().map(Channel::new).collect(), tags: Default::default(), marks: Default::default() }
    }
    pub fn len(&self) -> usize {
        self.ch.first().map_or(0, |c| c.data.len())
    }
    /// The markers as files hold them: seconds and names.
    pub fn places(&self) -> Vec<(f64, String)> {
        self.marks.iter().map(|m| (self.seconds(m.at), m.name.clone())).collect()
    }
    pub fn seconds(&self, samples: usize) -> f64 {
        samples as f64 / self.rate as f64
    }
    /// So long that working on it takes a noticeable while.
    pub fn large(&self) -> bool {
        self.len() * self.ch.len() > 20_000_000
    }
    #[cfg(test)]
    fn map(&self, f: impl Fn(&[f32]) -> Vec<f32>) -> Sound {
        Sound { ch: self.ch.iter().map(|c| Channel::new(f(&c.data))).collect(), ..self.clone() }
    }
    /// One channel: the middle of all. More: missing ones are copied, surplus ones mixed in.
    pub fn in_channels(&self, n: usize) -> Sound {
        let now = self.ch.len();
        if n == now {
            return self.clone();
        }
        let mean = |of: &[usize]| {
            let mut m = Maker::new(self.len());
            let of: Vec<&[f32]> = of.iter().map(|c| &self.ch[*c].data[..]).collect();
            m.add_each((0..self.len()).map(|i| of.iter().map(|c| c[i]).sum::<f32>() / of.len() as f32));
            m.done()
        };
        let ch = (0..n).map(|c| match () {
            _ if n == 1 => mean(&(0..now).collect::<Vec<_>>()),
            _ if now < n => self.ch[c.min(now - 1)].clone(),
            _ => mean(&(c..now).step_by(n).collect::<Vec<_>>()),
        });
        Sound { ch: ch.collect(), ..self.clone() }
    }
    /// The same sound at another rate, with a long, steep filter.
    pub fn at_rate(&self, rate: u32) -> Sound {
        if rate == self.rate || rate == 0 {
            return self.clone();
        }
        const HALF: usize = 48;
        const FINE: usize = 512;
        // Going down, everything the new rate cannot hold is filtered away.
        let cut = (rate as f64 / self.rate as f64).min(1.0) * 0.96;
        let bessel = |x: f64| (1..40).fold((1.0, 1.0), |(sum, t), k| { let t = t * (x / 2.0 / k as f64).powi(2); (sum + t, t) }).0;
        let table: Vec<f32> = (0..=HALF * FINE + 1).map(|i| {
            let x = i as f64 / FINE as f64;
            let w = bessel(9.0 * (1.0 - (x / HALF as f64).powi(2)).max(0.0).sqrt()) / bessel(9.0);
            let y = std::f64::consts::PI * x;
            (w * if i == 0 { 1.0 } else { y.sin() / y } * cut) as f32
        }).collect();
        let len = (self.len() as u64 * rate as u64).div_ceil(self.rate as u64) as usize;
        let reach = HALF as f64 / cut;
        let one = |d: &[f32], from: usize, to: &mut [f32]| for (k, o) in to.iter_mut().enumerate() {
            let at = (from + k) as f64 * self.rate as f64 / rate as f64;
            let first = (at - reach).ceil().max(0.0) as usize;
            let last = ((at + reach).floor() as usize).min(d.len() - 1);
            let mut sum = 0.0;
            for (j, v) in d.iter().enumerate().take(last + 1).skip(first) {
                let x = (j as f64 - at).abs() * cut * FINE as f64;
                let i = x as usize;
                let f = (x - i as f64) as f32;
                sum += v * (table[i] + (table[i + 1] - table[i]) * f);
            }
            *o = sum;
        };
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
        let ch = self.ch.iter().map(|c| {
            let mut m = Maker::new(len);
            for from in (0..len).step_by(1 << 22) {
                let mut out = vec![0.0; (len - from).min(1 << 22)];
                let size = out.len().div_ceil(threads).max(1);
                std::thread::scope(|s| for (i, part) in out.chunks_mut(size).enumerate() {
                    let one = &one;
                    s.spawn(move || one(&c.data, from + i * size, part));
                });
                m.add(&out);
            }
            m.done()
        });
        let marks = self.marks.iter().map(|m| m.to((m.at as u64 * rate as u64 / self.rate as u64) as usize)).collect();
        Sound { rate, ch: ch.collect(), tags: self.tags.clone(), marks: Arc::new(marks) }
    }
    pub fn part(&self, r: Range<usize>) -> Sound {
        let marks = self.marks.iter().filter(|m| r.contains(&m.at)).map(|m| m.to(m.at - r.start)).collect();
        Sound { marks: Arc::new(marks), ch: self.ch.iter().map(|c| if r == (0..self.len()) { c.clone() } else { Channel::joined(&[&c.data[r.clone()]]) }).collect(), ..self.clone() }
    }
    pub fn without(&self, r: Range<usize>) -> Sound {
        let marks = self.marks.iter().filter(|m| !r.contains(&m.at)).map(|m| m.to(if m.at >= r.end { m.at - r.len() } else { m.at })).collect();
        Sound { marks: Arc::new(marks), ch: self.ch.iter().map(|c| Channel::joined(&[&c.data[..r.start], &c.data[r.end..]])).collect(), ..self.clone() }
    }
    /// Puts `other` in place of `r` (an empty stretch: puts it between). A missing channel is filled from the first one.
    pub fn with(&self, r: Range<usize>, other: &Sound) -> Sound {
        let ch = self.ch.iter().enumerate().map(|(i, c)| {
            let o = other.ch.get(i).or(other.ch.first());
            match o {
                // All of it is replaced.
                Some(o) if r == (0..self.len()) => o.clone(),
                _ => Channel::joined(&[&c.data[..r.start], o.map_or(&[][..], |o| &o.data[..]), &c.data[r.end..]]),
            }
        });
        let old = self.marks.iter();
        let marks = old.clone().filter(|m| m.at < r.start).cloned().chain(other.marks.iter().map(|m| m.to(m.at + r.start))).chain(old.filter(|m| m.at >= r.end).map(|m| m.to(m.at - r.len() + other.len()))).collect();
        Sound { ch: ch.collect(), marks: Arc::new(marks), ..self.clone() }
    }
    /// Changes the samples in `r`: `f` gets the sample and its place in the stretch, 0 to 1.
    #[cfg(test)]
    pub fn shaped(&self, r: Range<usize>, f: impl Fn(f32, f32) -> f32) -> Sound {
        let n = r.len().saturating_sub(1).max(1) as f32;
        self.map(|d| {
            let mut d = d.to_vec();
            for (i, v) in d[r.clone()].iter_mut().enumerate() {
                *v = f(*v, i as f32 / n);
            }
            d
        })
    }
    pub fn loudest(&self, r: Range<usize>) -> f32 {
        self.ch.iter().filter_map(|c| c.range(r.clone())).fold(0.0, |m, (l, h)| m.max(-l).max(h))
    }
}

pub fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// A made-up piece of music for trying the window and for the tests.
pub fn demo(seconds: f32) -> Sound {
    let rate = 44100u32;
    let n = (seconds * rate as f32) as usize;
    let mut noise = 0x1234_5678u32;
    let mut rnd = move || {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        noise as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let chords = [[110.0, 220.0, 277.2, 329.6], [98.0, 196.0, 246.9, 293.7], [87.3, 174.6, 220.0, 261.6], [82.4, 164.8, 207.7, 246.9]];
    let (mut l, mut r) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let mut hiss = 0.0f32;
    for i in 0..n {
        let t = i as f32 / rate as f32;
        let whole = t / seconds;
        // Quiet start, a build-up, a break, a big end, fading out.
        let shape = [(0.0, 0.05), (0.12, 0.18), (0.3, 0.5), (0.42, 0.95), (0.55, 0.8), (0.6, 0.25), (0.66, 0.9), (0.84, 0.85), (0.93, 0.2), (1.0, 0.0)];
        let k = shape.windows(2).find(|w| whole <= w[1].0).unwrap_or(&shape[8..10]);
        let loud = k[0].1 + (k[1].1 - k[0].1) * ((whole - k[0].0) / (k[1].0 - k[0].0));
        let c = &chords[(t / 2.0) as usize % 4];
        let beat = (t * 2.0).fract();
        let tone = |f: f32, d: f32| (std::f32::consts::TAU * f * t + d).sin() + 0.4 * (std::f32::consts::TAU * 2.0 * f * t).sin() + 0.2 * (std::f32::consts::TAU * 5.0 * f * t).sin();
        let bass = tone(c[0], 0.0) * 0.28;
        let kick = (std::f32::consts::TAU * 55.0 * beat).sin() * (-beat * 9.0).exp() * 0.6;
        let snare = rnd() * (-(t + 0.25).rem_euclid(0.5) * 22.0).exp() * 0.35;
        hiss = hiss * 0.6 + rnd() * 0.4;
        let pluck = (-beat * 3.0).exp() * 0.8 + 0.2;
        l.push((loud * (bass + kick + snare + pluck * 0.22 * (tone(c[1], 0.0) + 0.5 * tone(c[2], 1.0))) + hiss * 0.012).clamp(-1.0, 1.0));
        r.push((loud * (bass + kick + snare * 0.8 + pluck * 0.24 * (tone(c[3], 0.5) + 0.4 * tone(c[1], 2.0))) + hiss * 0.012).clamp(-1.0, 1.0));
    }
    Sound::new(rate, vec![l, r])
}

/// Strength of the frequencies in a stretch, in dB, for `bars` bars from 40 Hz to 18 kHz.
pub fn spectrum(data: &[f32], rate: u32, bars: usize) -> Vec<f32> {
    const N: usize = 2048;
    let mut re = [0f32; N];
    let mut im = [0f32; N];
    for (i, v) in data.iter().take(N).enumerate() {
        let window = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos();
        re[(i as u32).reverse_bits() as usize >> (32 - N.trailing_zeros())] = v * window;
    }
    let mut size = 2;
    while size <= N {
        let step = -std::f32::consts::TAU / size as f32;
        for start in (0..N).step_by(size) {
            for k in 0..size / 2 {
                let (s, c) = (step * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + size / 2);
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                re[a] += x;
                im[a] += y;
            }
        }
        size *= 2;
    }
    let edge = |i: usize| (40.0 * 450f32.powf(i as f32 / bars as f32) * N as f32 / rate as f32) as usize;
    (0..bars).map(|b| {
        let (a, z) = (edge(b).max(1), edge(b + 1).min(N / 2 - 1));
        // Higher than a low sample rate can hold.
        if a >= N / 2 {
            return -120.0;
        }
        let top = (a..=z.max(a)).map(|i| re[i].hypot(im[i])).fold(0.0, f32::max) / (N as f32 / 4.0);
        20.0 * top.max(1e-6).log10()
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Sound {
        Sound::new(100, vec![(0..10).map(|v| v as f32 / 10.0).collect(), vec![0.5; 10]])
    }
    #[test]
    fn other_rates_and_channels() {
        let wave = |hz: f32, rate: u32| -> Vec<f32> { (0..rate).map(|i| (std::f64::consts::TAU * hz as f64 * i as f64 / rate as f64).sin() as f32 * 0.5).collect() };
        for (a, b) in [(44100, 48000), (48000, 44100), (96000, 44100), (8000, 48000), (48000, 8000)] {
            let s = Sound::new(a, vec![wave(1000.0, a)]).at_rate(b);
            assert_eq!((s.rate, s.len()), (b, b as usize));
            let worst = s.ch[0].data.iter().zip(wave(1000.0, b)).skip(b as usize / 10).take(b as usize * 8 / 10).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
            assert!(worst < 5e-5, "{a} to {b}: {worst}");
        }
        // 5000 Hz does not fit into 8000 samples a second: it must vanish, not come back as another tone.
        assert!(Sound::new(48000, vec![wave(5000.0, 48000)]).at_rate(8000).loudest(800..7200) < 5e-5);
        let s = Sound::new(8000, vec![vec![0.2; 10], vec![0.4; 10]]);
        assert!((s.in_channels(1).ch[0].data[3] - 0.3).abs() < 1e-6);
        assert_eq!(s.in_channels(1).in_channels(2).ch.len(), 2);
    }
    #[test]
    fn edits() {
        let a = s();
        assert_eq!(&*a.part(2..4).ch[0].data, &[0.2, 0.3]);
        assert_eq!(a.without(2..9).ch[0].data.len(), 3);
        // Cutting a part out and putting it back gives the same sound.
        let back = a.without(2..5).with(2..2, &a.part(2..5));
        assert_eq!(back.ch[0].data, a.ch[0].data);
        assert_eq!(back.ch[1].data, a.ch[1].data);
        let f = a.shaped(0..10, |v, k| v * k);
        assert_eq!((f.ch[1].data[0], f.ch[1].data[9]), (0.0, 0.5));
        assert_eq!(a.loudest(0..10), 0.9);
    }
    #[test]
    fn markers_stay_with_their_sound() {
        let a = Sound { marks: Arc::new([1, 4, 8].map(Mark::new).to_vec()), ..s() };
        assert_eq!(*a.without(2..6).marks, [1, 4]);
        assert_eq!(*a.part(3..9).marks, [1, 5]);
        assert_eq!(*a.with(2..2, &a.part(0..3)).marks, [1, 3, 7, 11]);
        assert_eq!(*a.at_rate(200).marks, [2, 8, 16]);
    }
    #[test]
    fn coarse_picture_matches_samples() {
        let d = demo(1.0);
        let (l, h) = d.ch[0].range(0..d.len()).unwrap();
        assert_eq!((l, h), low_high(&d.ch[0].data));
    }
    #[test]
    fn spectrum_of_low_rates() {
        assert!([4000, 8000, 11025, 192_000].iter().all(|r| spectrum(&[0.1; 2048], *r, 28).len() == 28));
    }
    #[test]
    fn spectrum_finds_a_tone() {
        let tone: Vec<f32> = (0..2048).map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / 44100.0).sin()).collect();
        let v = spectrum(&tone, 44100, 30);
        let top = (0..30).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap();
        let f = |i: usize| 40.0 * 450f32.powf(i as f32 / 30.0);
        assert!(f(top) <= 1040.0 && f(top + 1) >= 960.0, "{top}");
        assert!(v[top].abs() < 2.0, "{}", v[top]);
    }
}
