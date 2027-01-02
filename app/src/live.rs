//! What happens to a recording besides being recorded: settings, the live chain for the meters, and the work after Stop.
//! The untouched sound is always what is recorded; everything here works on a copy.

use crate::big::Maker;
use crate::fx::{self, Filter};
use crate::sound::{from_db, Sound};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Options {
    /// Hz; 0: off.
    pub low_cut: f32,
    pub hum: bool,
    /// 50 or 60.
    pub mains: u32,
    /// How much loud and quiet are evened out, 0 to 100.
    pub even: f32,
    pub limit: bool,
    /// By how many dB steady noise goes down; 0: off.
    pub noise: f32,
    /// Quieter between words, below `gate` dB.
    pub gate_on: bool,
    pub gate: f32,
    /// Softer "s" sounds, 0 to 100.
    pub hissing: f32,
    /// Bass, clearness, treble, dB.
    pub tone: [f32; 3],
    /// So many seconds before Record was pressed are kept; 0: none.
    pub before: f32,
    /// By how many dB the music goes down while someone speaks; 0: off.
    pub duck: f32,
    /// Waits for the first sound.
    pub wait: bool,
    /// The start must be louder than this, dB; 0: the program finds it.
    pub start_at: f32,
    /// Stops after so many quiet seconds; 0: never.
    pub silence: f32,
    /// Stops after so many minutes; 0: never.
    pub minutes: f32,
    /// A sound of its own for every song.
    pub split: bool,
    /// So many quiet seconds are a gap between songs.
    pub gap: f32,
    /// What is below counts as quiet, dB.
    pub quiet: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options { low_cut: 0.0, hum: false, mains: 50, even: 0.0, limit: false, noise: 0.0, gate_on: false, gate: -50.0, hissing: 0.0, tone: [0.0; 3], before: 0.0, duck: 0.0, wait: false, start_at: 0.0, silence: 0.0, minutes: 0.0, split: false, gap: 2.0, quiet: -40.0 }
    }
}

pub const PRESETS: [(&str, &str); 6] = [
    ("As it is", "Nothing is changed"), ("Voice", "One person: less rumble, noise and sharp s, even loudness, never too loud"), ("Interview", "Several people, near and far: stronger evening out"),
    ("Music", "Only protected against too loud moments"), ("Old record", "Starts with the music, stops after it, one sound for each song, no rumble or humming"), ("Cassette", "The same, made for tapes"),
];

impl Options {
    /// The ready-made choice with this name; the mains frequency stays as the user set it.
    pub fn preset(&self, name: &str) -> Options {
        let o = Options { mains: self.mains, ..Options::default() };
        let play = Options { hum: true, limit: true, wait: true, silence: 30.0, split: true, ..o.clone() };
        match name {
            "Voice" => Options { low_cut: 80.0, even: 50.0, limit: true, noise: 10.0, hissing: 40.0, ..o },
            "Interview" => Options { low_cut: 100.0, even: 75.0, limit: true, noise: 10.0, hissing: 30.0, ..o },
            "Music" => Options { limit: true, ..o },
            "Old record" => Options { low_cut: 30.0, ..play },
            "Cassette" => Options { low_cut: 40.0, gap: 3.0, ..play },
            _ => o,
        }
    }
    pub fn changes_sound(&self) -> bool {
        self.low_cut > 0.0 || self.hum || self.even > 0.0 || self.limit || self.noise > 0.0 || self.gate_on || self.hissing > 0.0 || self.tone != [0.0; 3] || self.duck > 0.0
    }
    pub fn automatic(&self) -> bool {
        self.wait || self.silence > 0.0 || self.minutes > 0.0
    }
}

/// 18 dB quieter in the pauses; not silent, which would sound unnatural.
struct Gate { open: f32, near: f32, hold: u32, stay: u32, fall: f32, up: f32, down: f32, now: f32 }

impl Gate {
    const LOW: f32 = 0.126;
    fn gain(&mut self, v: f32) -> f32 {
        self.near = v.max(self.near * self.fall);
        // It closes 4 dB lower than it opens, or it would flutter.
        let is = self.stay > 0;
        if self.near > if is { self.open * 0.63 } else { self.open } { self.stay = self.hold } else { self.stay = self.stay.saturating_sub(1) }
        self.now = if self.stay > 0 { (self.now + self.up).min(1.0) } else { (self.now * self.down).max(Self::LOW) };
        self.now
    }
}

/// Turns the top tones down for as long as they outweigh the rest: that is an "s".
struct SoftS { parts: [Filter; 2], s: [[[f64; 2]; 4]; 2], much: f32, all: f32, top: f32, fall: f32, cut: f32, ease: f32 }

impl SoftS {
    fn run(&mut self, v: [f32; 2]) -> [f32; 2] {
        // Low and high part, which together are the whole again.
        let [low, high] = self.parts;
        let [a, b] = [0, 1].map(|c| {
            let s = &mut self.s[c];
            let l = low.step(v[c] as f64, &mut s[0]);
            let h = high.step(v[c] as f64, &mut s[2]);
            (low.step(l, &mut s[1]) as f32, high.step(h, &mut s[3]) as f32)
        });
        let h = [a.1, b.1];
        self.all = v[0].abs().max(v[1].abs()).max(self.all * self.fall);
        self.top = h[0].abs().max(h[1].abs()).max(self.top * self.fall);
        let over = 20.0 * (self.top.max(1e-6) / self.all.max(1e-6)).log10() + 11.0;
        let want = if self.all < 0.002 { 0.0 } else { (over * 1.6).clamp(0.0, 16.0) * self.much };
        self.cut += (want - self.cut) * self.ease;
        let k = from_db(-self.cut);
        [a.0 + h[0] * k, b.0 + h[1] * k]
    }
}

/// The chain, block by block: the same result however the sound is cut into blocks.
pub struct Live {
    filters: Vec<(Filter, [[f64; 2]; 2])>,
    gate: Option<Gate>,
    soft_s: Option<SoftS>,
    /// Threshold, strength, attack, release, make-up.
    even: Option<[f32; 5]>,
    down: f32,
}

impl Live {
    pub fn new(o: &Options, rate: u32, hum: Option<f64>) -> Live {
        let r = rate as f64;
        let mut f = vec![];
        if o.low_cut > 0.0 {
            // Two together fall 24 dB per octave without a bump.
            f.extend([Filter::high_pass(r, o.low_cut as f64, 0.541), Filter::high_pass(r, o.low_cut as f64, 1.307)]);
        }
        if let Some(h) = hum {
            f.extend(fx::hum_filters(rate, h));
        }
        for (f0, i) in [(130.0, 0), (2500.0, 1), (7000.0, 2)] {
            let db = o.tone[i] as f64;
            if db != 0.0 && f0 < r * 0.4 {
                f.push(if i == 1 { Filter::bell(r, f0, 0.8, db) } else { Filter::shelf(r, f0, db, i == 2) });
            }
        }
        let k = o.even / 100.0;
        Live {
            gate: o.gate_on.then(|| Gate { open: from_db(o.gate), near: 0.0, hold: rate / 5, stay: 0, fall: fx::slow(15.0, rate), up: 500.0 / rate as f32, down: fx::slow(60.0, rate), now: Gate::LOW }),
            soft_s: (o.hissing > 0.0 && rate >= 16000).then(|| SoftS { parts: [Filter::low_pass(r, 5000.0, std::f64::consts::FRAC_1_SQRT_2), Filter::high_pass(r, 5000.0, std::f64::consts::FRAC_1_SQRT_2)], s: [[[0.0; 2]; 4]; 2], much: o.hissing / 100.0, all: 0.0, top: 0.0, fall: fx::slow(12.0, rate), cut: 0.0, ease: 1.0 - fx::slow(3.0, rate) }),
            filters: f.into_iter().map(|f| (f, [[0.0; 2]; 2])).collect(),
            even: (k > 0.0).then(|| [-26.0, 1.0 - 1.0 / (1.0 + 4.0 * k), fx::slow(8.0, rate), fx::slow(180.0, rate), from_db(9.0 * k)]),
            down: 0.0,
        }
    }
    pub fn run(&mut self, x: &mut [[f32; 2]]) {
        for (f, s) in &mut self.filters {
            for v in x.iter_mut() {
                for c in 0..2 {
                    v[c] = f.step(v[c] as f64, &mut s[c]) as f32;
                }
            }
        }
        if let Some(g) = &mut self.gate {
            for v in x.iter_mut() {
                let k = g.gain(v[0].abs().max(v[1].abs()));
                *v = [v[0] * k, v[1] * k];
            }
        }
        if let Some(s) = &mut self.soft_s {
            x.iter_mut().for_each(|v| *v = s.run(*v));
        }
        if let Some([from, much, quick, back, up]) = self.even {
            for v in x.iter_mut() {
                let over = 20.0 * v[0].abs().max(v[1].abs()).max(1e-6).log10() - from;
                // Bends softly over 6 dB.
                let down = much * if over <= -3.0 { 0.0 } else if over < 3.0 { (over + 3.0).powi(2) / 12.0 } else { over };
                let k = if down > self.down { quick } else { back };
                self.down = down + (self.down - down) * k;
                let g = from_db(-self.down) * up;
                *v = [v[0] * g, v[1] * g];
            }
        }
    }
}

/// How loud a tenth of a second is, without being fooled by a click: the middle one of ten short pieces.
pub fn loudness(x: &[[f32; 2]]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    let mut l: Vec<f32> = x.chunks(x.len().div_ceil(10)).map(|c| (c.iter().map(|v| (v[0] * v[0]).max(v[1] * v[1])).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let m = l.len() / 2;
    *l.select_nth_unstable_by(m, f32::total_cmp).1
}

fn frames(s: &Sound, r: Range<usize>) -> Vec<[f32; 2]> {
    let (a, b) = (&s.ch[0].data, &s.ch[s.ch.len().min(2) - 1].data);
    r.map(|i| [a[i], b[i]]).collect()
}

/// How loud every tenth of a second is.
pub fn loudnesses(s: &Sound) -> Vec<f32> {
    let step = (s.rate as usize / 10).max(1);
    (0..s.len()).step_by(step).map(|a| loudness(&frames(s, a..(a + step).min(s.len())))).collect()
}

/// The songs in a long recording: stretches with sound, with at least `gap` quiet seconds between them.
pub fn songs(s: &Sound, quiet: f32, gap: f32) -> Vec<Range<usize>> {
    songs_in(&loudnesses(s), s.len(), s.rate, quiet, gap)
}
pub fn songs_in(loud: &[f32], len: usize, rate: u32, quiet: f32, gap: f32) -> Vec<Range<usize>> {
    let rate = rate as usize;
    let step = (rate / 10).max(1);
    // In a soft recording the pauses are softer, too: at least 18 dB below its loud moments.
    let mut order = loud.to_vec();
    order.sort_by(f32::total_cmp);
    let border = from_db(quiet).min(order.get(order.len() * 9 / 10).copied().unwrap_or(0.0) * from_db(-18.0));
    let mut out: Vec<Range<usize>> = vec![];
    for (i, l) in loud.iter().enumerate() {
        let (a, b) = (i * step, ((i + 1) * step).min(len));
        if *l > border {
            match out.last_mut() {
                Some(l) if ((a - l.end) as f32) < gap * rate as f32 => l.end = b,
                _ => out.push(a..b),
            }
        }
    }
    // Less than two seconds is the needle or a button, not a song.
    out.retain(|r| r.len() > rate * 2);
    let (before, after) = (rate * 3 / 10, rate / 2);
    // With short pauses the lead of one song must not reach into the one before.
    let ends: Vec<usize> = std::iter::once(0).chain(out.iter().map(|r| r.end)).collect();
    let starts: Vec<usize> = out.iter().skip(1).map(|r| r.start).chain([len]).collect();
    out.into_iter().enumerate().map(|(i, r)| {
        let left = ends[i] + (r.start - ends[i]) / 2;
        let right = r.end + (starts[i] - r.end) / 2;
        r.start.saturating_sub(before).max(if i == 0 { 0 } else { left })..(r.end + after).min(if starts[i] == len { len } else { right })
    }).collect()
}

fn process(s: &Sound, room: Option<&Sound>, o: &Options, louder: bool) -> Sound {
    let cleaned;
    let mut s = s;
    if o.noise > 0.0 {
        let mut ch: Vec<Vec<f32>> = s.ch.iter().map(|c| c.data.to_vec()).collect();
        fx::clean(&mut ch, s, room, o.noise);
        cleaned = Sound { marks: s.marks.clone(), ..Sound::new(s.rate, ch) };
        s = &cleaned;
    }
    let hum = if o.hum { fx::where_it_hums(s, o.mains as f64) } else { None };
    let mut live = Live::new(o, s.rate, hum);
    let n = s.ch.len().min(2);
    let mut run = |to: &mut dyn FnMut(usize, &mut dyn Iterator<Item = f32>)| for a in (0..s.len()).step_by(65536) {
        let mut x = frames(s, a..(a + 65536).min(s.len()));
        live.run(&mut x);
        (0..n).for_each(|c| to(c, &mut x.iter().map(|v| v[c])));
    };
    if !o.limit && !louder {
        let mut ch: Vec<Maker> = (0..n).map(|_| Maker::new(s.len())).collect();
        run(&mut |c, x| ch[c].add_each(x));
        return Sound { ch: ch.into_iter().map(Maker::done).collect(), marks: s.marks.clone(), ..Sound::new(s.rate, vec![]) };
    }
    let mut ch = vec![Vec::with_capacity(s.len()); n];
    run(&mut |c, x| ch[c].extend(x));
    fx::limit(&mut ch, s.rate, from_db(-1.0));
    Sound { marks: s.marks.clone(), ..Sound::new(s.rate, ch) }
}

/// One finished sound of a recording.
pub struct Made {
    pub name: String,
    pub raw: Sound,
    /// With everything the user has chosen; None: nothing was to be done.
    pub done: Option<Sound>,
    /// Which sources are in it.
    pub from: Vec<usize>,
}

/// How loud the music may be, for every hundredth of a second: down while one of these microphones hears somebody.
fn speaking(mics: &[&Sound], db: f32) -> Vec<f32> {
    let n = mics.iter().map(|s| (s.seconds(s.len()) * 100.0).ceil() as usize).max().unwrap_or(0);
    let mut on = vec![false; n];
    for s in mics {
        let step = (s.rate as usize / 100).max(1);
        let l: Vec<f32> = (0..s.len()).step_by(step).map(|a| { let f = frames(s, a..(a + step).min(s.len())); (f.iter().map(|v| (v[0] * v[0]).max(v[1] * v[1])).sum::<f32>() / f.len() as f32).sqrt() }).collect();
        let mut order = l.clone();
        order.sort_by(f32::total_cmp);
        // Well above the noise of the room.
        let border = (order.get(order.len() / 5).copied().unwrap_or(0.0) * 4.0).clamp(0.004, 0.06);
        for (i, w) in l.windows(6).enumerate() {
            // Six in a row are no click. Down a quarter of a second before, up again 0.7 seconds after.
            if w.iter().filter(|v| **v > border).count() >= 5 {
                on[i.saturating_sub(25)..(i + 76).min(n)].fill(true);
            }
        }
    }
    let mut now = 0.0f32;
    on.iter().map(|on| {
        let want = if *on { db } else { 0.0 };
        now += (want - now) * if want > now { 0.08 } else { 0.03 };
        from_db(-now)
    }).collect()
}

/// What came from one source.
pub struct Track {
    pub name: String,
    pub sound: Sound,
    /// dB.
    pub gain: f32,
    /// A microphone: what comes from it may be someone speaking.
    pub mic: bool,
    /// A moment without speech or music, if it was learned.
    pub room: Option<Sound>,
}

/// Every sample by itself; the first number is its place.
pub fn each(s: &Sound, f: impl Fn(usize, f32) -> f32) -> Sound {
    let ch = s.ch.iter().map(|c| { let mut m = Maker::new(s.len()); m.add_each(c.data.iter().enumerate().map(|(i, v)| f(i, *v))); m.done() }).collect();
    Sound { ch, ..Sound::new(s.rate, vec![]) }
}

pub fn finish(list: Vec<Track>, o: &Options, separate: bool, marks: &[f64]) -> Option<Vec<Made>> {
    let up = |s: &Sound, db: f32| if db == 0.0 { s.clone() } else { each(s, |_, v| v * from_db(db)) };
    let mark = |mut s: Sound| { s.marks = std::sync::Arc::new(marks.iter().map(|t| (t * s.rate as f64) as usize).filter(|m| *m < s.len()).map(crate::sound::Mark::new).collect()); s };
    let mut levels: Vec<Sound> = list.iter().map(|t| up(&t.sound, t.gain)).collect();
    let duck = o.duck > 0.0 && list.iter().any(|t| t.mic) && list.iter().any(|t| !t.mic);
    if duck {
        let down = speaking(&list.iter().zip(&levels).filter(|t| t.0.mic).map(|t| t.1).collect::<Vec<_>>(), o.duck);
        for (_, l) in list.iter().zip(levels.iter_mut()).filter(|t| !t.0.mic) {
            // Ten steps in a tenth of a second, and a straight line between them.
            let at = |i: usize| { let t = i as f32 * 100.0 / l.rate as f32; let k = t as usize; let g = |k: usize| down.get(k).copied().unwrap_or(1.0); g(k) + (g(k + 1) - g(k)) * t.fract() };
            *l = each(l, |i, v| v * at(i));
        }
    }
    let any = duck || list.iter().any(|l| l.gain != 0.0);
    // Name, untouched, with the chosen levels, the room with the same levels, sources.
    #[allow(clippy::type_complexity)]
    let sets: Vec<(String, Sound, Sound, Option<Sound>, Vec<usize>)> = if separate || list.len() == 1 {
        let one = list.len() == 1;
        list.into_iter().enumerate().map(|(i, t)| { let l = levels[i].clone(); (if one { "Recording".into() } else { t.name }, t.sound, l, t.room.map(|r| up(&r, t.gain)), vec![i]) }).collect()
    } else {
        let with: Vec<(String, Sound)> = list.iter().zip(levels).map(|(t, l)| (t.name.clone(), l)).collect();
        // Only if it was learned for all of them.
        let rooms: Option<Vec<(String, Sound)>> = list.iter().map(|t| Some((String::new(), up(t.room.as_ref()?, t.gain)))).collect();
        let room = rooms.and_then(|r| crate::record::mix(&r));
        let plain: Vec<(String, Sound)> = list.into_iter().map(|t| (t.name, t.sound)).collect();
        let all = (0..plain.len()).collect();
        let raw = crate::record::mix(&plain)?;
        vec![("Recording".into(), raw.clone(), if any { crate::record::mix(&with)? } else { raw }, room, all)]
    };
    let mut out = vec![];
    for (name, raw, level, room, from) in sets {
        let (raw, level) = (mark(raw), mark(level));
        let done = (any || o.changes_sound()).then(|| process(&level, room.as_ref(), o, any));
        let parts = if o.split { songs(&level, o.quiet, o.gap) } else { vec![] };
        if parts.len() < 2 {
            out.push(Made { name, raw, done, from });
        } else {
            for (i, r) in parts.into_iter().enumerate() {
                out.push(Made { name: format!("{name}, part {}", i + 1), raw: raw.part(r.clone()), done: done.as_ref().map(|d| d.part(r)), from: from.clone() });
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const R: u32 = 8000;
    fn tone(f: f32, k: f32, secs: f32) -> Vec<f32> {
        (0..(secs * R as f32) as usize).map(|i| (std::f32::consts::TAU * f * i as f32 / R as f32).sin() * k).collect()
    }
    fn track(name: &str, sound: Sound, gain: f32) -> Track {
        Track { name: name.into(), sound, gain, mic: true, room: None }
    }
    fn top(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    #[test]
    fn blocks_do_not_matter() {
        let o = Options { low_cut: 80.0, even: 60.0, gate_on: true, gate: -30.0, hissing: 60.0, tone: [3.0, -2.0, 4.0], ..Options::default() };
        let s = crate::sound::demo(2.0);
        let mut a = frames(&s, 0..s.len());
        let mut b = a.clone();
        Live::new(&o, s.rate, Some(50.0)).run(&mut a);
        let mut l = Live::new(&o, s.rate, Some(50.0));
        b.chunks_mut(441).for_each(|c| l.run(c));
        assert_eq!(a, b);
    }
    #[test]
    fn voice_is_even_and_the_raw_sound_stays() {
        // Rumble of 25 Hz, a loud and a quiet speaker.
        let x: Vec<f32> = [tone(300.0, 0.5, 3.0), tone(300.0, 0.05, 3.0)].concat().iter().zip(tone(25.0, 0.2, 6.0)).map(|(a, b)| a + b).collect();
        let s = Sound::new(R, vec![x.clone()]);
        let m = finish(vec![track("Mic", s, 0.0)], &Options { noise: 0.0, ..Options::default().preset("Voice") }, false, &[1.0, 99.0]).unwrap();
        assert_eq!((m.len(), &**m[0].raw.ch[0].data), (1, &x[..]));
        assert_eq!(*m[0].raw.marks, [8000]);
        let d = &m[0].done.as_ref().unwrap().ch[0].data;
        let (l, q) = (top(&d[16000..23000]), top(&d[40000..47000]));
        eprintln!("loud {l:.3}, quiet {q:.3}");
        // Before: 0.5 to 0.05 is 10 to 1.
        assert!(l / q < 4.5 && l <= from_db(-1.0));
        let still = finish(vec![track("Mic", Sound::new(R, vec![tone(25.0, 0.2, 4.0)]), 0.0)], &Options { low_cut: 80.0, ..Options::default() }, false, &[]).unwrap();
        assert!(top(&still[0].done.as_ref().unwrap().ch[0].data[16000..]) < 0.004);
        // Nothing chosen: nothing done.
        assert!(finish(vec![track("Mic", Sound::new(R, vec![x]), 0.0)], &Options::default(), false, &[]).unwrap()[0].done.is_none());
    }
    #[test]
    fn pauses_become_quieter_and_words_stay() {
        let x = [vec![0.004; R as usize], tone(300.0, 0.3, 1.0), vec![0.004; R as usize * 2]].concat();
        let mut f: Vec<[f32; 2]> = x.iter().map(|v| [*v; 2]).collect();
        Live::new(&Options { gate_on: true, gate: -40.0, ..Options::default() }, R, None).run(&mut f);
        assert!(f[4000][0] < 0.0006 && f[30000][0] < 0.0006);
        // Open after two thousandths of a second.
        assert!((8000 + 40..16000).all(|i| (f[i][0] - x[i]).abs() < 1e-6));
    }
    #[test]
    fn only_the_s_becomes_softer() {
        let rate = 44100;
        let run = |hz: f32| {
            let mut f: Vec<[f32; 2]> = (0..rate).map(|i| [(std::f32::consts::TAU * hz * i as f32 / rate as f32).sin() * 0.2; 2]).collect();
            Live::new(&Options { hissing: 60.0, ..Options::default() }, rate, None).run(&mut f);
            f[10000..].iter().fold(0f32, |m, v| m.max(v[0].abs())) / 0.2
        };
        eprintln!("s: vowel {:.3}, s {:.3}", run(400.0), run(7500.0));
        assert!(run(400.0) > 0.99 && run(1500.0) > 0.99 && run(7500.0) < 0.5);
    }
    #[test]
    fn the_room_is_learned_beforehand() {
        let rate = 44100;
        let mut r = 5u32;
        let mut hiss = |n: usize| (0..n).map(|_| { r ^= r << 13; r ^= r >> 17; r ^= r << 5; (r as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.02 }).collect::<Vec<f32>>();
        // Somebody speaks without any pause: only the room can tell what is noise. The level is doubled for both.
        let x: Vec<f32> = hiss(rate * 4).iter().enumerate().map(|(i, h)| h + (i as f32 * 0.03).sin() * 0.2).collect();
        let room = Sound::new(rate as u32, vec![hiss(rate * 3)]);
        let t = Track { name: "m".into(), sound: Sound::new(rate as u32, vec![x]), gain: 6.0, mic: true, room: Some(room) };
        let m = finish(vec![t], &Options { noise: 14.0, ..Options::default() }, false, &[]).unwrap();
        let d = &m[0].done.as_ref().unwrap().ch[0].data;
        let rest = (rate..rate * 3).map(|i| (d[i] - (i as f32 * 0.03).sin() * 0.2 * from_db(6.0)).powi(2)).sum::<f32>() / (rate * 2) as f32;
        let was = (0.02 * from_db(6.0)).powi(2) / 3.0;
        let less = 10.0 * (rest / was).log10();
        eprintln!("room: noise {less:.1} dB");
        assert!(less < -9.0);
        // The same without the room, and no quiet moment: better nothing than half a voice.
        let x: Vec<f32> = (0..rate * 4).map(|i| (i as f32 * 0.03).sin() * 0.2).collect();
        let m = finish(vec![track("m", Sound::new(rate as u32, vec![x.clone()]), 0.0)], &Options { noise: 14.0, ..Options::default() }, false, &[]).unwrap();
        assert_eq!(*m[0].done.as_ref().unwrap().ch[0].data, x);
    }
    #[test]
    fn music_goes_down_for_the_speaker() {
        // Somebody speaks from 3 to 5 seconds; a click at 7.
        let mic: Vec<f32> = (0..R as usize * 10).map(|i| { let t = i as f32 / R as f32; (t * 1500.0).sin() * if (3.0..5.0).contains(&t) { 0.3 } else if (7.0..7.01).contains(&t) { 0.9 } else { 0.001 } }).collect();
        let list = || vec![track("Mic", Sound::new(R, vec![mic.clone()]), 0.0), Track { mic: false, ..track("Music", Sound::new(16000, vec![vec![0.2; 160_000]; 2]), 0.0) }];
        let m = finish(list(), &Options { duck: 12.0, ..Options::default() }, true, &[]).unwrap();
        let d = &m[1].done.as_ref().unwrap().ch[0].data;
        let at = |t: f32| 20.0 * (d[(t * 16000.0) as usize] / 0.2).log10();
        eprintln!("duck: {:?}", [1.0, 2.5, 3.0, 4.0, 5.3, 6.5, 7.1, 9.0].map(at));
        assert!(at(2.5).abs() < 0.1 && at(3.0) < -7.0 && at(4.0) < -11.5 && at(5.3) < -11.0 && at(7.1) > -1.5 && at(9.0) > -0.1);
        // The untouched sound stays untouched, and without music nothing happens.
        assert!(m[1].raw.ch[0].data.iter().all(|v| *v == 0.2));
        assert!(finish(list().drain(..1).collect(), &Options { duck: 12.0, ..Options::default() }, true, &[]).unwrap()[0].raw.len() == 80000);
    }
    #[test]
    fn levels_and_separate_sounds() {
        let l = || vec![track("a", Sound::new(R, vec![tone(300.0, 0.1, 1.0)]), 6.0), track("b", Sound::new(R, vec![tone(900.0, 0.8, 1.0); 2]), 12.0)];
        let m = finish(l(), &Options::default(), true, &[]).unwrap();
        assert_eq!((m[0].name.as_str(), m[1].from[0]), ("a", 1));
        assert!((top(&m[0].done.as_ref().unwrap().ch[0].data) - 0.1995).abs() < 0.003);
        // Too much level: the limiter catches it.
        assert!(top(&m[1].done.as_ref().unwrap().ch[0].data) <= from_db(-1.0) + 1e-6);
        assert_eq!(finish(l(), &Options::default(), false, &[]).unwrap().len(), 1);
    }
    #[test]
    fn songs_are_found() {
        let hiss: Vec<f32> = (0..R as usize * 30).map(|i| ((i * 7919 % 1000) as f32 / 500.0 - 1.0) * 0.004).collect();
        // Songs from 2 to 10 and 13 to 25 seconds, the second with a pause of one second; clicks in the gaps.
        let x: Vec<f32> = hiss.iter().enumerate().map(|(i, h)| {
            let t = i as f32 / R as f32;
            let on = (2.0..10.0).contains(&t) || (13.0..18.0).contains(&t) || (19.0..25.0).contains(&t);
            h + if on { (t * 2000.0).sin() * 0.3 } else if i % 4000 < 3 { 0.7 } else { 0.0 }
        }).collect();
        let s = Sound::new(R, vec![x]);
        let l = songs(&s, -40.0, 2.0);
        assert_eq!(l.len(), 2, "{l:?}");
        let secs = |i: usize| i as f32 / R as f32;
        assert!((secs(l[0].start) - 1.7).abs() < 0.15 && (secs(l[0].end) - 10.5).abs() < 0.15 && (secs(l[1].start) - 12.7).abs() < 0.15 && (secs(l[1].end) - 25.5).abs() < 0.15);
        let m = finish(vec![track("Line", s, 0.0)], &Options { split: true, ..Options::default() }, false, &[14.0]).unwrap();
        assert_eq!((m.len(), m[1].name.as_str(), m[1].raw.marks.len(), m[0].raw.marks.len()), (2, "Recording, part 2", 1, 0));
    }
}
