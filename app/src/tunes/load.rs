//! Opens MOD, S3M, XM and IT. Every number in a file may be wrong: nothing is read without looking whether it is there.

use super::song::*;
use std::sync::Arc;

struct Bytes<'a>(&'a [u8]);
impl Bytes<'_> {
    fn u8(&self, at: usize) -> u8 { self.0.get(at).copied().unwrap_or(0) }
    fn u16(&self, at: usize) -> usize { self.u8(at) as usize | (self.u8(at + 1) as usize) << 8 }
    fn b16(&self, at: usize) -> usize { self.u8(at + 1) as usize | (self.u8(at) as usize) << 8 }
    fn u32(&self, at: usize) -> usize { self.u16(at) | self.u16(at + 2) << 16 }
    fn text(&self, at: usize, n: usize) -> String {
        // The letters of DOS: only the plain ones are sure.
        let t: String = self.part(at, n).iter().take_while(|b| **b != 0).map(|b| if (32..127).contains(b) { *b as char } else { ' ' }).collect();
        t.trim_end().into()
    }
    fn part(&self, at: usize, n: usize) -> &[u8] {
        let from = at.min(self.0.len());
        &self.0[from..from + n.min(self.0.len() - from)]
    }
    fn is(&self, at: usize, what: &[u8]) -> bool { self.part(at, what.len()) == what }
}

/// What was read, and what the user should know about it.
pub struct Loaded { pub song: Song, pub notes: Vec<String> }

pub fn open(file: &std::path::Path) -> Result<Loaded, String> {
    let size = std::fs::metadata(file).map_err(|e| format!("The file cannot be read: {e}"))?.len();
    if size > 256 << 20 {
        return Err("This file is far too large for tracker music.".into());
    }
    let data = std::fs::read(file).map_err(|e| format!("The file cannot be read: {e}"))?;
    let mut l = read(&data)?;
    if l.song.name.trim().is_empty() {
        l.song.name = file.file_stem().map_or("Nameless".into(), |s| s.to_string_lossy().into());
    }
    Ok(l)
}

pub fn read(data: &[u8]) -> Result<Loaded, String> {
    let b = Bytes(data);
    let mut l = if b.is(0, b"Extended Module: ") { xm(&b)? } else if b.is(0, b"IMPM") { it(&b)? } else if b.is(44, b"SCRM") { s3m(&b)? } else { amiga(&b)? };
    let s = &mut l.song;
    let n = s.channels.len();
    if s.patterns.is_empty() {
        s.patterns.push(Arc::new(Pattern { name: "Pattern 0".into(), color: 0, rows: ROWS, cells: vec![EMPTY; ROWS * n] }));
    }
    // Patterns the order asks for but the file does not have are empty ones.
    let most = s.order.iter().copied().max().unwrap_or(0).min(255);
    while s.patterns.len() <= most {
        s.patterns.push(Arc::new(Pattern { name: format!("Pattern {}", s.patterns.len()), color: s.patterns.len() % 6, rows: ROWS, cells: vec![EMPTY; ROWS * n] }));
    }
    s.order.retain(|o| *o < s.patterns.len());
    if s.order.is_empty() {
        s.order.push(0);
    }
    s.restart = if s.restart < s.order.len() { s.restart } else { 0 };
    s.speed = s.speed.max(1);
    s.bpm = s.bpm.clamp(32.0, 255.0);
    for i in &mut s.instruments {
        // What a nameless instrument is called by its sample.
        if i.name.trim().is_empty() && let Some(n) = i.main_sample().and_then(|m| s.samples.get(m)).map(|s| s.name.clone()) {
            Arc::make_mut(i).name = n;
        }
    }
    s.settle();
    Ok(l)
}

fn empty(kind: Kind, name: String, channels: Vec<Channel>) -> Song {
    Song { kind, name, speed: 6, bpm: 125.0, root: 0, scale: 4, channels, patterns: vec![], order: vec![], restart: 0, samples: vec![], instruments: vec![], layers: vec![], gvol: 1.0, mix: 1.0,
        linear: false, old_effects: false, own_glide: true, fast_slides: false, amiga: false, plain: kind != Kind::Xm, st3: false, old_plug: false, macros: Default::default() }
}
fn pattern(i: usize, rows: usize, cells: Vec<Cell>) -> Arc<Pattern> {
    Arc::new(Pattern { name: format!("Pattern {i}"), color: i % 6, rows, cells })
}
fn chan(i: usize, vol: f32, pan: f32) -> Channel {
    Channel::new(format!("Channel {}", i + 1), 0, vol, pan)
}
fn whole(from: usize, to: usize, len: usize, on: bool, ping: bool) -> Loop {
    let to = to.min(len);
    Loop { on: on && from < to, ping, from: from.min(to), to }
}

fn bytes8(d: &[u8], signed: bool) -> Vec<f32> {
    d.iter().map(|b| if signed { *b as i8 as f32 / 128.0 } else { (*b as f32 - 128.0) / 128.0 }).collect()
}
fn bytes16(d: &[u8], signed: bool, big: bool) -> Vec<f32> {
    d.chunks_exact(2).map(|b| {
        let v = if big { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) };
        if signed { v as i16 as f32 / 32768.0 } else { (v as f32 - 32768.0) / 32768.0 }
    }).collect()
}

// ---------------------------------------------------------------- MOD

/// The first songs of this kind (Soundtracker on the Amiga, 1987 and after) have 15 sounds and no mark that says what they are.
/// Everything in them must make sense before they are taken for one. Gives the number of patterns.
fn early(b: &Bytes) -> Option<usize> {
    let d = b.0;
    let len = b.u8(470) as usize;
    if d.len() < 600 + 1024 || !(1..=128).contains(&len) || b.u8(471) > 220 { return None }
    let text = |t: &[u8]| t.iter().take_while(|c| **c != 0).all(|c| *c >= 32);
    if !text(&d[..20]) { return None }
    let mut sounds = 0;
    for h in (20..470).step_by(30) {
        if !text(&d[h..h + 22]) || b.u8(h + 24) != 0 || b.u8(h + 25) > 64 { return None }
        sounds += b.b16(h + 22) * 2;
    }
    if sounds == 0 || d[472..472 + len].iter().any(|p| *p > 63) { return None }
    // Places behind the end of the song may hold rubbish, or patterns that are in the file all the same.
    let most = |n: usize| d[472..472 + n].iter().copied().max().unwrap_or(0) as usize + 1;
    let n = if most(128) <= 64 && 600 + most(128) * 1024 + sounds <= d.len() + 64 { most(128) } else { most(len) };
    if d.len() < 600 + n * 1024 { return None }
    d[600..600 + n * 1024].chunks_exact(4).all(|c| { let p = (c[0] as usize & 15) << 8 | c[1] as usize; c[0] < 16 && (p == 0 || (100..=1000).contains(&p)) }).then_some(n)
}

fn amiga(b: &Bytes) -> Result<Loaded, String> {
    let tag = b.part(1080, 4);
    let num = |d: u8| (d as char).to_digit(10).map(|d| d as usize);
    let channels = match tag {
        b"M.K." | b"M!K!" | b"M&K!" | b"N.T." | b"FLT4" | b"NSMS" | b"PATT" | b"LARD" => Some(4),
        b"CD81" | b"OKTA" | b"OCTA" => Some(8),
        [d, b'C', b'H', b'N'] => num(*d),
        [d, e, b'C', b'H'] | [d, e, b'C', b'N'] => num(*d).zip(num(*e)).map(|(d, e)| d * 10 + e),
        [b'T', b'D', b'Z', d] => num(*d),
        _ => None,
    }.filter(|n| (1..=64).contains(n));
    let old = if channels.is_none() { early(b) } else { None };
    // Where things lie: number of sounds, list of patterns, first pattern.
    let (sounds, list, first) = if old.is_some() { (15, 472, 600) } else { (31, 952, 1084) };
    let Some(n) = channels.or(old.map(|_| 4)) else { return Err("This is not a MOD, S3M, XM or IT file, or a kind that is not known here yet.".into()) };
    if b.0.len() < first + 256 * n {
        return Err("The file is cut off: not even its first pattern is there.".into());
    }
    let mut s = empty(Kind::Mod, b.text(0, 20), (0..n).map(|i| chan(i, 1.0, if matches!(i % 4, 0 | 3) { -0.5 } else { 0.5 })).collect());
    let len = (b.u8(list - 2) as usize).clamp(1, 128);
    s.order = (0..len).map(|i| b.u8(list + i) as usize).collect();
    let second = b.u8(list - 1) as usize;
    if old.is_none() { s.restart = match second { 127 => 0, r => r } }
    // There this number is the tempo; 120 means the usual one, others set the timer of the Amiga.
    else if !matches!(second, 0 | 120) { s.bpm = (709379.0 * 2.5 / ((240 - second) as f32 * 122.0)).round() }
    // Patterns beyond the song's length exist too, as long as the file has room for them.
    let count = old.unwrap_or_else(|| (0..128).map(|i| b.u8(list + i) as usize).max().unwrap_or(0) + 1);
    let size = n * 4 * 64;
    let mut inside = true;
    // The very first version knew two effects only: 1 was the chord flicker, 2 bent the note up or down.
    let fx = |i: usize| (b.u8(first + i * 4 + 2) & 15, b.u8(first + i * 4 + 3));
    let oldest = old.is_some() && (0..count * 256).all(|i| matches!(fx(i), (0, 0) | (1 | 2, _))) && (0..count * 256).any(|i| matches!(fx(i), (1, p) if p & 15 > 0 && p >> 4 > 0));
    for p in 0..count {
        let at = first + p * size;
        let cells = (0..64 * n).map(|i| {
            let c = b.part(at + i * 4, 4);
            let [x, y, z, w] = c.try_into().unwrap_or([0u8; 4]);
            let period = ((x & 15) as usize) << 8 | y as usize;
            let note = if period == 0 { NONE } else { (MIDDLE as f32 + 12.0 * (428.0 / period as f32).log2()).round().clamp(1.0, TOP as f32) as u8 };
            inside &= period == 0 || (113..=856).contains(&period);
            let (fx, par) = match (z & 15, w) {
                (1, _) if oldest => (0, w),
                (2, _) if oldest => if w >> 4 > 0 { (2, w >> 4) } else { (1, w & 15) },
                // Later only the filter switch had this number, and a tempo was not known.
                (14, _) if old.is_some() => (0, 0),
                (15, _) if old.is_some() => (15, w & 31),
                other => other,
            };
            Cell { note, ins: x & 0xF0 | z >> 4, vol: NO_VOL, fx, par }
        }).collect();
        s.patterns.push(pattern(p, 64, cells));
    }
    s.amiga = n == 4 && inside;
    let mut at = first + count * size;
    for i in 0..sounds {
        let h = 20 + i * 30;
        let len = b.b16(h + 22) * 2;
        let fine = ((b.u8(h + 24) << 4) as i8) as i32;
        let (from, size) = (b.b16(h + 26) * 2, b.b16(h + 28) * 2);
        let data = bytes8(b.part(at, len), true);
        at += len;
        // Soundtracker counted the start in bytes, and a sound that repeats was only that part from the beginning.
        let (data, from, len) = if old.is_some() && size > 2 && b.b16(h + 26) < data.len() { let cut = b.b16(h + 26); (data[cut..].to_vec(), 0, len - cut) } else if old.is_some() { (data, 0, len) } else { (data, from, len) };
        // Some old files count the start of the loop in bytes, not in words.
        let from = if from + size > len && from / 2 + size <= len { from / 2 } else { from };
        let looped = whole(from, from + size, data.len(), size > 2, false);
        s.samples.push(Arc::new(Sample { name: b.text(h, 22), left: Arc::new(data), right: None, rate: 8287.14 * 2f64.powf(fine as f64 / 1536.0), fine, looped, held: Loop::default(), vol: b.u8(h + 25).min(64) as f32, gvol: 64.0, pan: None, vib: [0; 4] }));
        s.instruments.push(Arc::new(Instrument::plain(b.text(h, 22), i % 6, i as u16 + 1)));
    }
    Ok(Loaded { song: s, notes: if at > b.0.len() + 2 { vec!["The file is cut off: some samples are shorter than they should be.".into()] } else { vec![] } })
}

// ---------------------------------------------------------------- S3M

fn s3m(b: &Bytes) -> Result<Loaded, String> {
    let (orders, instruments, patterns) = (b.u16(32).min(256), b.u16(34).min(255), b.u16(36).min(256));
    let used: Vec<u8> = (0..32).map(|i| b.u8(64 + i)).collect();
    let n = used.iter().rposition(|c| *c & 127 < 32).map_or(1, |i| i + 1);
    let stereo = b.u8(51) & 128 != 0;
    let ptr = 96 + orders;
    let pans = ptr + (instruments + patterns) * 2;
    let mut notes = vec![];
    let mut s = empty(Kind::S3m, b.text(0, 28), (0..n).map(|i| {
        let own = b.u8(pans + i);
        let pan = if !stereo { 0.0 } else if b.u8(53) == 252 && own & 32 != 0 { (own & 15) as f32 / 7.5 - 1.0 } else if used[i] & 127 < 8 { -0.6 } else { 0.6 };
        Channel { mute: used[i] >= 128, ..chan(i, 1.0, pan) }
    }).collect());
    // Channels switched off in the file play nothing at all there; here they are muted and can be switched on.
    let raw: Vec<u8> = (0..orders).map(|i| b.u8(96 + i)).collect();
    order(&mut s, &raw, &mut notes);
    (s.gvol, s.speed, s.bpm) = (b.u8(48).min(64) as f32 / 64.0, b.u8(49) as u32, b.u8(50) as f32);
    s.mix = (b.u8(51) & 127).max(16) as f32 / 48.0 * if stereo { 1.0 } else { 1.0 / 1.375 };
    if s.speed == 0 || s.speed == 255 { s.speed = 6 }
    if s.bpm < 33.0 { s.bpm = 125.0 }
    s.st3 = b.u16(40) >> 12 == 1;
    s.fast_slides = b.u16(40) == 0x1300 || b.u16(38) & 64 != 0;
    let signed = b.u16(42) == 1;
    let mut adlib = false;
    for i in 0..instruments {
        let h = b.u16(ptr + i * 2) * 16;
        let (kind, flags) = (b.u8(h), b.u8(h + 31));
        adlib |= (2..8).contains(&kind) && b.is(h + 76, b"SCRI");
        let len = b.u32(h + 16);
        let at = ((b.u8(h + 13) as usize) << 16 | b.u16(h + 14)) * 16;
        let wide = if flags & 4 != 0 { 2 } else { 1 };
        let get = |k: usize| { let d = b.part(at + k * len.min(b.0.len()) * wide, len.min(b.0.len()) * wide); if wide == 2 { bytes16(d, signed, false) } else { bytes8(d, signed) } };
        let left = if kind == 1 { get(0) } else { vec![] };
        let right = (kind == 1 && flags & 2 != 0).then(|| get(1)).filter(|r| r.len() == left.len());
        let looped = whole(b.u32(h + 20), b.u32(h + 24), left.len(), flags & 1 != 0, false);
        let name = b.text(h + 48, 28);
        s.samples.push(Arc::new(Sample { name: name.clone(), left: Arc::new(left), right: right.map(Arc::new), rate: (b.u32(h + 32) as f64).clamp(100.0, 400000.0), fine: 0, looped, held: Loop::default(), vol: b.u8(h + 28).min(64) as f32, gvol: 64.0, pan: None, vib: [0; 4] }));
        s.instruments.push(Arc::new(Instrument::plain(name, i % 6, i as u16 + 1)));
    }
    if adlib { notes.push("Its AdLib instruments stay silent: they are not built yet.".into()) }
    for p in 0..patterns {
        let at = b.u16(ptr + (instruments + p) * 2) * 16;
        let mut cells = vec![EMPTY; 64 * n];
        let (mut at, mut row) = (at + 2, 0);
        while at > 2 && row < 64 && at < b.0.len() {
            let what = b.u8(at);
            at += 1;
            if what == 0 { row += 1; continue }
            let mut c = EMPTY;
            if what & 32 != 0 {
                c.note = match b.u8(at) { 255 => NONE, 254 => CUT, v => ((v >> 4) * 12 + (v & 15).min(11) + 13).min(TOP) };
                c.ins = b.u8(at + 1);
                at += 2;
            }
            if what & 64 != 0 {
                let v = b.u8(at) as u16;
                c.vol = if v <= 64 || (128..=192).contains(&v) { v } else { NO_VOL };
                at += 1;
            }
            if what & 128 != 0 {
                (c.fx, c.par) = (b.u8(at), b.u8(at + 1));
                if c.fx > 26 { (c.fx, c.par) = (0, 0) }
                at += 2;
            }
            let ch = (what & 31) as usize;
            if ch < n { cells[row * n + ch] = c }
        }
        s.patterns.push(pattern(p, 64, cells));
    }
    jumps(&mut s, &raw);
    Ok(Loaded { song: s, notes })
}

/// S3M and IT: 254 is a mark that is skipped, 255 the end. Jumps count the marks too, so they are set right.
fn order(s: &mut Song, raw: &[u8], notes: &mut Vec<String>) {
    let end = raw.iter().position(|o| *o == 255).unwrap_or(raw.len());
    s.order = raw[..end].iter().filter(|o| **o < 254).map(|o| *o as usize).collect();
    if raw[end..].iter().any(|o| *o < 200) {
        notes.push("The file holds more than one song: only the first is in the order, all patterns are there.".into());
    }
}
fn jumps(s: &mut Song, raw: &[u8]) {
    if !raw.contains(&254) { return }
    let n = raw.iter().scan(0, |k, o| { let r = *k; if *o < 254 { *k += 1 } Some(r) }).collect::<Vec<u8>>();
    for p in &mut s.patterns {
        if p.cells.iter().any(|c| c.fx == 2) {
            for c in Arc::make_mut(p).cells.iter_mut().filter(|c| c.fx == 2) { c.par = n.get(c.par as usize).copied().unwrap_or(c.par) }
        }
    }
}

// ---------------------------------------------------------------- XM

fn xm(b: &Bytes) -> Result<Loaded, String> {
    if b.u16(58) < 0x104 {
        return Err("This XM file was made by a very early FastTracker 2. That kind is not known here yet.".into());
    }
    let n = b.u16(68);
    if !(1..=64).contains(&n) {
        return Err("The file is damaged: it names an impossible number of channels.".into());
    }
    let mut s = empty(Kind::Xm, b.text(17, 20), (0..n).map(|i| chan(i, 1.0, 0.0)).collect());
    s.linear = b.u16(74) & 1 != 0;
    (s.speed, s.bpm, s.restart) = (b.u16(76).clamp(1, 31) as u32, b.u16(78) as f32, b.u16(66));
    s.order = (0..b.u16(64).min(256)).map(|i| b.u8(80 + i) as usize).collect();
    let mut at = 60 + b.u32(60);
    for p in 0..b.u16(70).min(256) {
        let (head, rows, size) = (b.u32(at), b.u16(at + 5).clamp(1, 1024), b.u16(at + 7));
        at = at.saturating_add(head);
        let mut cells = vec![EMPTY; rows * n];
        let (mut k, end) = (at, at + size);
        for c in cells.iter_mut() {
            if k >= end || k >= b.0.len() { break }
            let mut mask = b.u8(k);
            if mask & 128 != 0 { k += 1 } else { mask = 31 }
            let mut next = |bit: u8| if mask & bit != 0 { k += 1; b.u8(k - 1) } else { 0 };
            let (note, ins, vol) = (next(1), next(2), next(4) as u16);
            *c = Cell { note: match note { 0 => NONE, 97 => OFF, v if v < 97 => v + 12, _ => NONE }, ins, vol: match vol { 0x10..=0x50 => vol - 16, 0x60.. => vol, _ => NO_VOL }, fx: next(8), par: next(16) };
        }
        at = end;
        s.patterns.push(pattern(p, rows, cells));
    }
    for i in 0..b.u16(72).min(255) {
        let (size, count) = (b.u32(at), b.u16(at + 27));
        let mut ins = Instrument::plain(b.text(at + 4, 22), i % 6, 0);
        let first = s.samples.len() as u16;
        if count > 0 && count <= 256 && at < b.0.len() {
            let head = b.u32(at + 29).max(40);
            for (k, m) in ins.map.iter_mut().enumerate() {
                if (12..108).contains(&k) {
                    let v = b.u8(at + 33 + k - 12) as u16;
                    m.1 = if (v as usize) < count { first + v + 1 } else { 0 };
                }
            }
            let env = |from: usize, num: usize, kind: usize, held: usize| {
                let num = (b.u8(at + num) as usize).min(12);
                let f = b.u8(at + kind);
                let points: Vec<(u16, f32)> = (0..num).map(|k| (b.u16(at + from + k * 4) as u16, b.u16(at + from + k * 4 + 2).min(64) as f32 / 64.0)).collect();
                let (h, l) = (b.u8(at + held) as usize, (b.u8(at + held + 1) as usize, b.u8(at + held + 2) as usize));
                Env { on: f & 1 != 0 && num > 0, held: (f & 2 != 0 && h < num).then_some((h, h)), looped: (f & 4 != 0 && l.0 <= l.1 && l.1 < num).then_some(l), points, carry: false }
            };
            ins.vol = env(129, 225, 233, 227);
            ins.pan = env(177, 226, 234, 230);
            ins.fade = b.u16(at + 239) as f32 / 32768.0;
            let vib = [235, 236, 237, 238].map(|o| b.u8(at + o));
            let mut h = at.saturating_add(size);
            let mut data = h + count * head;
            for _ in 0..count {
                let (len, from, size, flags) = (b.u32(h), b.u32(h + 4), b.u32(h + 8), b.u8(h + 14));
                let d = b.part(data, len);
                data = data.saturating_add(len);
                // Only the differences are stored.
                let (wide, right) = (flags & 16 != 0, flags & 32 != 0);
                let all: Vec<f32> = if wide {
                    d.chunks_exact(2).scan(0i16, |v, x| { *v = v.wrapping_add(i16::from_le_bytes([x[0], x[1]])); Some(*v as f32 / 32768.0) }).collect()
                } else {
                    d.iter().scan(0i8, |v, x| { *v = v.wrapping_add(*x as i8); Some(*v as f32 / 128.0) }).collect()
                };
                let unit = if wide { 2 } else { 1 } * if right { 2 } else { 1 };
                let half = all.len() / 2;
                let (left, right) = if right { (all[..half].to_vec(), Some(Arc::new(all[half..half * 2].to_vec()))) } else { (all, None) };
                let (fine, rel) = ((b.u8(h + 13) as i8) as i32, (b.u8(h + 16) as i8) as f64);
                let looped = whole(from / unit, from.saturating_add(size) / unit, left.len(), flags & 3 != 0, flags & 2 != 0);
                s.samples.push(Arc::new(Sample { name: b.text(h + 18, 22), left: Arc::new(left), right, rate: 8363.0 * 2f64.powf((rel + (fine & !7) as f64 / 128.0) / 12.0), fine, looped, held: Loop::default(),
                    vol: b.u8(h + 12).min(64) as f32, gvol: 64.0, pan: Some(b.u8(h + 15) as f32), vib }));
                h += head;
            }
            at = data;
        } else {
            if size == 0 { break }
            at = at.saturating_add(size);
        }
        s.instruments.push(Arc::new(ins));
    }
    Ok(Loaded { song: s, notes: if at > b.0.len() { vec!["The file is cut off: something at its end is missing.".into()] } else { vec![] } })
}

// ---------------------------------------------------------------- IT

fn it(b: &Bytes) -> Result<Loaded, String> {
    let (orders, instruments, samples, patterns) = (b.u16(32).min(256), b.u16(34).min(255), b.u16(36).min(4000), b.u16(38).min(256));
    let (made, flags, special) = (b.u16(42), b.u16(44), b.u16(46));
    let lists = 192 + orders;
    let ptr = |i: usize| b.u32(lists + i * 4);
    let mut notes = vec![];
    // First the patterns: they tell how many channels are used.
    let mut all: Vec<(usize, Vec<(usize, usize, Cell)>)> = vec![];
    let mut n = 1;
    for p in 0..patterns {
        let at = ptr(instruments + samples + p);
        let rows = if at == 0 { 64 } else { b.u16(at + 2).clamp(1, 1024) };
        let end = at + 8 + b.u16(at);
        let mut list = vec![];
        let (mut k, mut row) = (at + 8, 0);
        let (mut masks, mut last) = ([0u8; 64], [EMPTY; 64]);
        while at != 0 && row < rows && k < end && k < b.0.len() {
            let v = b.u8(k);
            k += 1;
            if v == 0 { row += 1; continue }
            let ch = ((v - 1) & 63) as usize;
            if v & 128 != 0 { masks[ch] = b.u8(k); k += 1 }
            let (m, l) = (masks[ch], &mut last[ch]);
            let mut next = || { k += 1; b.u8(k - 1) };
            if m & 1 != 0 { l.note = match next() { v if v < 120 => v + 1, 255 => OFF, 254 => CUT, _ => FADE } }
            if m & 2 != 0 { l.ins = next() }
            if m & 4 != 0 { l.vol = match next() as u16 { v @ (0..=124 | 128..=212) => v, _ => NO_VOL } }
            if m & 8 != 0 { (l.fx, l.par) = (next(), next()); if l.fx > 26 { (l.fx, l.par) = (0, 0) } }
            let c = Cell { note: if m & 17 != 0 { l.note } else { NONE }, ins: if m & 34 != 0 { l.ins } else { 0 }, vol: if m & 68 != 0 { l.vol } else { NO_VOL }, fx: if m & 136 != 0 { l.fx } else { 0 }, par: if m & 136 != 0 { l.par } else { 0 } };
            if c != EMPTY { n = n.max(ch + 1); list.push((row, ch, c)) }
        }
        all.push((rows, list));
    }
    let mut s = empty(Kind::It, b.text(4, 26), (0..n).map(|i| {
        let p = b.u8(64 + i);
        Channel { mute: p & 128 != 0, surround: p & 127 == 100, ..chan(i, b.u8(128 + i).min(64) as f32 / 64.0, if p & 127 <= 64 && flags & 1 != 0 { (p & 127) as f32 / 32.0 - 1.0 } else { 0.0 }) }
    }).collect());
    let raw: Vec<u8> = (0..orders).map(|i| b.u8(192 + i)).collect();
    order(&mut s, &raw, &mut notes);
    (s.gvol, s.mix, s.speed, s.bpm) = (b.u8(48).min(128) as f32 / 128.0, b.u8(49).min(128) as f32 / 48.0, b.u8(50).max(1) as u32, b.u8(51) as f32);
    s.old_plug = b.u16(40) == 0x0214 && made == 0x0202 && b.u32(60) == 0;
    (s.linear, s.old_effects, s.own_glide) = (flags & 8 != 0, flags & 16 != 0, flags & 32 != 0);
    for (i, (rows, list)) in all.into_iter().enumerate() {
        let mut cells = vec![EMPTY; rows * n];
        for (r, c, v) in list { cells[r * n + c] = v }
        s.patterns.push(pattern(i, rows, cells));
    }
    jumps(&mut s, &raw);
    // The filter macros, unless the file brings its own: SF0 opens and closes the filter, Z80 to Z8F set the resonance.
    let mut macros: (Vec<String>, Vec<String>) = ((0..16).map(|i| if i == 0 { "F0F000z".into() } else { String::new() }).collect(), (0..128).map(|i| if i < 16 { format!("F0F001{:02X}", i * 8) } else { String::new() }).collect());
    if special & 8 != 0 || flags & 128 != 0 {
        let mut at = lists + (instruments + samples + patterns) * 4;
        if special & 2 != 0 { at += 2 + b.u16(at) * 8 }
        let text = |at: usize| b.text(at, 32).replace(' ', "");
        if at + 4896 <= b.0.len() { macros = ((0..16).map(|i| text(at + 288 + i * 32)).collect(), (0..128).map(|i| text(at + 800 + i * 32)).collect()) }
    }
    s.macros = Arc::new(macros);
    s.plain = flags & 4 == 0;

    for i in 0..samples {
        let h = ptr(instruments + i);
        let (f, cvt, len, at) = (b.u8(h + 18), b.u8(h + 46), b.u32(h + 48), b.u32(h + 72));
        let (wide, two, packed) = (f & 2 != 0, f & 4 != 0, f & 8 != 0);
        let (mut left, mut right) = (vec![], None);
        if f & 1 != 0 && b.is(h, b"IMPS") {
            if packed {
                let (l, next) = unpack(b, at, len, wide, cvt & 4 != 0);
                left = l;
                if two { right = Some(unpack(b, next, len, wide, cvt & 4 != 0).0) }
            } else {
                let size = len.min(b.0.len()) * if wide { 2 } else { 1 };
                let get = |k: usize| { let d = b.part(at + k * size, size); if wide { bytes16(d, cvt & 1 != 0, cvt & 2 != 0) } else { bytes8(d, cvt & 1 != 0) } };
                left = get(0);
                if two { right = Some(get(1)) }
            }
        }
        let right = right.filter(|r| r.len() == left.len());
        let looped = whole(b.u32(h + 52), b.u32(h + 56), left.len(), f & 16 != 0, f & 64 != 0);
        let held = whole(b.u32(h + 64), b.u32(h + 68), left.len(), f & 32 != 0, f & 128 != 0);
        let p = b.u8(h + 47);
        s.samples.push(Arc::new(Sample { name: b.text(h + 20, 26), left: Arc::new(left), right: right.map(Arc::new), rate: (b.u32(h + 60) as f64).clamp(256.0, 9999999.0), fine: 0, looped, held, vol: b.u8(h + 19).min(64) as f32, gvol: b.u8(h + 17).min(64) as f32,
            pan: (p & 128 != 0).then_some((p & 127).min(64) as f32 * 4.0), vib: [b.u8(h + 79), b.u8(h + 78), b.u8(h + 77), b.u8(h + 76)] }));
    }
    if flags & 4 == 0 {
        // The song uses its samples directly: each becomes an instrument of its own.
        s.instruments = s.samples.iter().take(255).enumerate().map(|(i, x)| Arc::new(Instrument::plain(x.name.clone(), i % 6, i as u16 + 1))).collect();
        return Ok(Loaded { song: s, notes });
    }
    for i in 0..instruments {
        let h = ptr(i);
        let mut ins = Instrument::plain(b.text(h + 32, 26), i % 6, 0);
        for (k, m) in ins.map.iter_mut().enumerate() { *m = (b.u8(h + 64 + k * 2).min(119) + 1, b.u8(h + 65 + k * 2) as u16) }
        if made >= 0x200 {
            let env = |at: usize, low: i32, size: f32| {
                let (f, num) = (b.u8(at), (b.u8(at + 1) as usize).min(25));
                let part = |bit: u8, o: usize| { let l = (b.u8(at + o) as usize, b.u8(at + o + 1) as usize); (f & bit != 0 && l.0 <= l.1 && l.1 < num).then_some(l) };
                Env { on: f & 1 != 0 && num > 0, looped: part(2, 2), held: part(4, 4), carry: f & 8 != 0, points: (0..num).map(|k| (b.u16(at + 7 + k * 3) as u16, ((b.u8(at + 6 + k * 3) as i8 as i32 - low) as f32 / size).clamp(0.0, 1.0))).collect() }
            };
            (ins.vol, ins.pan, ins.pitch) = (env(h + 304, 0, 64.0), env(h + 386, -32, 64.0), env(h + 468, -32, 64.0));
            ins.filter = b.u8(h + 468) & 128 != 0;
            ins.nna = match b.u8(h + 17) { 1 => Nna::Continue, 2 => Nna::Off, 3 => Nna::Fade, _ => Nna::Cut };
            (ins.dct, ins.dca, ins.fade) = (b.u8(h + 18), b.u8(h + 19), b.u16(h + 20) as f32 / 1024.0);
            (ins.pps, ins.ppc, ins.gvol) = (b.u8(h + 22) as i8, b.u8(h + 23), b.u8(h + 24).min(128) as f32 / 128.0);
            ins.own_pan = (b.u8(h + 25) & 128 == 0).then_some(b.u8(h + 25).min(64) as f32 * 4.0);
            (ins.rand_vol, ins.rand_pan) = (b.u8(h + 26).min(100), b.u8(h + 27).min(64));
            let set = |v: u8| (v & 128 != 0).then_some(v & 127);
            (ins.cutoff, ins.reso) = (set(b.u8(h + 58)), set(b.u8(h + 59)));
        } else {
            let f = b.u8(h + 17);
            let points: Vec<(u16, f32)> = (0..25).map(|k| (b.u8(h + 504 + k * 2), b.u8(h + 505 + k * 2))).take_while(|v| v.0 != 255).map(|v| (v.0 as u16, v.1.min(64) as f32 / 64.0)).collect();
            let part = |bit: u8, o: usize| { let l = (b.u8(h + o) as usize, b.u8(h + o + 1) as usize); (f & bit != 0 && l.0 <= l.1 && l.1 < points.len()).then_some(l) };
            ins.vol = Env { on: f & 1 != 0 && !points.is_empty(), looped: part(2, 18), held: part(4, 20), carry: false, points: points.clone() };
            ins.fade = b.u16(h + 24) as f32 / 512.0;
            ins.nna = match b.u8(h + 26) { 1 => Nna::Continue, 2 => Nna::Off, 3 => Nna::Fade, _ => Nna::Cut };
            ins.dct = b.u8(h + 27).min(1);
        }
        // Points must go forward, or the curve would have no meaning.
        for e in [&mut ins.vol, &mut ins.pan, &mut ins.pitch] { for k in 1..e.points.len() { e.points[k].0 = e.points[k].0.max(e.points[k - 1].0) } }
        s.instruments.push(Arc::new(ins));
    }
    Ok(Loaded { song: s, notes })
}

/// The packed samples of Impulse Tracker: blocks in which the width of the numbers changes as needed.
fn unpack(b: &Bytes, mut at: usize, len: usize, wide: bool, twice: bool) -> (Vec<f32>, usize) {
    let (full, block, count) = if wide { (17u32, 0x4000, 4) } else { (9, 0x8000, 3) };
    let bits_of = full - 1;
    // A file cannot hold more than eight steps in a byte.
    let len = len.min(b.0.len().saturating_mul(8));
    let mut out = Vec::with_capacity(len.min(1 << 24));
    while out.len() < len && at + 2 < b.0.len() {
        let end = (at + 2 + b.u16(at)).min(b.0.len());
        let mut bit = (at + 2) * 8;
        at = end;
        let mut read = |n: u32| -> Option<u32> {
            if bit + n as usize > end * 8 { return None }
            let v = (0..n).fold(0, |v, i| { let p = bit + i as usize; v | ((b.0[p / 8] >> (p % 8) & 1) as u32) << i });
            bit += n as usize;
            Some(v)
        };
        let (mut width, mut d1, mut d2) = (full, 0i32, 0i32);
        let stop = (out.len() + block).min(len);
        while out.len() < stop {
            let Some(v) = read(width) else { break };
            let wider = |v: u32, width: u32| if v + 1 < width { v + 1 } else { v + 2 };
            let value = if width < 7 {
                if v == 1 << (width - 1) { let Some(w) = read(count) else { break }; width = wider(w, width); continue }
                v
            } else if width < full {
                let (edge, span) = (((1u32 << bits_of) - 1) >> (full - width), if wide { 16 } else { 8 });
                let low = edge - span / 2;
                if v > low && v <= low + span { width = wider(v - low - 1, width); continue }
                v
            } else if width == full {
                if v >> bits_of & 1 != 0 { width = (v & 0xFF) + 1; if width > full { break } continue }
                v
            } else { break };
            let shift = 32 - width.min(bits_of);
            d1 = d1.wrapping_add((value << shift) as i32 >> shift);
            d2 = d2.wrapping_add(d1);
            let r = if twice { d2 } else { d1 };
            out.push(if wide { r as i16 as f32 / 32768.0 } else { r as i8 as f32 / 128.0 });
        }
        out.resize(stop, 0.0);
    }
    out.resize(len.min(out.len().max(1)), 0.0);
    (out, at)
}
