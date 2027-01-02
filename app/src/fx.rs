//! What the effects do to the samples. Everything here is our own code; nothing is played or shown.

use crate::big::Maker;
use crate::effects::Kind;
use crate::files::Progress;
use crate::sound::{from_db, Channel, Sound};
use std::f64::consts::{PI, TAU};
use std::ops::Range;
use std::sync::atomic::Ordering::Relaxed;

type Many = Vec<Vec<f32>>;

/// The new sound for a stretch.
pub struct Out {
    pub new: Many,
    /// What rings on after the stretch and is added to whatever follows.
    pub tail: Many,
    /// What the user should know: how many clicks, which humming.
    pub note: String,
}

/// A share of the whole work, for the progress bar. Fails when the user pressed Stop.
#[derive(Clone, Copy)]
struct Way<'a> { p: &'a Progress, from: f32, to: f32 }

impl<'a> Way<'a> {
    fn at(&self, x: f32) -> Result<(), String> {
        self.p.done.store(((self.from + (self.to - self.from) * x.clamp(0.0, 1.0)) * 1000.0).clamp(1.0, 999.0) as u32, Relaxed);
        if self.p.cancel.load(Relaxed) { Err(String::new()) } else { Ok(()) }
    }
    fn part(&self, a: f32, b: f32) -> Way<'a> {
        let w = self.to - self.from;
        Way { p: self.p, from: self.from + w * a, to: self.from + w * b }
    }
}

/// Effects that need the moments before and after the stretch, and whose edges are blended.
fn wide(k: Kind) -> bool {
    use Kind::*;
    matches!(k, Hiss | Hum | Clicks | Restore | Voice | Equalizer | Compressor | Limiter | Gate | NoVoice | SmartVoice)
}

/// What was learned once from the whole part, for the next pieces of it.
#[derive(Default)]
struct Known {
    noise: std::cell::OnceCell<Vec<Vec<f32>>>,
    hum: std::cell::OnceCell<Option<f64>>,
    /// The voice: its filters and its usual loudness.
    voice: std::cell::OnceCell<(Vec<Filter>, f32)>,
    /// Clicks found so far.
    clicks: std::cell::Cell<usize>,
    /// So many samples at the start of this piece were counted with the one before.
    again: std::cell::Cell<usize>,
    /// The sound is worked out in pieces: more run-up for each, and the same steps as if it were done in one go.
    pieces: bool,
}

/// Works out `piece`, which lies inside the chosen `part`. What must be learned first (the noise, the loudest point) is
/// learned from the whole part, so a short piece for listening sounds the same as the final result.
fn work(s: &Sound, part: &Range<usize>, piece: &Range<usize>, kind: Kind, v: &[f32], known: &Known, w: Way) -> Result<Out, String> {
    let (rate, len) = (s.rate, s.len());
    if piece.is_empty() {
        return Err("There is no sound here.".into());
    }
    let done = |new: Many| Ok(Out { new, tail: vec![], note: String::new() });
    let cut = |r: Range<usize>| -> Many { s.ch.iter().map(|c| c.data[r.clone()].to_vec()).collect() };
    let shaped = |f: &dyn Fn(f32, f32) -> f32| -> Many {
        let n = part.len().saturating_sub(1).max(1) as f32;
        let off = piece.start - part.start;
        s.ch.iter().map(|c| c.data[piece.clone()].iter().enumerate().map(|(i, x)| f(*x, (off + i) as f32 / n)).collect()).collect()
    };
    if wide(kind) {
        let mut from = piece.start.saturating_sub(rate as usize);
        if known.pieces {
            let first = part.start.saturating_sub(rate as usize);
            // The AI model hears in steps of a hundredth of a second: whole seconds keep them where they would be.
            let grid = if kind == Kind::SmartVoice { rate as usize } else { 65536 };
            from = first + piece.start.saturating_sub(rate as usize * if kind == Kind::Clicks { 1 } else { 10 }).saturating_sub(first) / grid * grid;
        }
        let to = (piece.end + rate as usize / 3).min(len);
        let whole = *part == (0..len);
        let (mut new, note) = context(s, part, cut(from..to), kind, v, w, whole, known, piece.start - from + known.again.get()..piece.end - from)?;
        for (c, d) in new.iter_mut().zip(&s.ch) {
            c.truncate(piece.end - from);
            c.drain(..piece.start - from);
            // No step where the changed stretch meets the rest.
            let k = (rate as usize / 200).min(c.len() / 2);
            for i in 0..k {
                let x = (i as f32 + 0.5) / k as f32;
                if piece.start == part.start && part.start > 0 {
                    c[i] = c[i] * x + d.data[piece.start + i] * (1.0 - x);
                }
                if piece.end == part.end && part.end < len {
                    let j = c.len() - 1 - i;
                    c[j] = c[j] * x + d.data[piece.end - 1 - i] * (1.0 - x);
                }
            }
        }
        return Ok(Out { new, tail: vec![], note });
    }
    match kind {
        Kind::Volume => done(shaped(&|x, _| x * from_db(v[0]))),
        Kind::FadeIn => done(shaped(&|x, k| x * (v[0] / 100.0 + (1.0 - v[0] / 100.0) * k))),
        Kind::FadeOut => done(shaped(&|x, k| x * (1.0 - (1.0 - v[0] / 100.0) * k))),
        Kind::Silence => done(shaped(&|_, _| 0.0)),
        Kind::Level => {
            let top = s.ch.iter().flat_map(|c| &c.data[part.clone()]).fold(0f32, |m, x| m.max(x.abs()));
            if top < 1e-6 {
                return Err("This part is silent: there is nothing to make louder.".into());
            }
            done(shaped(&|x, _| x * from_db(v[0]) / top))
        }
        Kind::Reverse => {
            // The piece shows what will stand there when the whole part is turned around.
            let r = part.start + part.end - piece.end..part.start + part.end - piece.start;
            let mut m = cut(r);
            m.iter_mut().for_each(|c| c.reverse());
            done(m)
        }
        Kind::Swap => {
            if s.ch.len() != 2 {
                return Err("This works only with a stereo sound: left and right.".into());
            }
            let mut m = cut(piece.clone());
            m.swap(0, 1);
            done(m)
        }
        Kind::Echo | Kind::Room => {
            let mut all: Many = vec![vec![]; s.ch.len()];
            ring(s, piece, kind, v, w, |_, x| all.iter_mut().zip(x).for_each(|(a, x)| a.extend_from_slice(x)))?;
            let tail = all.iter_mut().map(|c| c.split_off(piece.len())).collect();
            Ok(Out { new: all, tail, note: String::new() })
        }
        Kind::Speed | Kind::Pitch => done(longer(s, piece, kind, v, w)?.iter().map(|c| c.data.to_vec()).collect()),
        _ => Err("This one does not work yet.".into()),
    }
}

/// The whole effect: the new sound and where the changed stretch lies in it.
pub fn apply(s: &Sound, part: Range<usize>, kind: Kind, v: &[f32], p: &Progress) -> Result<(Sound, Range<usize>, String), String> {
    // 120 MB in one go.
    apply_in(s, part, kind, v, Way { p, from: 0.0, to: 1.0 }, 30_000_000 / s.ch.len().max(1))
}

/// For long sounds: piece by piece straight to its place, so that the memory need not hold all of it. Only where the length stays
/// and a piece does not depend on what lies far away.
fn in_pieces(s: &Sound, part: &Range<usize>, kind: Kind, v: &[f32], known: &Known, all: Way, size: usize) -> Result<(Vec<Channel>, String), String> {
    let soft = s.rate as usize / 200;
    let count = part.len().div_ceil(size);
    let mut to: Vec<Maker> = s.ch.iter().map(|c| { let mut m = Maker::new(s.len()); m.add(&c.data[..part.start]); m }).collect();
    // The last moment of every piece waits for the next one, which begins that much earlier.
    let mut wait: Many = vec![];
    let mut note = String::new();
    for i in 0..count {
        let (a, b) = (part.start + i * size, (part.start + (i + 1) * size).min(part.end));
        let w = all.part(i as f32 / count as f32, (i + 1) as f32 / count as f32);
        w.at(0.0)?;
        let early = soft.min(a - part.start);
        known.again.set(early);
        let o = work(s, part, &(a - early..b), kind, v, known, w)?;
        for (c, mut d) in o.new.into_iter().enumerate() {
            if let Some(old) = wait.get(c) {
                for (k, (n, o)) in d.iter_mut().zip(old).enumerate() {
                    let x = (k as f32 + 0.5) / early as f32;
                    *n = *n * x + o * (1.0 - x);
                }
            }
            let keep = if i + 1 < count { d.split_off(d.len().saturating_sub(soft)) } else { vec![] };
            to[c].add(&d);
            if wait.len() <= c { wait.push(keep) } else { wait[c] = keep }
        }
        note = o.note;
    }
    Ok((to.into_iter().zip(&s.ch).map(|(mut m, c)| { m.add(&c.data[part.end..]); m.done() }).collect(), note))
}

fn apply_in(s: &Sound, part: Range<usize>, kind: Kind, v: &[f32], w: Way, size: usize) -> Result<(Sound, Range<usize>, String), String> {
    use Kind::*;
    let mut kind = kind;
    let mut v = v.to_vec();
    if part.is_empty() {
        return Err("There is no sound here.".into());
    }
    let whole = part == (0..s.len());
    let known = Known { pieces: true, ..Known::default() };
    let again = |new: &Sound, kind: Kind, v: &[f32], w: Way| Ok::<_, String>(Sound { ch: in_pieces(new, &part, kind, v, &Known { pieces: true, ..Known::default() }, w, size)?.0, ..new.clone() });
    // The last piece must not be a tiny rest.
    let long = part.len() > size + size / 2;
    let done = |new: Sound, note: String| { let note = warned(note, s, &new, &part, &part); Ok((new, part.clone(), note)) };
    match kind {
        Echo | Room => {
            let mut to: Vec<Maker> = s.ch.iter().map(|c| { let mut m = Maker::new(s.len()); m.add(&c.data[..part.start]); m }).collect();
            ring(s, &part, kind, &v, w, |i, x| for ((m, x), c) in to.iter_mut().zip(x.iter_mut()).zip(&s.ch) {
                // What rings on is added to whatever follows.
                let first = part.len().saturating_sub(i).min(x.len());
                x[first..].iter_mut().zip(c.data.get(part.start + i + first..).unwrap_or(&[])).for_each(|(x, d)| *x += d);
                m.add(x);
            })?;
            let ch = to.into_iter().zip(&s.ch).map(|(mut m, c)| { let n = m.len(); m.add(c.data.get(n..).unwrap_or(&[])); m.done() }).collect();
            return done(Sound { ch, ..s.clone() }, String::new());
        }
        Speed | Pitch => {
            let ch = longer(s, &part, kind, &v, w)?;
            let end = part.start + ch.first().map_or(0, |c| c.data.len());
            // Markers inside move along when the stretch becomes longer or shorter.
            let k = (end - part.start) as f64 / part.len() as f64;
            let marks = s.marks.iter().filter(|m| part.contains(&m.at)).map(|m| crate::sound::Mark { at: ((m.at - part.start) as f64 * k) as usize, name: m.name.clone() }).collect();
            let new = s.with(part.clone(), &Sound { marks: std::sync::Arc::new(marks), ch, ..Sound::new(s.rate, vec![]) });
            let note = warned(String::new(), s, &new, &part, &(part.start..end));
            return Ok((new, part.start..end, note));
        }
        Volume | Level | FadeIn | FadeOut | Silence | Reverse | Swap | Hiss | Hum | Clicks | Equalizer | Compressor | Limiter | Gate | NoVoice if long => {
            if kind == Level {
                // The loudest point is looked for only once.
                let top = s.ch.iter().flat_map(|c| &c.data[part.clone()]).fold(0f32, |m, x| m.max(x.abs()));
                if top < 1e-6 {
                    return Err("This part is silent: there is nothing to make louder.".into());
                }
                (kind, v) = (Volume, vec![v[0] - 20.0 * top.log10()]);
            }
            let (ch, note) = in_pieces(s, &part, kind, &v, &known, w, size)?;
            return done(Sound { ch, ..s.clone() }, note);
        }
        Restore if long => {
            let (ch, note) = in_pieces(s, &part, kind, &v, &known, w.part(0.0, 0.9), size)?;
            let mut new = Sound { ch, ..s.clone() };
            let top = new.loudest(part.clone());
            if whole && top > 1e-4 {
                new = again(&new, Volume, &[20.0 * fitting(top).log10()], w.part(0.9, 1.0))?;
            }
            return done(new, note);
        }
        Voice if long => {
            let (ch, note) = in_pieces(s, &part, kind, &v, &known, w.part(0.0, 0.8), size)?;
            let mut new = Sound { ch, ..s.clone() };
            if v[0] > 0.0 {
                let now = active(&new.ch.iter().map(|c| &c.data[part.clone()]).collect::<Vec<_>>(), s.rate);
                if whole && now > 1e-5 {
                    new = again(&new, Volume, &[20.0 * spoken(now).log10()], w.part(0.8, 0.9))?;
                }
                new = again(&new, Limiter, &[-1.0, 80.0], w.part(0.9, 1.0))?;
            }
            return done(new, note);
        }
        SmartVoice if long => {
            // The model works with much larger numbers of its own, so the pieces are smaller.
            let (ch, note) = in_pieces(s, &part, kind, &[v[0], 0.0], &known, if v[1] > 0.0 { w.part(0.0, 0.8) } else { w }, (size / 3).max(1))?;
            let new = Sound { ch, ..s.clone() };
            if v[1] > 0.0 {
                return apply_in(&new, part, Voice, &v[1..], w.part(0.8, 1.0), size);
            }
            return done(new, note);
        }
        _ => {}
    }
    let o = work(s, &part, &part, kind, &v, &Known::default(), w)?;
    let new = s.with(part.clone(), &Sound { marks: std::sync::Arc::new(s.marks.iter().filter(|m| part.contains(&m.at)).map(|m| crate::sound::Mark { at: m.at - part.start, name: m.name.clone() }).collect()), ..Sound::new(s.rate, o.new) });
    done(new, o.note)
}

fn warned(mut note: String, s: &Sound, new: &Sound, part: &Range<usize>, now: &Range<usize>) -> String {
    let top = new.loudest(now.clone());
    if top > 1.0 && top > s.loudest(part.clone()) + 0.001 {
        note += " Some moments are now louder than speakers can play: use \"Best loudness\" or \"Stop distortion\".";
    }
    note.trim().into()
}

/// A short piece for listening, with what rings on after it.
pub fn trial(s: &Sound, part: Range<usize>, piece: Range<usize>, kind: Kind, v: &[f32], p: &Progress) -> Result<(Sound, String), String> {
    let mut o = work(s, &part, &piece, kind, v, &Known::default(), Way { p, from: 0.0, to: 1.0 })?;
    for (c, t) in o.new.iter_mut().zip(&o.tail) {
        c.extend(&t[..t.len().min(s.rate as usize * 4)]);
    }
    Ok((Sound::new(s.rate, o.new), o.note))
}

/// `own`: what of `x` belongs to this piece; the rest is there for the run-up.
#[allow(clippy::too_many_arguments)]
fn context(s: &Sound, part: &Range<usize>, mut x: Many, kind: Kind, v: &[f32], w: Way, whole: bool, known: &Known, own: Range<usize>) -> Result<(Many, String), String> {
    let rate = s.rate;
    let mut note = String::new();
    match kind {
        Kind::Hiss => {
            if known.noise.get().is_none() {
                let _ = known.noise.set(learn(s, part, w.part(0.0, 0.2))?);
            }
            hiss(&mut x, rate, known.noise.get().unwrap(), v[0], v[1], v[2], w.part(0.2, 1.0))?;
        }
        Kind::Hum => {
            if known.hum.get().is_none() {
                let _ = known.hum.set(find_hum(s, part, v[0] as f64, w.part(0.0, 0.5))?);
            }
            let found = *known.hum.get().unwrap();
            note = match found {
                Some(f) => format!("The humming lies at {f:.2} Hz."),
                None => "No clear humming was found, so the usual place was cleaned.".into(),
            };
            hum(&mut x, rate, found.unwrap_or(v[0] as f64), if found.is_some() { 1.5 } else { 3.0 }, v[1].round() as usize, v[2], w.part(0.5, 1.0))?;
        }
        Kind::Clicks => {
            known.clicks.set(known.clicks.get() + clicks(&mut x, rate, v[0], v[1], w)?.iter().filter(|c| own.contains(c)).count());
            note = clicks_note(known.clicks.get());
        }
        Kind::Equalizer => equalizer(&mut x, rate, v, w)?,
        Kind::Compressor => compressor(&mut x, rate, v, w)?,
        Kind::Limiter => limiter(&mut x, rate, from_db(v[0]), v[1], w)?,
        Kind::Gate => gate(&mut x, rate, v, w)?,
        Kind::NoVoice => no_voice(&mut x, rate, v[0] / 100.0, v[1], w)?,
        Kind::Restore => {
            let k = v[0] / 100.0;
            if k > 0.0 {
                known.clicks.set(known.clicks.get() + clicks(&mut x, rate, 15.0 + 50.0 * k, 2.0, w.part(0.0, 0.3))?.iter().filter(|c| own.contains(c)).count());
                let mut said = vec![clicks_note(known.clicks.get())];
                if known.hum.get().is_none() {
                    let mut f = find_hum(s, part, 50.0, w.part(0.3, 0.35))?;
                    if f.is_none() { f = find_hum(s, part, 60.0, w.part(0.35, 0.4))? }
                    let _ = known.hum.set(f);
                }
                if let Some(f) = *known.hum.get().unwrap() {
                    hum(&mut x, rate, f, 1.5, 8, 20.0 + 30.0 * k, w.part(0.4, 0.45))?;
                    said.push(format!("Humming at {f:.2} Hz was removed."));
                }
                if known.noise.get().is_none() {
                    let _ = known.noise.set(learn(s, part, w.part(0.45, 0.55))?);
                }
                hiss(&mut x, rate, known.noise.get().unwrap(), 24.0 * k, 3.0 + 5.0 * k, 3.0, w.part(0.55, 1.0))?;
                note = said.join(" ");
            }
            // Louder only when all of it changes; a part must not stick out.
            let top = x.iter().flatten().fold(0f32, |m, x| m.max(x.abs()));
            // In pieces, the loudest point of all is known only afterwards.
            if whole && !known.pieces && top > 1e-4 {
                let g = fitting(top);
                x.iter_mut().flatten().for_each(|x| *x *= g);
            }
        }
        Kind::Voice => {
            let k = v[0] / 100.0;
            if k > 0.0 {
                if known.noise.get().is_none() {
                    let _ = known.noise.set(learn(s, part, w.part(0.0, 0.1))?);
                }
                let noise = known.noise.get().unwrap();
                hiss(&mut x, rate, noise, 28.0 * k, 6.0, 3.0, w.part(0.1, 0.6))?;
                let r = rate as f64;
                if known.voice.get().is_none() {
                    let set = [vec![Filter::high_pass(r, 80.0, 0.7), Filter::high_pass(r, 60.0, 0.7)], tone(s, part, noise, k as f64, w.part(0.6, 0.7))?].concat();
                    let usual = 20.0 * active(&s.ch.iter().map(|c| &c.data[part.clone()]).collect::<Vec<_>>(), rate).max(1e-5).log10();
                    let _ = known.voice.set((set, usual));
                }
                let (set, usual) = known.voice.get().unwrap();
                x.iter_mut().for_each(|c| run(set, c));
                // The compressor starts a little below the usual loudness of this voice.
                compressor(&mut x, rate, &[(usual - 2.0).max(-60.0), 1.0 + 3.0 * k, 8.0, 140.0, 0.0], w.part(0.7, 0.85))?;
                // In pieces, how loud all of it has become is known only afterwards; the rest follows then.
                if known.pieces {
                    return Ok((x, note));
                }
                let now = active(&x.iter().map(|c| &c[..]).collect::<Vec<_>>(), rate);
                if whole && now > 1e-5 {
                    let g = spoken(now);
                    x.iter_mut().flatten().for_each(|x| *x *= g);
                }
                limiter(&mut x, rate, from_db(-1.0), 80.0, w.part(0.85, 1.0))?;
            }
        }
        Kind::SmartVoice => {
            let first = if v[1] > 0.0 { w.part(0.0, 0.8) } else { w };
            crate::ai::rescue(&mut x, rate, v[0], &|k| first.at(k))?;
            if v[1] > 0.0 {
                let clean = Sound::new(rate, x.clone());
                return context(&clean, &(0..clean.len()), x, Kind::Voice, &v[1..], w.part(0.8, 1.0), whole, &Known::default(), own);
            }
        }
        _ => unreachable!("not one of the wide effects"),
    }
    Ok((x, note))
}

/// The gain that brings the loudest point just below full.
fn fitting(top: f32) -> f32 {
    (from_db(-1.0) / top).min(from_db(24.0))
}
/// The gain that brings a voice to its usual loudness.
fn spoken(now: f32) -> f32 {
    (from_db(-18.0) / now).clamp(from_db(-12.0), from_db(24.0))
}

fn clicks_note(n: usize) -> String {
    match n { 0 => "No clicks were found.".into(), 1 => "1 click was repaired.".into(), n => format!("{n} clicks were repaired.") }
}

/// Brings a voice nearer to how a clear voice sounds: a dull one becomes brighter, a boomy one leaner. Speech has nearly the
/// same balance of low and high tones in everybody (long-term average speech spectrum). High tones that drown in the
/// noise are not lifted.
fn tone(s: &Sound, part: &Range<usize>, noise: &[Vec<f32>], k: f64, w: Way) -> Result<Vec<Filter>, String> {
    // Up to which frequency, and how loud against the middle band, in dB.
    const WANT: [(f64, f64); 4] = [(250.0, -5.0), (1000.0, 0.0), (3000.0, -4.5), (8000.0, -10.5)];
    let n = frame(s.rate);
    let (ft, win) = (Fourier::new(n), bell(n));
    let frames: Vec<usize> = part.clone().step_by(n).filter(|a| a + n <= part.end).collect();
    let mean = |a: usize| s.ch[0].data[a..a + n].iter().map(|v| v * v).sum::<f32>() / n as f32;
    let top = frames.iter().map(|a| mean(*a)).fold(0.0, f32::max);
    let loud: Vec<usize> = frames.into_iter().filter(|a| mean(*a) > top * 0.03).collect();
    let loud: Vec<usize> = loud.iter().step_by((loud.len() / 800).max(1)).copied().collect();
    if loud.is_empty() || s.rate < 7000 {
        return Ok(vec![]);
    }
    let (mut voice, mut still) = ([1e-12f64; 4], [1e-12f64; 4]);
    let mut z = vec![];
    for (i, a) in loud.iter().enumerate() {
        w.at(i as f32 / loud.len() as f32)?;
        z.clear();
        z.extend(s.ch[0].data[*a..a + n].iter().zip(&win).map(|(v, g)| (v * g, 0.0)));
        ft.run(&mut z);
        for b in 1..n / 2 {
            let f = b as f64 * s.rate as f64 / n as f64;
            if f > 80.0 && let Some(j) = WANT.iter().position(|x| f < x.0) {
                voice[j] += (z[b].0 * z[b].0 + z[b].1 * z[b].1) as f64 / loud.len() as f64;
                if i == 0 {
                    still[j] += noise[0][b] as f64;
                }
            }
        }
    }
    let db = |x: f64| 10.0 * x.log10();
    let real: Vec<f64> = voice.iter().zip(&still).map(|(v, n)| (v - n).max(v * 0.01)).collect();
    let change: Vec<f64> = (0..4).map(|j| {
        let miss = WANT[j].1 - (db(real[j]) - db(real[1]));
        let clear = (db(voice[j] / still[j]) - 6.0).max(0.0);
        (miss * 1.4 * k).clamp(-12.0 * k, (24.0 * k).min(clear))
    }).collect();
    let r = s.rate as f64;
    let mut set = vec![Filter::shelf(r, 220.0, change[0], false), Filter::bell(r, 1900.0, 0.8, change[2])];
    if r > 9000.0 {
        set.push(Filter::shelf(r, 3600.0, change[3], true));
    }
    Ok(set)
}

/// Mean loudness of the moments that are not a pause.
fn active(x: &[&[f32]], rate: u32) -> f32 {
    let step = (rate as usize / 20).max(1);
    let n = x.first().map_or(0, |c| c.len());
    let e: Vec<f64> = (0..n).step_by(step).map(|a| x.iter().flat_map(|c| &c[a..(a + step).min(n)]).map(|v| (*v as f64).powi(2)).sum::<f64>() / (step * x.len()) as f64).collect();
    let top = e.iter().fold(0.0, |m: f64, v| m.max(*v));
    let loud: Vec<f64> = e.into_iter().filter(|v| *v > top * 0.003).collect();
    (loud.iter().sum::<f64>() / loud.len().max(1) as f64).sqrt() as f32
}

// ---------------------------------------------------------------- plain filters

/// A filter with two poles (the usual formulas of Robert Bristow-Johnson).
#[derive(Clone, Copy)]
pub struct Filter { b: [f64; 3], a: [f64; 2] }

impl Filter {
    fn new(b: [f64; 3], a: [f64; 3]) -> Filter {
        Filter { b: b.map(|v| v / a[0]), a: [a[1] / a[0], a[2] / a[0]] }
    }
    fn angle(rate: f64, f: f64, q: f64) -> (f64, f64) {
        let w = TAU * f.min(rate * 0.49) / rate;
        (w.cos(), w.sin() / (2.0 * q))
    }
    pub fn bell(rate: f64, f: f64, q: f64, db: f64) -> Filter {
        let (c, al) = Self::angle(rate, f, q);
        let g = 10f64.powf(db / 40.0);
        Self::new([1.0 + al * g, -2.0 * c, 1.0 - al * g], [1.0 + al / g, -2.0 * c, 1.0 - al / g])
    }
    pub fn shelf(rate: f64, f: f64, db: f64, high: bool) -> Filter {
        let (c, al) = Self::angle(rate, f, std::f64::consts::FRAC_1_SQRT_2);
        // The high shelf is the low one mirrored.
        let c = if high { -c } else { c };
        let g = 10f64.powf(db / 40.0);
        let r = 2.0 * g.sqrt() * al;
        let (b, a) = ([g * ((g + 1.0) - (g - 1.0) * c + r), 2.0 * g * ((g - 1.0) - (g + 1.0) * c), g * ((g + 1.0) - (g - 1.0) * c - r)],
            [(g + 1.0) + (g - 1.0) * c + r, -2.0 * ((g - 1.0) + (g + 1.0) * c), (g + 1.0) + (g - 1.0) * c - r]);
        if high { Self::new([b[0], -b[1], b[2]], [a[0], -a[1], a[2]]) } else { Self::new(b, a) }
    }
    pub fn high_pass(rate: f64, f: f64, q: f64) -> Filter {
        let (c, al) = Self::angle(rate, f, q);
        Self::new([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al])
    }
    /// Two of these (q 0.7071) and two high passes together give the old loudness at every frequency.
    pub fn low_pass(rate: f64, f: f64, q: f64) -> Filter {
        let (c, al) = Self::angle(rate, f, q);
        Self::new([(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al])
    }
    pub fn step(&self, i: f64, s: &mut [f64; 2]) -> f64 {
        let o = self.b[0] * i + s[0];
        s[0] = self.b[1] * i - self.a[0] * o + s[1];
        s[1] = self.b[2] * i - self.a[1] * o;
        o
    }
    /// Takes one frequency down to `keep`; `width` in Hz.
    fn dip(rate: f64, f: f64, width: f64, keep: f64) -> Filter {
        let (c, al) = Self::angle(rate, f, f / width);
        // Everything minus a share of a narrow band.
        let k = (1.0 - keep) * al;
        Self::new([1.0 + al - k, -2.0 * c, 1.0 - al + k], [1.0 + al, -2.0 * c, 1.0 - al])
    }
}

fn run(set: &[Filter], x: &mut [f32]) {
    for f in set {
        let mut s = [0.0; 2];
        x.iter_mut().for_each(|v| *v = f.step(*v as f64, &mut s) as f32);
    }
}

const BANDS: [f64; 7] = [60.0, 170.0, 400.0, 1000.0, 2500.0, 6000.0, 14000.0];

fn equalizer(x: &mut Many, rate: u32, v: &[f32], w: Way) -> Result<(), String> {
    let r = rate as f64;
    let set: Vec<Filter> = BANDS.iter().zip(v).enumerate().filter(|(_, (f, db))| **db != 0.0 && **f < r * 0.45).map(|(i, (f, db))| match i {
        0 => Filter::shelf(r, *f * 1.5, *db as f64, false),
        6 => Filter::shelf(r, *f * 0.7, *db as f64, true),
        _ => Filter::bell(r, *f, 1.0, *db as f64),
    }).collect();
    let n = x.len() as f32;
    for (i, c) in x.iter_mut().enumerate() {
        w.at(i as f32 / n)?;
        run(&set, c);
    }
    Ok(())
}

// ---------------------------------------------------------------- loudness over time

/// The loudest channel at every moment: all channels get the same gain, so nothing wanders between left and right.
fn loud(x: &Many) -> Vec<f32> {
    let mut m = vec![0f32; x[0].len()];
    for c in x {
        m.iter_mut().zip(c).for_each(|(m, v)| *m = m.max(v.abs()));
    }
    m
}

fn times(x: &mut Many, g: &[f32]) {
    x.iter_mut().for_each(|c| c.iter_mut().zip(g).for_each(|(x, g)| *x *= g));
}

/// How much of the old value is left after one sample.
pub fn slow(ms: f32, rate: u32) -> f32 {
    (-1000.0 / (ms.max(0.01) * rate as f32)).exp()
}

fn compressor(x: &mut Many, rate: u32, v: &[f32], w: Way) -> Result<(), String> {
    const KNEE: f32 = 6.0;
    let (from, much, up) = (v[0], 1.0 - 1.0 / v[1].max(1.0), from_db(v[4]));
    let (quick, back) = (slow(v[2], rate), slow(v[3], rate));
    let mut g = loud(x);
    w.at(0.2)?;
    let mut now = 0f32;
    for (i, l) in g.iter_mut().enumerate() {
        if i % 1_000_000 == 0 {
            w.at(0.2 + 0.7 * i as f32 / x[0].len() as f32)?;
        }
        let over = 20.0 * l.max(1e-6).log10() - from;
        let down = much * if over <= -KNEE / 2.0 { 0.0 } else if over < KNEE / 2.0 { (over + KNEE / 2.0).powi(2) / (2.0 * KNEE) } else { over };
        let k = if down > now { quick } else { back };
        now = down + (now - down) * k;
        *l = from_db(-now) * up;
    }
    times(x, &g);
    Ok(())
}

/// Looks 4 ms ahead, so the gain is already down when a loud moment comes. Nothing is louder than `top` afterwards.
fn limiter(x: &mut Many, rate: u32, top: f32, release: f32, w: Way) -> Result<(), String> {
    let l = loud(x);
    let ahead = (rate as usize / 250).max(1);
    let back = slow(release, rate);
    w.at(0.3)?;
    let n = l.len();
    // The smallest gain needed within the next moments.
    let mut wait: std::collections::VecDeque<(usize, f32)> = Default::default();
    let need = |v: f32| if v > top { top / v } else { 1.0 };
    let mut held = Vec::with_capacity(n + ahead);
    let mut now = 1f32;
    let mut next = 0;
    for i in 0..n {
        while next < n && next <= i + ahead {
            let g = need(l[next]);
            while wait.back().is_some_and(|b| b.1 >= g) { wait.pop_back(); }
            wait.push_back((next, g));
            next += 1;
        }
        while wait.front().is_some_and(|f| f.0 < i) { wait.pop_front(); }
        let least = wait.front().map_or(1.0, |f| f.1);
        now = least.min(1.0 + (now - 1.0) * back);
        held.push(now);
    }
    w.at(0.7)?;
    // The mean over the same time makes the way down smooth and still arrives in time.
    let mut sum = held[0] as f64 * (ahead + 1) as f64;
    let g: Vec<f32> = (0..n).map(|i| {
        sum += held[i] as f64 - held[i.saturating_sub(ahead + 1)] as f64;
        ((sum / (ahead + 1) as f64) as f32).min(1.0)
    }).collect();
    times(x, &g);
    // Rounding only.
    x.iter_mut().flatten().for_each(|v| *v = v.clamp(-top, top));
    Ok(())
}

fn gate(x: &mut Many, rate: u32, v: &[f32], w: Way) -> Result<(), String> {
    let open = from_db(v[0]);
    let close = open * from_db(-4.0);
    let samples = |ms: f32| (ms * rate as f32 / 1000.0).max(1.0);
    let ahead = samples(v[1]) as usize;
    let l = loud(x);
    w.at(0.3)?;
    let fall = slow(10.0, rate);
    let n = l.len();
    let (mut env, mut hold, mut g, mut is) = (0f32, 0f32, 0f32, false);
    // A little ahead: the first letter of a word is not cut off.
    let mut gains = vec![0f32; n];
    for i in 0..n + ahead {
        env = l.get(i).copied().unwrap_or(0.0).max(env * fall);
        if env > if is { close } else { open } {
            (is, hold) = (true, samples(v[2]));
        } else if hold > 0.0 {
            hold -= 1.0;
        } else {
            is = false;
        }
        g = if is { (g + 1.0 / ahead as f32).min(1.0) } else { (g - 1.0 / samples(v[3])).max(0.0) };
        if i >= ahead {
            gains[i - ahead] = g;
        }
    }
    times(x, &gains);
    Ok(())
}

// ---------------------------------------------------------------- echo and room

/// Something that rings on: gets the sound in blocks of any length, and changes them in place.
trait Rings {
    /// So many samples longer than the sound.
    fn more(&self) -> usize;
    fn block(&mut self, x: &mut Many);
}

/// Lets a stretch flow through echo or room, and silence after it. `to` gets every block and where it begins.
fn ring(s: &Sound, part: &Range<usize>, kind: Kind, v: &[f32], w: Way, mut to: impl FnMut(usize, &mut Many)) -> Result<(), String> {
    let (rate, n) = (s.rate, s.ch.len());
    let mut r: Box<dyn Rings> = if kind == Kind::Echo { Box::new(Echo::new(n, rate, v)) } else { Box::new(Room::new(n, rate, v)) };
    let total = part.len() + r.more();
    for a in (0..total).step_by(1 << 17) {
        w.at(a as f32 / total as f32)?;
        let b = (a + (1 << 17)).min(total);
        let mut x: Many = s.ch.iter().map(|c| {
            let mut d = c.data[part.start + a.min(part.len())..part.start + b.min(part.len())].to_vec();
            d.resize(b - a, 0.0);
            d
        }).collect();
        r.block(&mut x);
        to(a, &mut x);
    }
    Ok(())
}

struct Echo { gap: usize, again: f32, wet: f32, more: usize, line: Many, at: usize }

impl Echo {
    fn new(n: usize, rate: u32, v: &[f32]) -> Echo {
        let gap = ((v[0] / 1000.0 * rate as f32) as usize).max(1);
        let (again, wet) = (v[1] / 100.0, v[2] / 100.0);
        // Until the repeats are 60 dB down, 20 seconds at most.
        let repeats = if again < 0.001 { 1.0 } else { 1.0 + (-60.0 / (20.0 * again.log10())).ceil() };
        let more = if wet == 0.0 { 0 } else { ((repeats * gap as f32) as usize).min(rate as usize * 20) };
        Echo { gap, again, wet, more, line: vec![vec![0.0; gap]; n], at: 0 }
    }
}
impl Rings for Echo {
    fn more(&self) -> usize {
        self.more
    }
    fn block(&mut self, x: &mut Many) {
        for (c, line) in x.iter_mut().zip(&mut self.line) {
            for (j, s) in c.iter_mut().enumerate() {
                let j = (self.at + j) % self.gap;
                let old = line[j];
                line[j] = *s + old * self.again;
                *s += old * self.wet;
            }
        }
        self.at += x[0].len();
    }
}

/// Eight echoes of different length that feed each other.
struct Room {
    wet: f32, more: usize, level: f32, damp: f32, later: usize,
    lens: [usize; 8], keep: [f32; 8], lines: Many, soft: [f32; 8],
    /// Two small diffusers in front for each side.
    all_pass: Vec<[Vec<f32>; 2]>, before: Many,
    low: Filter, state: Vec<[f64; 2]>, at: usize,
}

impl Room {
    fn new(n: usize, rate: u32, v: &[f32]) -> Room {
        let (size, rings, wet) = (v[0] / 100.0, v[1], v[2] / 100.0);
        let r = rate as f32;
        let lens = [29.7f32, 37.1, 41.1, 43.7, 53.3, 59.9, 67.7, 73.1].map(|ms| (ms / 1000.0 * (0.3 + 1.2 * size) * r) as usize | 1);
        let keep = lens.map(|l| 10f32.powf(-3.0 * l as f32 / (rings * r)));
        let later = (size * 0.025 * r) as usize + 1;
        let spread = [0.0047f32, 0.0036].map(|t| (t * r) as usize + 1);
        let sides = n.min(2);
        Room {
            wet, more: if wet == 0.0 { 0 } else { (rings * r) as usize + later }, later, lens, keep,
            level: (1.0 - keep.iter().map(|k| k * k).sum::<f32>() / 8.0).sqrt(),
            // Air and walls swallow the high tones first.
            damp: (-std::f32::consts::TAU * 6500.0 / r).exp(),
            lines: lens.iter().map(|l| vec![0.0; *l]).collect(), soft: [0.0; 8],
            all_pass: vec![spread.map(|l| vec![0f32; l]); sides], before: vec![vec![0f32; later]; sides],
            low: Filter::high_pass(r as f64, 110.0, 0.7), state: vec![[0.0; 2]; n], at: 0,
        }
    }
}
impl Rings for Room {
    fn more(&self) -> usize {
        self.more
    }
    fn block(&mut self, x: &mut Many) {
        let (n, sides) = (x.len(), self.before.len());
        let dry = 1.0 - self.wet * self.wet;
        for j in 0..x[0].len() {
            let i = self.at + j;
            let mut feed = [0f32; 2];
            for c in 0..sides {
                let mut s = std::mem::replace(&mut self.before[c][i % self.later], x[c][j]);
                for line in self.all_pass[c].iter_mut() {
                    let l = line.len();
                    let old = line[i % l];
                    let put = s + old * 0.6;
                    line[i % l] = put;
                    s = old - put * 0.6;
                }
                feed[c] = s;
            }
            if sides == 1 {
                feed[1] = feed[0];
            }
            let mut a = [0f32; 8];
            for k in 0..8 {
                let now = self.lines[k][i % self.lens[k]];
                self.soft[k] = now + (self.soft[k] - now) * self.damp;
                a[k] = self.soft[k] * self.keep[k];
            }
            let e = a;
            // Everything into everything, without gain (Hadamard).
            for h in [1, 2, 4] {
                for k in 0..8 {
                    if k & h == 0 {
                        (a[k], a[k + h]) = (a[k] + a[k + h], a[k] - a[k + h]);
                    }
                }
            }
            for k in 0..8 {
                self.lines[k][i % self.lens[k]] = a[k] * 0.353_553_4 + feed[k % 2];
            }
            let heard = [e[0] + e[2] - e[4] + e[6] + 0.5 * (e[1] - e[3]), e[1] + e[3] - e[5] + e[7] + 0.5 * (e[0] - e[2])];
            for (c, (x, state)) in x.iter_mut().zip(&mut self.state).enumerate() {
                let h = if n == 1 { (heard[0] + heard[1]) * 0.7 } else { heard[c % 2] };
                let o = self.low.step((h * self.level) as f64, state) as f32;
                x[j] = x[j] * dry + o * self.wet;
            }
        }
        self.at += x[0].len();
    }
}

// ---------------------------------------------------------------- faster, slower

/// The stretch faster or slower, or higher or lower.
fn longer(s: &Sound, part: &Range<usize>, kind: Kind, v: &[f32], w: Way) -> Result<Vec<Channel>, String> {
    let x: Vec<&[f32]> = s.ch.iter().map(|c| &c.data[part.clone()]).collect();
    let go = |by: f64, w: Way| {
        let mut to: Vec<Maker> = x.iter().map(|_| Maker::new((part.len() as f64 * by).round() as usize)).collect();
        stretch(&x, s.rate, by, w, |c, d| to[c].add(d))?;
        Ok::<_, String>(to.into_iter().map(Maker::done).collect::<Vec<_>>())
    };
    if kind == Kind::Speed {
        return go(100.0 / v[0] as f64, w);
    }
    let r = 2f64.powf(v[0] as f64 / 12.0);
    if (r - 1.0).abs() < 1e-6 {
        return go(1.0, w);
    }
    // Longer first, then played so much faster that it is as long as before.
    let long = Sound { ch: go(r, w.part(0.0, 0.7))?, ..Sound::new((s.rate as f64 * r).round() as u32, vec![]) }.at_rate(s.rate);
    w.at(0.99)?;
    let n = part.len();
    Ok(long.ch.iter().map(|c| { let m = n.min(c.data.len()); Channel::joined(&[&c.data[..m], &vec![0.0; n - m]]) }).collect())
}

/// The mean of all channels around the place where the work is, also four samples in one.
struct Near<'a> { x: &'a [&'a [f32]], from: usize, mid: Vec<f32>, few: Vec<f32> }

const ROUGH: usize = 4;

impl Near<'_> {
    /// Has everything from `a` to `b` afterwards.
    fn reach(&mut self, a: usize, b: usize) {
        let n = self.x[0].len();
        let old = a.saturating_sub(self.from) / ROUGH * ROUGH;
        if old > 1 << 16 && old <= self.mid.len() {
            self.mid.drain(..old);
            self.few.drain(..old / ROUGH);
            self.from += old;
        }
        while self.from + self.mid.len() < b.min(n) {
            let a = self.from + self.mid.len();
            let c: Vec<f32> = (a..(a + ROUGH).min(n)).map(|i| self.x.iter().map(|c| c[i]).sum::<f32>()).collect();
            self.few.push(c.iter().sum::<f32>() / ROUGH as f32);
            self.mid.extend(c);
        }
    }
}

/// How well the samples from `b` on go together with those from `a` on; `d` begins at `from` and the whole has `all`.
fn alike(d: &[f32], from: usize, all: usize, a: isize, b: isize, n: usize) -> f32 {
    let (mut both, mut own) = (0f32, 1e-9f32);
    for i in 0..n as isize {
        let (p, q) = (a + i, b + i);
        if p >= 0 && q >= 0 && (p as usize) < all && (q as usize) < all {
            let (p, q) = (d[p as usize - from], d[q as usize - from]);
            both += p * q;
            own += q * q;
        }
    }
    both / own.sqrt()
}

/// Makes the sound `by` times as long without changing its height: short pieces are laid over each other, each one
/// moved a little to where it fits its neighbour best. `to` gets the channel and what comes next in it.
fn stretch(x: &[&[f32]], rate: u32, by: f64, w: Way, mut to: impl FnMut(usize, &[f32])) -> Result<(), String> {
    let n = x[0].len();
    let len = (n as f64 * by).round().max(1.0) as usize;
    if len == n {
        x.iter().enumerate().for_each(|(c, x)| to(c, x));
        return Ok(());
    }
    let hop = (rate as usize / 50).max(8);
    let size = hop * 2;
    let reach = (rate as usize * 12 / 1000).max(4) as isize;
    // Where the pieces fit is looked up in the mean of all channels, first roughly and then exactly.
    let mut near = Near { x, from: 0, mid: vec![], few: vec![] };
    let window: Vec<f32> = (0..size).map(|i| (0.5 - 0.5 * (TAU * i as f64 / size as f64).cos()) as f32).collect();
    // What the next pieces still add to.
    let mut out: Many = vec![vec![0.0; size]; x.len()];
    let mut last: Option<isize> = None;
    let (mut now, mut left) = (0usize, len);
    while now < len + hop {
        w.at(now as f32 / len as f32)?;
        // The middle of the piece decides which moment it shows.
        let want = (now as f64 / by) as isize - hop as isize;
        let at = match last {
            None => want,
            Some(l) => {
                let goes_on = l + hop as isize;
                let k = ROUGH as isize;
                let (low, high) = (goes_on.min(want - reach) - 4 * k, goes_on.max(want + reach) + size as isize + 4 * k);
                near.reach(low.max(0) as usize, high.max(0) as usize);
                let best = |list: &mut dyn Iterator<Item = isize>, like: &dyn Fn(isize) -> f32| list.map(|c| (like(c), c)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
                let r = best(&mut ((want - reach).div_euclid(k)..=(want + reach).div_euclid(k)), &|c| alike(&near.few, near.from / ROUGH, n.div_ceil(ROUGH), goes_on.div_euclid(k), c, size / ROUGH)) * k;
                best(&mut (r - k..=r + k), &|c| alike(&near.mid, near.from, n, goes_on, c, size))
            }
        };
        for (c, (o, x)) in out.iter_mut().zip(x).enumerate() {
            for (i, (o, g)) in o.iter_mut().zip(&window).enumerate() {
                let a = at + i as isize;
                if a >= 0 && (a as usize) < n {
                    *o += x[a as usize] * g;
                }
            }
            // The first piece begins half a piece early.
            if now > 0 {
                to(c, &o[..hop.min(left)]);
            }
            o.copy_within(hop.., 0);
            o[hop..].fill(0.0);
        }
        if now > 0 {
            left -= hop.min(left);
        }
        last = Some(at);
        now += hop;
    }
    Ok(())
}

// ---------------------------------------------------------------- sound as frequencies

/// The fast Fourier transform for one size.
struct Fourier { n: usize, turn: Vec<(f32, f32)>, order: Vec<u32> }

impl Fourier {
    fn new(n: usize) -> Fourier {
        let bits = n.trailing_zeros();
        Fourier { n, turn: (0..n / 2).map(|k| { let (s, c) = (-TAU * k as f64 / n as f64).sin_cos(); (c as f32, s as f32) }).collect(), order: (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect() }
    }
    fn run(&self, z: &mut [(f32, f32)]) {
        for (i, j) in self.order.iter().enumerate() {
            if i < *j as usize {
                z.swap(i, *j as usize);
            }
        }
        let mut half = 1;
        while half < self.n {
            let step = self.n / (half * 2);
            for block in z.chunks_exact_mut(half * 2) {
                let (a, b) = block.split_at_mut(half);
                for (k, (a, b)) in a.iter_mut().zip(b).enumerate() {
                    let (c, s) = self.turn[k * step];
                    let (x, y) = (b.0 * c - b.1 * s, b.0 * s + b.1 * c);
                    *b = (a.0 - x, a.1 - y);
                    *a = (a.0 + x, a.1 + y);
                }
            }
            half *= 2;
        }
    }
}

fn frame(rate: u32) -> usize {
    match rate { 0..=12000 => 512, 12001..=24000 => 1024, 24001..=50000 => 2048, 50001..=100_000 => 4096, _ => 8192 }
}

fn bell(n: usize) -> Vec<f32> {
    // The root of a raised cosine: used twice, on the way in and out.
    (0..n).map(|i| (PI * i as f64 / n as f64).sin() as f32).collect()
}

/// Takes the sound apart into frequencies, lets `f` change them (all channels of one moment at once, only the lower
/// half counts), and puts it together again.
fn frequencies(x: &mut Many, n: usize, w: Way, mut f: impl FnMut(&mut [Vec<(f32, f32)>])) -> Result<(), String> {
    let (ft, win, hop, len) = (Fourier::new(n), bell(n), n / 4, x[0].len());
    let mut out: Many = vec![vec![0.0; len]; x.len()];
    let mut z = vec![vec![(0f32, 0f32); n]; x.len()];
    let mut at = -(n as isize) + hop as isize;
    let mut turn = 0;
    while at < len as isize {
        if turn % 64 == 0 {
            w.at(at.max(0) as f32 / len as f32)?;
        }
        turn += 1;
        for (z, c) in z.iter_mut().zip(x.iter()) {
            for (i, (z, g)) in z.iter_mut().zip(&win).enumerate() {
                let j = at + i as isize;
                *z = (if j >= 0 && (j as usize) < len { c[j as usize] * g } else { 0.0 }, 0.0);
            }
            ft.run(z);
        }
        f(&mut z);
        for (z, o) in z.iter_mut().zip(out.iter_mut()) {
            // Back again: the upper half mirrors the lower one; turned the other way round by the sign.
            z[0].1 = 0.0;
            z[n / 2].1 = 0.0;
            for k in 1..n / 2 {
                z[n - k] = z[k];
                z[k].1 = -z[k].1;
            }
            ft.run(z);
            let k = 0.5 / n as f32;
            for (i, (z, g)) in z.iter().zip(&win).enumerate() {
                let j = at + i as isize;
                if j >= 0 && (j as usize) < len {
                    o[j as usize] += z.0 * g * k;
                }
            }
        }
        at += hop as isize;
    }
    *x = out;
    Ok(())
}

// ---------------------------------------------------------------- hiss

/// How strong the steady noise is at every frequency, for every channel. Taken from the quietest half second, and never
/// more than what is there nearly all the time: so a quiet note is not mistaken for noise.
fn learn(s: &Sound, part: &Range<usize>, w: Way) -> Result<Vec<Vec<f32>>, String> {
    let n = frame(s.rate);
    // A short part tells little; then the whole sound is asked.
    let r = if part.len() < s.rate as usize * 3 { 0..s.len() } else { part.clone() };
    let (ft, win) = (Fourier::new(n), bell(n));
    let bins = n / 2 + 1;
    let hop = n / 2;
    let count = (r.len() / hop).max(1);
    let energy: Vec<f64> = (0..count).map(|i| {
        let a = r.start + i * hop;
        s.ch.iter().flat_map(|c| &c.data[a..(a + n).min(r.end)]).map(|v| (*v as f64).powi(2)).sum::<f64>() / (n * s.ch.len()) as f64
    }).collect();
    w.at(0.1)?;
    // Moments of pure nothing (below 16 bits) are gaps, not the noise.
    let real = |e: f64| e > 1e-10;
    let long = (s.rate as usize / 2 / hop).clamp(1, count);
    let quiet = (0..=count - long).filter(|a| energy[*a..a + long].iter().all(|e| real(*e)))
        .min_by(|a, b| energy[*a..a + long].iter().sum::<f64>().total_cmp(&energy[*b..b + long].iter().sum::<f64>()));
    let Some(quiet) = quiet else { return Ok(vec![vec![0.0; bins]; s.ch.len()]) };
    let level = energy[quiet..quiet + long].iter().sum::<f64>() / long as f64;
    let power = |c: usize, i: usize, z: &mut Vec<(f32, f32)>| {
        let a = r.start + i * hop;
        z.clear();
        z.extend(win.iter().enumerate().map(|(k, g)| (if a + k < r.end { s.ch[c].data[a + k] * g } else { 0.0 }, 0.0)));
        ft.run(z);
    };
    // Every frame that is about as quiet as the quietest stretch helps.
    let still: Vec<usize> = (0..count).filter(|i| real(energy[*i]) && ((quiet..quiet + long).contains(i) || energy[*i] < level * 1.4)).collect();
    let still: Vec<usize> = still.iter().step_by((still.len() / 600).max(1)).copied().collect();
    let some: Vec<usize> = (0..count).filter(|i| real(energy[*i])).collect();
    let some: Vec<usize> = some.iter().step_by((some.len() / 1500).max(1)).copied().collect();
    let mut z = vec![];
    let mut all = vec![];
    for c in 0..s.ch.len() {
        let mut mean = vec![0f32; bins];
        for i in &still {
            power(c, *i, &mut z);
            mean.iter_mut().zip(&z).for_each(|(m, z)| *m += (z.0 * z.0 + z.1 * z.1) / still.len() as f32);
        }
        let mut grid = vec![0f32; bins * some.len()];
        for (k, i) in some.iter().enumerate() {
            if k % 64 == 0 {
                w.at(0.1 + 0.9 * (c as f32 + k as f32 / some.len() as f32) / s.ch.len() as f32)?;
            }
            power(c, *i, &mut z);
            for b in 0..bins {
                grid[b * some.len() + k] = z[b].0 * z[b].0 + z[b].1 * z[b].1;
            }
        }
        for (b, m) in mean.iter_mut().enumerate() {
            let row = &mut grid[b * some.len()..(b + 1) * some.len()];
            let at = row.len() / 10;
            let low = *row.select_nth_unstable_by(at, f32::total_cmp).1;
            // For pure noise a tenth of all moments lies below 0.105 of the mean.
            *m = m.min(low / 0.105 * 1.6);
        }
        // Single frequencies are guessed badly; their neighbours help.
        all.push((0..bins).map(|b| { let r = b.saturating_sub(2)..(b + 3).min(bins); mean[r.clone()].iter().sum::<f32>() / r.len() as f32 }).collect());
    }
    Ok(all)
}

/// `less`: by how many dB the noise goes down. `sure`: how far above the noise something must be to count as sound, dB.
fn hiss(x: &mut Many, rate: u32, noise: &[Vec<f32>], less: f32, sure: f32, smooth: f32, w: Way) -> Result<(), String> {
    if less <= 0.0 {
        return Ok(());
    }
    let n = frame(rate);
    let bins = n / 2 + 1;
    let floor = from_db(-less);
    let over = 10f32.powf(sure / 10.0);
    let wide = smooth.round() as usize;
    let mut old = vec![vec![0f32; bins]; x.len()];
    let mut g = vec![0f32; bins];
    let mut sum = vec![0f32; bins + 1];
    frequencies(x, n, w, |z| for (c, z) in z.iter_mut().enumerate() {
        for b in 0..bins {
            let p = z[b].0 * z[b].0 + z[b].1 * z[b].1;
            let seen = p / (noise[c][b] + 1e-20);
            let now = (seen - over).max(0.0);
            // Mostly what the moment before left over: this keeps single specks of noise from chirping. A sudden loud
            // sound counts at once.
            let clear = if now > over * 6.0 { now } else { 0.95 * old[c][b] + 0.05 * now };
            g[b] = clear / (1.0 + clear);
            old[c][b] = g[b] * g[b] * seen.min(1e6);
        }
        if wide > 0 {
            for b in 0..bins {
                sum[b + 1] = sum[b] + g[b];
            }
            for b in 0..bins {
                let (a, e) = (b.saturating_sub(wide), (b + wide + 1).min(bins));
                // A clear tone keeps its place; its surroundings are smoothed.
                g[b] = g[b].max((sum[e] - sum[a]) / (e - a) as f32);
            }
        }
        for b in 0..bins {
            let k = floor + (1.0 - floor) * g[b];
            z[b] = (z[b].0 * k, z[b].1 * k);
        }
    })
}

// ---------------------------------------------------------------- humming

/// Looks for the exact place of a steady tone near 50 or 60 Hz and its overtones. A bass note comes and goes; humming is
/// there in nearly every moment.
fn find_hum(s: &Sound, part: &Range<usize>, base: f64, w: Way) -> Result<Option<f64>, String> {
    let r = part.clone();
    if s.rate < 2000 || r.len() < s.rate as usize * 6 {
        return Ok(None);
    }
    let by = (s.rate / 1500).max(1) as usize;
    let low: Vec<f64> = r.clone().step_by(by).map(|a| s.ch.iter().flat_map(|c| &c.data[a..(a + by).min(r.end)]).map(|v| *v as f64).sum::<f64>()).collect();
    let rate = s.rate as f64 / by as f64;
    let size = (rate * 4.0) as usize;
    let count = ((low.len() - size) / (size / 2) + 1).min(16);
    let starts: Vec<usize> = (0..count).map(|i| if count == 1 { 0 } else { i * (low.len() - size) / (count - 1) }).collect();
    let win: Vec<f64> = (0..size).map(|i| 0.5 - 0.5 * (TAU * i as f64 / size as f64).cos()).collect();
    let power = |a: usize, f: f64| {
        let k = 2.0 * (TAU * f / rate).cos();
        let (mut s1, mut s2) = (0.0, 0.0);
        for (v, g) in low[a..a + size].iter().zip(&win) {
            (s1, s2) = (v * g + k * s1 - s2, s1);
        }
        s1 * s1 + s2 * s2 - k * s1 * s2
    };
    let mut best = (0.0, 0.0);
    // How much each overtone stands out from the strongest of its surroundings, at its nearly weakest moment. A steady beat
    // makes a whole comb of lines and does not stand out.
    let around: Vec<Vec<f64>> = (1..=4).map(|h| starts.iter().map(|a| (-6..=6).filter(|o: &i32| *o != 0).map(|o| power(*a, base * h as f64 + (1.3 * o.signum() as f64) + 0.4 * o as f64)).fold(1e-12, f64::max)).collect()).collect();
    for i in -30..=30 {
        w.at((i + 30) as f32 / 61.0)?;
        let f = base + i as f64 * 0.04;
        let mut score = 0.0;
        for h in 1..=4 {
            let mut q: Vec<f64> = starts.iter().zip(&around[h - 1]).map(|(a, n)| power(*a, f * h as f64) / n).collect();
            q.sort_by(f64::total_cmp);
            score += (1.0 + q[q.len() / 5]).ln();
        }
        if score > best.0 {
            best = (score, f);
        }
    }
    if best.0 <= 3.0 {
        return Ok(None);
    }
    // The exact place: where the most of it is, all moments and overtones together.
    let strong = |f: f64| (1..=4).map(|h| starts.iter().map(|a| power(*a, f * h as f64)).sum::<f64>()).sum::<f64>();
    Ok((-12..=12).map(|i| best.1 + i as f64 * 0.005).map(|f| (strong(f), f)).max_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1))
}

/// For recordings: the exact place of the humming, if there is any.
pub fn where_it_hums(s: &Sound, base: f64) -> Option<f64> {
    find_hum(s, &(0..s.len()), base, Way { p: &Progress::default(), from: 0.0, to: 1.0 }).ok()?
}
/// Eight tones, 36 dB down.
pub fn hum_filters(rate: u32, base: f64) -> Vec<Filter> {
    let r = rate as f64;
    (1..=8).map(|h| base * h as f64).filter(|f| *f < r * 0.45).map(|f| Filter::dip(r, f, 1.5 + f * 0.004, 0.016)).collect()
}
/// Takes steady noise down by `less` dB. It is learned from `room` (nobody speaks there), or from the quietest moment.
pub fn clean(s: &Sound, room: Option<&Sound>, less: f32) -> Sound {
    clean_in(s, room, less, 30_000_000 / s.ch.len().max(1))
}
fn clean_in(s: &Sound, room: Option<&Sound>, less: f32, size: usize) -> Sound {
    let room = room.filter(|r| r.rate == s.rate && r.ch.len() >= s.ch.len() && r.len() > r.rate as usize / 2);
    if room.is_none() {
        // Without one quiet moment the "noise" would be the voice or the music itself.
        let mut l: Vec<f32> = s.ch[0].data.chunks((s.rate as usize / 5).max(1)).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).collect();
        l.sort_by(f32::total_cmp);
        if l.len() < 10 || l[l.len() / 30] * 3.2 > l[l.len() * 9 / 10] {
            return s.clone();
        }
    }
    let from = room.unwrap_or(s);
    let p = Progress::default();
    let w = Way { p: &p, from: 0.0, to: 1.0 };
    let known = Known { pieces: true, ..Known::default() };
    let Ok(noise) = learn(from, &(0..from.len()), w) else { return s.clone() };
    let _ = known.noise.set(noise);
    in_pieces(s, &(0..s.len()), Kind::Hiss, &[less, 6.0, 3.0], &known, w, size).map_or(s.clone(), |(ch, _)| Sound { ch, ..s.clone() })
}
/// Nothing is louder than `top` dB afterwards.
pub fn limit(s: &Sound, top: f32) -> Sound {
    let known = Known { pieces: true, ..Known::default() };
    if s.len() == 0 {
        return s.clone();
    }
    in_pieces(s, &(0..s.len()), Kind::Limiter, &[top, 80.0], &known, Way { p: &Progress::default(), from: 0.0, to: 1.0 }, 30_000_000 / s.ch.len().max(1)).map_or(s.clone(), |(ch, _)| Sound { ch, ..s.clone() })
}

/// `width`: how many Hz around each tone go too; narrow when the place is known exactly.
fn hum(x: &mut Many, rate: u32, base: f64, width: f64, tones: usize, less: f32, w: Way) -> Result<(), String> {
    let r = rate as f64;
    let set: Vec<Filter> = (1..=tones).map(|h| base * h as f64).filter(|f| *f < r * 0.45).map(|f| Filter::dip(r, f, width + f * 0.004, from_db(-less) as f64)).collect();
    let n = x.len() as f32;
    for (i, c) in x.iter_mut().enumerate() {
        w.at(i as f32 / n)?;
        run(&set, c);
    }
    Ok(())
}

// ---------------------------------------------------------------- clicks

/// Finds samples that do not follow from the ones before them, and draws the curve anew in their place. Returns where
/// clicks were repaired.
fn clicks(x: &mut Many, rate: u32, sense: f32, longest: f32, w: Way) -> Result<Vec<usize>, String> {
    const ORDER: usize = 32;
    const BLOCK: usize = 4096;
    if sense <= 0.0 {
        return Ok(vec![]);
    }
    // From 25 times the usual surprise down to 5 times.
    let limit = 25.0 * 0.2f64.powf(sense as f64 / 100.0);
    let most = ((longest / 1000.0 * rate as f32) as usize).max(1);
    let near = (most * 2).max(256);
    let join = (rate as usize / 3000).max(4);
    let turns = x.len() as f32 * 2.0;
    let mut places: Vec<usize> = vec![];
    for (c, x) in x.iter_mut().enumerate() {
        let mut d: Vec<f64> = x.iter().map(|v| *v as f64).collect();
        let n = d.len();
        for pass in 0..2 {
            let mut start = 0;
            while start < n {
                if start % (BLOCK * 32) == 0 {
                    w.at((c as f32 * 2.0 + pass as f32 + start as f32 / n as f32) / turns)?;
                }
                let end = (start + BLOCK).min(n);
                // Look beyond the block on both sides, so that clicks at its edge are seen whole.
                let (a, b) = (start.saturating_sub(near * 2 + ORDER), (end + near * 2).min(n));
                let Some(ar) = predict(&d[a..b], ORDER) else { start = end; continue };
                let e: Vec<f64> = (a..b).map(|i| if i < a + ORDER { 0.0 } else { (0..=ORDER).map(|k| ar[k] * d[i - k]).sum::<f64>().abs() }).collect();
                // The usual surprise around every place. The beat of a drum lifts it on one side; the larger side counts.
                let usual: Vec<f64> = e.chunks(near).map(|c| { let mut c = c.to_vec(); let m = c.len() / 2; *c.select_nth_unstable_by(m, f64::total_cmp).1 }).collect();
                // The same looked at backwards. Forwards a click seems to last too long, backwards it seems to begin too
                // early; what both say is the click itself. The start of a drum surprises only forwards.
                let back: Vec<f64> = (a..b).map(|i| if i + ORDER >= b { if b == n { f64::MAX } else { 0.0 } } else { (0..=ORDER).map(|k| ar[k] * d[i + k]).sum::<f64>().abs() }).collect();
                let above = |v: f64, i: usize| {
                    let k = i / near;
                    let m = usual[k.saturating_sub(1)..(k + 2).min(usual.len())].iter().fold(1e-6, |m: f64, v| m.max(*v));
                    v > limit * m / 0.6745
                };
                let odd = |i: usize| above(e[i].min(back[i]), i);
                let mut gaps = vec![];
                let mut i = start - a;
                while i < end - a {
                    if !odd(i) {
                        i += 1;
                        continue;
                    }
                    let mut first = i;
                    let mut last = i;
                    while i < e.len() && i - last <= join {
                        if odd(i) {
                            last = i;
                        }
                        i += 1;
                    }
                    // Forwards the first sample is exact, backwards the last one.
                    first = (first.saturating_sub(join)..=first).find(|i| above(e[*i], *i)).unwrap_or(first);
                    last = (last..(last + join).min(e.len())).rev().find(|i| above(back[*i], *i)).unwrap_or(last);
                    if last - first < most {
                        gaps.push(((a + first).saturating_sub(2), (a + last + 3).min(n)));
                    }
                }
                // The first estimate still had the clicks in it. So a straight line goes in their place, then better
                // and better estimates from the clean surroundings (Janssen's method).
                for (from, to) in &gaps {
                    let (l, r) = (if *from > 0 { d[from - 1] } else { 0.0 }, if *to < n { d[*to] } else { 0.0 });
                    for i in *from..*to {
                        d[i] = l + (r - l) * (i + 1 - from) as f64 / (to - from + 1) as f64;
                    }
                    places.push(*from);
                }
                for _ in 0..if gaps.is_empty() { 0 } else { 6 } {
                    let Some(ar) = predict(&d[a..b], ORDER) else { break };
                    gaps.iter().for_each(|(from, to)| mend(&mut d, *from, *to, &ar));
                }
                start = end;
            }
        }
        x.iter_mut().zip(&d).for_each(|(x, d)| *x = *d as f32);
    }
    // One click in both channels, or mended in two steps, is one click.
    places.sort_unstable();
    places.dedup_by(|b, a| *b - *a < most + join);
    Ok(places)
}

/// Numbers that foretell a sample from the ones before it (Levinson and Durbin's method). The first is 1.
fn predict(x: &[f64], order: usize) -> Option<Vec<f64>> {
    let n = x.len();
    if n < order * 4 {
        return None;
    }
    let y: Vec<f64> = x.iter().enumerate().map(|(i, v)| v * (PI * (i as f64 + 0.5) / n as f64).sin()).collect();
    let r: Vec<f64> = (0..=order).map(|k| y[k..].iter().zip(&y).map(|(a, b)| a * b).sum()).collect();
    if r[0] < 1e-12 {
        return None;
    }
    let mut a = vec![0.0; order + 1];
    a[0] = 1.0;
    let mut err = r[0] * (1.0 + 1e-9);
    for m in 1..=order {
        let k = -(0..m).map(|j| a[j] * r[m - j]).sum::<f64>() / err;
        let old = a.clone();
        for j in 1..=m {
            a[j] = old[j] + k * old[m - j];
        }
        err *= 1.0 - k * k;
        if err <= 0.0 {
            return None;
        }
    }
    Some(a)
}

/// Fills `from..to` so that it follows best from both sides. The equations only link near neighbours, which makes them quick to solve.
fn mend(d: &mut [f64], from: usize, to: usize, a: &[f64]) {
    let (m, p) = (to - from, a.len() - 1);
    let b: Vec<f64> = (0..=p).map(|l| (0..=p - l).map(|k| a[k] * a[k + l]).sum()).collect();
    let mut y: Vec<f64> = (from..to).map(|i| -(1..=p).map(|l| b[l] * (if i >= l && i - l < from { d[i - l] } else { 0.0 } + if i + l >= to && i + l < d.len() { d[i + l] } else { 0.0 })).sum::<f64>()).collect();
    // Cholesky in a band: row i holds columns i-p to i.
    let mut l = vec![vec![0.0; p + 1]; m];
    for i in 0..m {
        for j in i.saturating_sub(p)..=i {
            let mut v = b[i - j] * if i == j { 1.0 + 1e-9 } else { 1.0 };
            for k in i.saturating_sub(p)..j {
                if j - k <= p {
                    v -= l[i][i - k] * l[j][j - k];
                }
            }
            if i == j {
                if v <= 0.0 {
                    return;
                }
                l[i][0] = v.sqrt();
            } else {
                l[i][i - j] = v / l[j][0];
            }
        }
    }
    for i in 0..m {
        for k in 1..=p.min(i) {
            y[i] -= l[i][k] * y[i - k];
        }
        y[i] /= l[i][0];
    }
    for i in (0..m).rev() {
        for k in 1..=p.min(m - 1 - i) {
            y[i] -= l[i + k][k] * y[i + k];
        }
        y[i] /= l[i][0];
    }
    // Far beyond everything around it: then the straight line that is there already is the better guess.
    let top = d[from.saturating_sub(400)..from].iter().chain(&d[to..(to + 400).min(d.len())]).fold(0.0, |m: f64, v| m.max(v.abs()));
    if y.iter().all(|v| v.is_finite() && v.abs() <= top * 1.5) {
        d[from..to].copy_from_slice(&y);
    }
}

// ---------------------------------------------------------------- the singer in the middle

fn no_voice(x: &mut Many, rate: u32, much: f32, bass: f32, w: Way) -> Result<(), String> {
    let same = |x: &Many| {
        let (a, b) = x[0].iter().zip(&x[1]).fold((0f64, 0f64), |(d, s), (l, r)| (d + ((l - r) as f64).powi(2), s + ((l + r) as f64).powi(2)));
        a < b * 1e-7
    };
    if x.len() != 2 || same(x) {
        return Err("This needs a real stereo sound. Here both sides are the same, so the singer cannot be told from the music.".into());
    }
    let n = frame(rate) * 2;
    let first = (bass * n as f32 / rate as f32).max(1.0);
    let mut share = vec![0f32; n / 2 + 1];
    frequencies(x, n, w, |z| {
        for (b, s) in share.iter_mut().enumerate() {
            let (l, r) = (z[0][b], z[1][b]);
            let mid = (l.0 + r.0).powi(2) + (l.1 + r.1).powi(2);
            let side = (l.0 - r.0).powi(2) + (l.1 - r.1).powi(2);
            *s = ((mid - side) / (mid + 1e-12)).max(0.0);
        }
        for b in 0..share.len() {
            let r = b.saturating_sub(1)..(b + 2).min(share.len());
            let k = much * share[r.clone()].iter().sum::<f32>() / r.len() as f32 * ((b as f32 / first - 0.8) / 0.4).clamp(0.0, 1.0);
            let (l, r) = (z[0][b], z[1][b]);
            let mid = ((l.0 + r.0) * 0.5 * k, (l.1 + r.1) * 0.5 * k);
            z[0][b] = (l.0 - mid.0, l.1 - mid.1);
            z[1][b] = (r.0 - mid.0, r.1 - mid.1);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects;

    const R: u32 = 44100;

    fn go(ch: Many, kind: Kind, v: &[f32]) -> (Many, String) {
        let s = Sound::new(R, ch);
        let n = s.len();
        let (o, _, note) = apply(&s, 0..n, kind, v, &Progress::default()).unwrap();
        (o.ch.iter().map(|c| c.data.to_vec()).collect(), note)
    }
    fn tone(f: f64, k: f64, secs: f64) -> Vec<f32> {
        (0..(secs * R as f64) as usize).map(|i| ((TAU * f * i as f64 / R as f64).sin() * k) as f32).collect()
    }
    fn noise(k: f32, secs: f64, seed: u32) -> Vec<f32> {
        let mut r = seed;
        (0..(secs * R as f64) as usize).map(|_| { r ^= r << 13; r ^= r >> 17; r ^= r << 5; (r as f32 / u32::MAX as f32 * 2.0 - 1.0) * k }).collect()
    }
    fn plus(a: &[f32], b: &[f32]) -> Vec<f32> {
        a.iter().zip(b).map(|(a, b)| a + b).collect()
    }
    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt() as f32
    }
    fn db(a: f32, b: f32) -> f32 {
        20.0 * (a.max(1e-9) / b.max(1e-9)).log10()
    }
    /// Loudness of one frequency.
    fn at(x: &[f32], f: f64) -> f32 {
        let (s, c) = x.iter().enumerate().fold((0.0, 0.0), |(s, c), (i, v)| { let (a, b) = (TAU * f * i as f64 / R as f64).sin_cos(); (s + a * *v as f64, c + b * *v as f64) });
        (2.0 * s.hypot(c) / x.len() as f64) as f32
    }
    /// Sung notes with pauses between them.
    fn notes(secs: f64) -> Vec<f32> {
        (0..(secs * R as f64) as usize).map(|i| {
            let t = i as f64 / R as f64;
            let f = [220.0, 277.2, 329.6, 440.0][(t / 0.8) as usize % 4];
            let u = (t / 0.8).fract();
            let k = if u < 0.7 { (u * 40.0).min(1.0) * ((0.7 - u) * 20.0).min(1.0) } else { 0.0 };
            ((1..6).map(|h| (TAU * f * h as f64 * t).sin() / h as f64).sum::<f64>() * 0.2 * k) as f32
        }).collect()
    }

    #[test]
    fn apart_and_together_changes_nothing() {
        let x = notes(1.0);
        let mut y = vec![x.clone()];
        let p = Progress::default();
        frequencies(&mut y, 2048, Way { p: &p, from: 0.0, to: 1.0 }, |_| {}).unwrap();
        assert!(x.iter().zip(&y[0]).all(|(a, b)| (a - b).abs() < 1e-5));
    }
    #[test]
    fn hiss_goes_and_music_stays() {
        let clean = notes(8.0);
        let dirty = plus(&clean, &noise(0.02, 8.0, 77));
        let (o, _) = go(vec![dirty.clone()], Kind::Hiss, &[14.0, 6.0, 3.0]);
        let rest: Vec<f32> = o[0].iter().zip(&clean).map(|(a, b)| a - b).collect();
        // A pause: seconds 0.58 to 0.78.
        let gap = (0.6 * R as f64) as usize..(0.76 * R as f64) as usize;
        let less = db(rms(&o[0][gap.clone()]), rms(&dirty[gap]));
        let error = db(rms(&rest), rms(&noise(0.02, 8.0, 77)));
        eprintln!("hiss: pauses {less:.1} dB, everything that is not the music {error:.1} dB");
        assert!(less < -11.0 && less > -15.0, "{less}");
        assert!(error < -6.0, "{error}");
    }
    #[test]
    fn hiss_leaves_a_sound_without_pauses_alone() {
        // A steady chord with a wavering loudness, no pause to learn from.
        let x: Vec<f32> = (0..R as usize * 6).map(|i| { let t = i as f64 / R as f64; ((0.6 + 0.4 * (t * 9.0).sin()) * [196.0, 247.0, 294.0, 1500.0].iter().map(|f| (TAU * f * t).sin()).sum::<f64>() * 0.15) as f32 }).collect();
        let (o, _) = go(vec![x.clone()], Kind::Hiss, &[14.0, 6.0, 3.0]);
        eprintln!("chord: {:.1} dB", db(rms(&o[0]), rms(&x)));
        assert!(db(rms(&o[0]), rms(&x)) > -3.0);
    }
    #[test]
    fn hum_is_found_and_removed() {
        let clean = notes(10.0);
        let mut x = clean.clone();
        for (h, k) in [(1.0, 0.05), (2.0, 0.03), (3.0, 0.02)] {
            x = plus(&x, &tone(50.35 * h, k, 10.0));
        }
        let (o, note) = go(vec![x], Kind::Hum, &[50.0, 6.0, 36.0]);
        eprintln!("{note}");
        assert!(note.contains("50.3"), "{note}");
        let rest: Vec<f32> = o[0].iter().zip(&clean).map(|(a, b)| a - b).skip(R as usize).collect();
        assert!(at(&rest, 50.35) < 0.0015 && at(&rest, 100.7) < 0.0015, "{} {}", at(&rest, 50.35), at(&rest, 100.7));
        eprintln!("hum: change of the music {:.1} dB", db(rms(&rest), rms(&clean)));
        assert!(db(rms(&rest), rms(&clean)) < -22.0);
        // Nothing hums here: neither in the notes nor in the made-up song with its bass.
        for s in [Sound::new(R, vec![plus(&clean, &noise(0.01, 10.0, 3))]), crate::sound::demo(30.0)] {
            for base in [50.0, 60.0] {
                let p = Progress::default();
                assert_eq!(find_hum(&s, &(0..s.len()), base, Way { p: &p, from: 0.0, to: 1.0 }).unwrap(), None);
            }
        }
    }
    #[test]
    fn clicks_are_repaired() {
        let clean = plus(&notes(6.0), &noise(0.002, 6.0, 5));
        let mut x = clean.clone();
        let mut r = 9u32;
        let mut hit = vec![];
        for i in 0..30 {
            let a = 5000 + i * 8500;
            for k in 0..(3 + i % 40) {
                r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                x[a + k] += if r & 0x8000 != 0 { 0.4 } else { -0.4 };
            }
            hit.push(a..a + 3 + i % 40);
        }
        let (o, note) = go(vec![x.clone(), x.clone()], Kind::Clicks, &[50.0, 2.0]);
        eprintln!("{note}");
        let left = hit.iter().map(|h| h.clone().map(|i| (o[0][i] - clean[i]).abs()).fold(0.0, f32::max)).fold(0.0, f32::max);
        eprintln!("clicks: worst rest {left}, each: {:?}", hit.iter().map(|h| h.clone().map(|i| ((o[0][i] - clean[i]).abs() * 1000.0) as i32).max().unwrap()).collect::<Vec<_>>());
        assert!(note.starts_with("30 clicks"), "{note}");
        assert!(left < 0.08, "{left}");
        // The rest is untouched.
        let far = (0..x.len()).filter(|i| hit.iter().all(|h| *i + 60 < h.start || *i > h.end + 60)).map(|i| (o[0][i] - x[i]).abs()).fold(0.0, f32::max);
        assert!(far == 0.0, "{far}");
        // Drums of noise that start at once are no clicks.
        let n = noise(0.5, 6.0, 8);
        let drums: Vec<f32> = clean.iter().enumerate().map(|(i, v)| v + n[i] * (-((i % 22050) as f32) / 3000.0).exp()).collect();
        let (_, note) = go(vec![drums], Kind::Clicks, &[50.0, 2.0]);
        assert_eq!(note, "No clicks were found.");
    }
    #[test]
    fn fix_my_recording() {
        let clean = notes(10.0);
        let mut x = plus(&plus(&clean, &noise(0.01, 10.0, 4)), &tone(50.0, 0.04, 10.0));
        for i in 0..20 {
            x[9000 + i * 20011] = 0.9;
        }
        let (o, note) = go(vec![x], Kind::Restore, &[50.0]);
        eprintln!("{note}");
        assert!(note.contains("20 clicks") && note.contains("Humming at 50.0"), "{note}");
        let top = o[0].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((top - from_db(-1.0)).abs() < 0.01, "{top}");
        let g = at(&o[0], 220.0) / at(&clean, 220.0);
        let rest: Vec<f32> = o[0].iter().zip(&clean).map(|(a, b)| a / g - b).collect();
        assert!(db(rms(&rest), rms(&clean)) < -20.0, "{}", db(rms(&rest), rms(&clean)));
    }
    #[test]
    fn clearer_speech() {
        // A dull voice with noise: the pauses become quieter against the voice, the upper tones louder against the lower ones.
        let clean: Vec<f32> = { let mut c = notes(10.0); run(&[Filter::shelf(R as f64, 900.0, -14.0, true)], &mut c); c };
        let x = plus(&clean, &noise(0.004, 10.0, 21));
        let (o, _) = go(vec![x.clone()], Kind::Voice, &[50.0]);
        let r = |x: &[f32], a: f64, b: f64| rms(&x[(a * R as f64) as usize..(b * R as f64) as usize]);
        let gap = |x: &[f32]| db(r(x, 0.8, 1.3), r(x, 0.62, 0.76));
        let high = |x: &[f32]| { let n = &x[(2.45 * R as f64) as usize..(2.9 * R as f64) as usize]; db(at(n, 2200.0), at(n, 440.0)) };
        eprintln!("speech: voice above pauses {:.1} -> {:.1} dB, high tones {:.1} -> {:.1} dB", gap(&x), gap(&o[0]), high(&x), high(&o[0]));
        assert!(gap(&o[0]) > gap(&x) + 5.0 && high(&o[0]) > high(&x) + 2.0);
        assert!(o[0].iter().all(|v| v.abs() <= from_db(-1.0) + 1e-6));
    }
    #[test]
    fn equalizer_does_what_the_knobs_say() {
        for (i, f) in [(0, 45.0), (1, 170.0), (2, 400.0), (3, 1000.0), (4, 2500.0), (5, 6000.0), (6, 16000.0)] {
            let mut v = [0.0; 7];
            v[i] = 9.0;
            let x = tone(f, 0.1, 1.0);
            let up = db(rms(&go(vec![x.clone()], Kind::Equalizer, &v).0[0][4000..]), rms(&x));
            assert!((up - 9.0).abs() < 1.2, "band {i}: {up}");
            // Far away nothing changes.
            let far = tone(if f < 800.0 { 9000.0 } else { 50.0 }, 0.1, 1.0);
            assert!(db(rms(&go(vec![far.clone()], Kind::Equalizer, &v).0[0][4000..]), rms(&far)).abs() < 0.6, "band {i}");
        }
        let line: Vec<f32> = (0..10).map(|v| v as f32 / 10.0).collect();
        assert_eq!(go(vec![line], Kind::Reverse, &[]).0[0][..2], [0.9, 0.8]);
        let x = notes(1.0);
        assert_eq!(go(vec![x.clone()], Kind::Equalizer, &[0.0; 7]).0[0], x);
    }
    #[test]
    fn loudness_tools() {
        // 20 dB between quiet and loud become less.
        let x = [tone(500.0, 0.05, 2.0), tone(500.0, 0.5, 2.0)].concat();
        let (o, _) = go(vec![x.clone()], Kind::Compressor, &[-20.0, 4.0, 5.0, 100.0, 0.0]);
        let (q, l) = (rms(&o[0][R as usize..R as usize * 2 - 9]), rms(&o[0][R as usize * 3..]));
        let gap = db(l, q);
        eprintln!("compressor: 20 dB became {gap:.1}");
        assert!(gap > 8.0 && gap < 12.0);
        // Never above the ceiling, and quiet places stay as they are.
        let d = crate::sound::demo(8.0).shaped(0..8 * R as usize, |x, _| x * 3.0);
        let (o, _) = go(d.ch.iter().map(|c| c.data.to_vec()).collect(), Kind::Limiter, &[-1.0, 60.0]);
        assert!(o.iter().flatten().all(|v| v.abs() <= from_db(-1.0) + 1e-6));
        let quiet = tone(300.0, 0.3, 1.0);
        assert!(go(vec![quiet.clone()], Kind::Limiter, &[-1.0, 60.0]).0[0].iter().zip(&quiet).all(|(a, b)| (a - b).abs() < 1e-6));
        // The gate: the pause becomes silent, the words stay from their first moment.
        let x = plus(&[vec![0.0; R as usize], tone(400.0, 0.3, 1.0), vec![0.0; R as usize]].concat(), &noise(0.002, 3.0, 6));
        let (o, _) = go(vec![x.clone()], Kind::Gate, &[-45.0, 3.0, 180.0, 200.0]);
        let r = R as usize;
        assert!(o[0][..r - 400].iter().all(|v| *v == 0.0) && o[0][r * 5 / 2..].iter().all(|v| *v == 0.0));
        assert!((r + 40..r * 2).all(|i| (o[0][i] - x[i]).abs() < 1e-3));
    }
    #[test]
    fn speed_keeps_the_height_and_pitch_keeps_the_length() {
        for by in [50.0, 85.0, 115.0, 200.0] {
            let x = tone(440.0, 0.4, 3.0);
            let (o, _) = go(vec![x.clone(), x.clone()], Kind::Speed, &[by]);
            assert_eq!(o[0].len(), (x.len() as f64 * 100.0 / by as f64).round() as usize);
            let mid = &o[1][R as usize / 4..o[1].len() - R as usize / 4];
            // Within two hundredths of a semitone nobody hears a difference.
            let k = (-10..=10).map(|c| at(mid, 440.0 * 2f64.powf(c as f64 / 6000.0))).fold(0.0, f32::max);
            eprintln!("speed {by}: tone {k:.3} of 0.4, all {:.3}", rms(mid) * 1.4142);
            assert!(k > 0.36 && (rms(mid) * 1.4142 - 0.4).abs() < 0.03, "{by}: {k}");
        }
        for by in [-4.0, 8.0, 12.0] {
            let x = tone(440.0, 0.4, 2.0);
            let (o, _) = go(vec![x.clone()], Kind::Pitch, &[by]);
            assert_eq!(o[0].len(), x.len());
            let k = (-10..=10).map(|c| at(&o[0][R as usize / 4..R as usize * 7 / 4], 440.0 * 2f64.powf(by as f64 / 12.0 + c as f64 / 6000.0))).fold(0.0, f32::max);
            eprintln!("pitch {by}: {k:.3} of 0.4");
            assert!(k > 0.36, "{by}: {k}");
        }
    }
    #[test]
    fn echo_and_room_ring_on() {
        let mut x = vec![0f32; R as usize];
        x[100] = 0.8;
        let (o, _) = go(vec![x.clone()], Kind::Echo, &[350.0, 50.0, 40.0]);
        let gap = (0.35 * R as f32) as usize;
        assert!((o[0][100 + gap] - 0.32).abs() < 1e-5 && (o[0][100 + 2 * gap] - 0.16).abs() < 1e-5);
        assert!(o[0].len() > x.len());
        let (o, _) = go(vec![x.clone(), x.clone()], Kind::Room, &[65.0, 2.0, 100.0]);
        let part = |a: f64| rms(&o[0][(a * R as f64) as usize..((a + 0.1) * R as f64) as usize]);
        let fall = db(part(1.2), part(0.2));
        eprintln!("room of 2 s: {fall:.1} dB in one second");
        // The high tones go faster, so a little more than 30 dB.
        assert!(fall < -26.0 && fall > -45.0);
        let n = noise(0.2, 3.0, 11);
        let (o, _) = go(vec![n.clone(), n.clone()], Kind::Room, &[65.0, 2.0, 100.0]);
        let loud = db(rms(&o[0][R as usize * 2..R as usize * 3]), rms(&n));
        eprintln!("room alone against the sound: {loud:.1} dB");
        assert!(loud.abs() < 7.0);
    }
    #[test]
    fn singer_in_the_middle_goes() {
        let (voice, left, right) = (tone(700.0, 0.3, 3.0), tone(400.0, 0.2, 3.0), tone(1100.0, 0.2, 3.0));
        let bass = tone(80.0, 0.3, 3.0);
        let mid = plus(&voice, &bass);
        let (o, _) = go(vec![plus(&mid, &left), plus(&mid, &right)], Kind::NoVoice, &[100.0, 140.0]);
        let m = &o[0][R as usize / 2..R as usize * 5 / 2];
        eprintln!("voice {:.4} of 0.3, guitar {:.3} of 0.2, bass {:.3} of 0.3", at(m, 700.0), at(m, 400.0), at(m, 80.0));
        assert!(at(m, 700.0) < 0.02 && at(m, 400.0) > 0.18 && at(m, 80.0) > 0.27);
        let s = Sound::new(R, vec![voice.clone(), voice]);
        assert!(apply(&s, 0..s.len(), Kind::NoVoice, &[100.0, 140.0], &Progress::default()).is_err());
    }
    /// Every effect with every ready-made choice, on many kinds of sound: no crash, no broken numbers, the rest untouched,
    /// and a piece for listening is the same as that piece of the result.
    #[test]
    fn all_of_them_on_everything() {
        let demo = crate::sound::demo(7.0);
        let sounds = [
            ("song", demo.clone()), ("mono", demo.in_channels(1)), ("silence", Sound::new(R, vec![vec![0.0; 30000]; 2])), ("one sample", Sound::new(R, vec![vec![0.5]; 2])), ("short", demo.part(0..700)),
            ("slow rate", demo.at_rate(8000)), ("quick rate", Sound { rate: 192_000, ..demo.clone() }), ("three channels", demo.in_channels(3)), ("too loud", demo.shaped(0..demo.len(), |x, _| x * 8.0)),
        ];
        // One job for each sound and effect, shared by all processor cores.
        let jobs: Vec<_> = sounds.iter().flat_map(|s| effects::ALL.iter().filter(|e| !e.ai).map(move |e| (s, e))).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|t| for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2)) {
            t.spawn(|| while let Some(((name, s), e)) = jobs.get(next.fetch_add(1, Relaxed)) {
                let start: Vec<f32> = e.knobs.iter().map(|k| k.start).collect();
                let low: Vec<f32> = e.knobs.iter().map(|k| k.from).collect();
                let high: Vec<f32> = e.knobs.iter().map(|k| k.to).collect();
                for v in e.presets.iter().map(|p| p.1.to_vec()).chain([start, low, high]) {
                    let n = s.len();
                    for part in [0..n, n / 3..n * 2 / 3] {
                        if part.is_empty() {
                            continue;
                        }
                        let (o, r, _) = match apply(s, part.clone(), e.kind, &v, &Progress::default()) {
                            Ok(x) => x,
                            Err(m) => { assert!(!m.is_empty()); continue }
                        };
                        assert!(o.ch.iter().all(|c| c.data.iter().all(|v| v.is_finite())), "{name} / {}", e.name);
                        assert_eq!(o.ch.len(), s.ch.len());
                        assert_eq!(o.ch[0].data[..part.start], s.ch[0].data[..part.start], "{name} / {}", e.name);
                        if !matches!(e.kind, Kind::Echo | Kind::Room) {
                            assert_eq!(o.ch[0].data[r.end..], s.ch[0].data[part.end..], "{name} / {}", e.name);
                        }
                    }
                }
            });
        });
        let s = &sounds[0].1;
        for e in effects::ALL.iter().filter(|e| !e.ai && !matches!(e.kind, Kind::Speed | Kind::Pitch | Kind::Restore | Kind::Voice | Kind::Echo | Kind::Room)) {
            let v: Vec<f32> = e.knobs.iter().map(|k| k.start).collect();
            let n = s.len();
            let piece = n / 2..n / 2 + 40000;
            let a = apply(s, 0..n, e.kind, &v, &Progress::default()).unwrap().0.part(piece.clone());
            let b = trial(s, 0..n, piece, e.kind, &v, &Progress::default()).unwrap().0;
            let off = a.ch[0].data.iter().zip(b.ch[0].data.iter()).map(|(a, b)| a - b).collect::<Vec<_>>();
            assert!(db(rms(&off), rms(&a.ch[0].data)) < -25.0 || e.kind == Kind::Silence, "{}: {}", e.name, db(rms(&off), rms(&a.ch[0].data)));
        }
        let p = Progress::default();
        p.cancel.store(true, Relaxed);
        assert_eq!(apply(s, 0..s.len(), Kind::Hiss, &[14.0, 6.0, 3.0], &p).err(), Some(String::new()));
    }
    #[test]
    fn long_sounds_in_pieces_sound_the_same() {
        let s = Sound { ..crate::sound::demo(40.0) };
        let p = Progress::default();
        let w = Way { p: &p, from: 0.0, to: 1.0 };
        let some = 30_000..s.len() - 20_000;
        // Echo, room, speed and pitch flow through in one way, however long the sound is.
        let list = effects::ALL.iter().filter(|e| !e.ai && !matches!(e.kind, Kind::Speed | Kind::Pitch | Kind::Echo | Kind::Room));
        for (e, part) in list.flat_map(|e| [(e, some.clone()), (e, 0..s.len())]) {
            let mut v: Vec<f32> = e.knobs.iter().map(|k| k.start).collect();
            if e.kind == Kind::Equalizer {
                v[1] = 6.0;
            }
            let (a, _, n) = apply_in(&s, part.clone(), e.kind, &v, w, usize::MAX / 2).unwrap();
            let (b, _, m) = apply_in(&s, part.clone(), e.kind, &v, w, 500_000).unwrap();
            assert_eq!((a.len(), b.len()), (s.len(), s.len()));
            let off: Vec<f32> = a.ch.iter().zip(&b.ch).flat_map(|(a, b)| a.data.iter().zip(b.data.iter()).map(|(a, b)| a - b)).collect();
            let worst = off.iter().fold(0f32, |m, v| m.max(v.abs()));
            println!("{}: worst {worst:.1e}, {n} / {m}", e.name);
            assert!(worst < 1e-3, "{}: {worst}", e.name);
            assert_eq!(n, m);
        }
    }
    #[test]
    fn recordings_in_pieces_sound_the_same() {
        let s = crate::sound::demo(40.0);
        let hiss = noise(0.004, 40.0, 3);
        // Half of it is a pause, so that there is something to learn from.
        let s = Sound::new(s.rate, s.ch.iter().map(|c| c.data.iter().zip(&hiss).enumerate().map(|(i, (v, h))| if i / 90_000 % 2 == 0 { *h } else { v + h }).collect()).collect());
        let room = Sound::new(s.rate, vec![noise(0.004, 2.0, 9); 2]);
        for r in [None, Some(&room)] {
            let (a, b) = (clean_in(&s, r, 20.0, usize::MAX / 2), clean_in(&s, r, 20.0, 500_000));
            let worst = a.ch.iter().zip(&b.ch).flat_map(|(a, b)| a.data.iter().zip(b.data.iter()).map(|(a, b)| (a - b).abs())).fold(0f32, f32::max);
            let quiet = db(rms(&b.ch[0].data[20_000..80_000]), rms(&s.ch[0].data[20_000..80_000]));
            println!("worst {worst:.1e}, pause {quiet:.1} dB");
            assert!(worst < 1e-3 && quiet < -12.0 && a.len() == s.len() && b.len() == s.len());
        }
    }
    /// Needs the model.
    #[test]
    fn clear_voice_in_pieces() {
        if !crate::ai::VOICE.here() {
            return;
        }
        let s = crate::sound::demo(40.0);
        let p = Progress::default();
        let w = Way { p: &p, from: 0.0, to: 1.0 };
        let (a, ..) = apply_in(&s, 0..s.len(), Kind::SmartVoice, &[60.0, 0.0], w, usize::MAX / 2).unwrap();
        let (b, ..) = apply_in(&s, 0..s.len(), Kind::SmartVoice, &[60.0, 0.0], w, 1_000_000).unwrap();
        let off: Vec<f32> = a.ch[0].data.iter().zip(b.ch[0].data.iter()).map(|(a, b)| a - b).collect();
        println!("difference {:.1} dB", db(rms(&off), rms(&a.ch[0].data)));
        for (i, o) in off.chunks(R as usize * 2).enumerate() { println!("{} s: {:.0} dB", i * 2, db(rms(o), rms(&a.ch[0].data))) }
        assert!(a.len() == b.len() && db(rms(&off), rms(&a.ch[0].data)) < -30.0);
    }
}
