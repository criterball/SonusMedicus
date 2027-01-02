//! Old and rare kinds of sound: AU, Creative VOC, Amiga 8SVX, phone speech (AMR, also inside 3GP), tracker music, raw data.
//! AU, VOC, 8SVX and the 3GP wrapping are read by own code, made from the descriptions of the formats.

use crate::files::Progress;
use crate::sound::Sound;
use std::sync::atomic::Ordering::Relaxed;

pub type Opened = Result<(Sound, Option<String>), String>;

const SHORT: &str = "This file is damaged: its beginning cannot be read.";

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn le16(b: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?) as u32)
}

/// How samples are written in a file.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { U8, S8, S16, S24, S32, F32, F64, Ulaw, Alaw }

pub const KINDS: [(Kind, &str); 9] = [
    (Kind::S16, "16 bit"), (Kind::U8, "8 bit, middle at 128"), (Kind::S8, "8 bit, middle at 0"), (Kind::S24, "24 bit"), (Kind::S32, "32 bit"),
    (Kind::F32, "32 bit float"), (Kind::F64, "64 bit float"), (Kind::Ulaw, "Telephone, US and Japan (u-law)"), (Kind::Alaw, "Telephone, Europe (A-law)"),
];

impl Kind {
    fn size(self) -> usize {
        match self { Kind::S16 => 2, Kind::S24 => 3, Kind::S32 | Kind::F32 => 4, Kind::F64 => 8, _ => 1 }
    }
    fn read(self, b: &[u8], big: bool) -> f32 {
        // Always the big end first.
        let mut x = [0u8; 8];
        for (i, v) in b.iter().enumerate() {
            x[if big { i } else { b.len() - 1 - i }] = *v;
        }
        let v = match self {
            Kind::U8 => (x[0] as f32 - 128.0) / 128.0,
            Kind::S8 => x[0] as i8 as f32 / 128.0,
            Kind::S16 => i16::from_be_bytes([x[0], x[1]]) as f32 / 32768.0,
            Kind::S24 => (i32::from_be_bytes([x[0], x[1], x[2], 0]) >> 8) as f32 / 8_388_608.0,
            Kind::S32 => (i32::from_be_bytes([x[0], x[1], x[2], x[3]]) as f64 / 2_147_483_648.0) as f32,
            Kind::F32 => f32::from_be_bytes([x[0], x[1], x[2], x[3]]),
            Kind::F64 => f64::from_be_bytes(x) as f32,
            Kind::Ulaw => {
                let u = !x[0];
                let v = ((((u & 15) as i32) << 3) + 132 << (u >> 4 & 7)) - 132;
                (if u & 128 != 0 { -v } else { v }) as f32 / 32768.0
            }
            Kind::Alaw => {
                let a = x[0] ^ 0x55;
                let (low, step) = (((a & 15) as i32) << 4, a >> 4 & 7);
                let v = if step == 0 { low + 8 } else { (low + 264) << (step - 1) };
                (if a & 128 != 0 { v } else { -v }) as f32 / 32768.0
            }
        };
        if v.is_finite() { v } else { 0.0 }
    }
}

fn samples(b: &[u8], k: Kind, big: bool, rate: u32, n: usize) -> Result<Sound, String> {
    if n == 0 || n > 64 || rate == 0 || rate > 1_000_000 {
        return Err(SHORT.into());
    }
    let len = b.len() / (k.size() * n);
    if len == 0 {
        return Err("There is no sound in this file.".into());
    }
    let ch = (0..n).map(|c| b.chunks_exact(k.size()).skip(c).step_by(n).take(len).map(|v| k.read(v, big)).collect()).collect();
    Ok(Sound::new(rate, ch))
}

/// Which kind of old file this is, by its first bytes; the name decides only where the content cannot.
pub fn reader(head: &[u8], end: &str) -> Option<fn(&[u8], &Progress) -> Opened> {
    let at = |i: usize, s: &[u8]| head.get(i..i + s.len()) == Some(s);
    let mark = head.get(1080..1084).unwrap_or(&[]);
    let digits = |n: usize| mark.len() == 4 && mark[..n].iter().all(u8::is_ascii_digit);
    let amiga = matches!(mark, b"M.K." | b"M!K!" | b"M&K!" | b"N.T." | b"FLT4" | b"FLT8" | b"CD81" | b"OCTA" | b"OKTA") || digits(1) && &mark[1..] == b"CHN" || digits(2) && (&mark[2..] == b"CH" || &mark[2..] == b"CN");
    Some(match () {
        _ if at(0, b".snd") || at(0, b"dns.") => au,
        _ if at(0, b"Creative Voice File\x1A") => voc,
        _ if at(0, b"FORM") && at(8, b"8SVX") => svx,
        _ if at(0, b"#!AMR") => amr,
        _ if at(0, b"Extended Module: ") || at(0, b"IMPM") || at(44, b"SCRM") || amiga || end == "mod" => tracker,
        _ => return None,
    })
}

/// AU, the sound files of Sun, NeXT and early Java.
fn au(b: &[u8], _: &Progress) -> Opened {
    let big = b[0] == b'.';
    let get = |i: usize| be32(b, i * 4).map(|v| if big { v } else { v.swap_bytes() }).ok_or(SHORT);
    let (from, size, kind, rate, n) = (get(1)? as usize, get(2)?, get(3)?, get(4)?, get(5)? as usize);
    let k = match kind {
        1 => Kind::Ulaw,
        2 => Kind::S8,
        3 => Kind::S16,
        4 => Kind::S24,
        5 => Kind::S32,
        6 => Kind::F32,
        7 => Kind::F64,
        27 => Kind::Alaw,
        _ => return Err(format!("This AU file is packed in a way that is not known here (number {kind}).")),
    };
    let rest = b.get(from..).ok_or(SHORT)?;
    // All ones: the length was not known when the file was made.
    let whole = size == u32::MAX || size as usize <= rest.len();
    let mut s = samples(&rest[..rest.len().min(size as usize)], k, big, rate, n)?;
    s.tags = std::sync::Arc::new(crate::tags::Tags::au(b.get(24..from).unwrap_or(&[])));
    Ok((s, (!whole).then(|| "The end of this file is missing.".into())))
}

/// VOC, of the first Sound Blaster cards.
fn voc(b: &[u8], _: &Progress) -> Opened {
    let mut at = le16(b, 20).ok_or(SHORT)? as usize;
    let mut out: Option<(u32, usize, Vec<Vec<f32>>)> = None;
    let mut now = (0u32, 1usize, Kind::U8);
    let mut wide: Option<(u32, usize)> = None;
    let mut note = None;
    while let Some(&t) = b.get(at) {
        if t == 0 {
            break;
        }
        let Some(size) = le16(b, at + 1).and_then(|v| Some(v as usize | (*b.get(at + 3)? as usize) << 16)) else { break };
        let body = &b[at + 4..(at + 4 + size).min(b.len())];
        at += 4 + size;
        let kind = |c: u32| match c { 0 => Ok(Kind::U8), 4 => Ok(Kind::S16), 6 => Ok(Kind::Alaw), 7 => Ok(Kind::Ulaw), _ => Err("This VOC file is packed in a way that is not known here.".to_string()) };
        let data = match t {
            1 if body.len() > 2 => {
                let (rate, n) = wide.take().unwrap_or((1_000_000 / (256 - body[0] as u32), 1));
                now = (rate, n, kind(body[1] as u32)?);
                &body[2..]
            }
            2 => body,
            3 if body.len() > 2 => {
                // A pause, counted in samples.
                let len = le16(body, 0).unwrap_or(0) as usize + 1;
                if let Some((_, _, ch)) = &mut out {
                    ch.iter_mut().for_each(|c| c.resize(c.len() + len, 0.0));
                }
                continue;
            }
            8 if body.len() > 3 => {
                let n = body[3] as usize + 1;
                wide = Some((256_000_000 / (65536 - le16(body, 0).unwrap_or(0)) / n as u32, n));
                continue;
            }
            9 if body.len() > 12 => {
                let bits = body[4];
                let c = le16(body, 6).unwrap_or(0);
                now = (u32::from_le_bytes([body[0], body[1], body[2], body[3]]), body[5] as usize, if c == 0 && bits == 16 { Kind::S16 } else { kind(c)? });
                &body[12..]
            }
            _ => continue,
        };
        if data.len() < now.1 * now.2.size() {
            continue;
        }
        let s = samples(data, now.2, false, now.0, now.1)?;
        match &mut out {
            Some((rate, n, ch)) if (*rate, *n) == (now.0, now.1) => ch.iter_mut().zip(&s.ch).for_each(|(a, b)| a.extend(b.data.iter())),
            Some(_) => note = Some("Parts of this file have another rate and were left out.".to_string()),
            None => out = Some((now.0, now.1, s.ch.iter().map(|c| c.data.to_vec()).collect())),
        }
    }
    let (rate, _, ch) = out.ok_or("There is no sound in this file.")?;
    Ok((Sound::new(rate, ch), note))
}

/// 8SVX, of the Commodore Amiga.
fn svx(b: &[u8], _: &Progress) -> Opened {
    let (mut at, mut rate, mut packed, mut once, mut stereo) = (12, 0, 0, 0usize, false);
    while let (Some(id), Some(size)) = (b.get(at..at + 4), be32(b, at + 4)) {
        let body = &b[at + 8..(at + 8).saturating_add(size as usize).min(b.len())];
        match id {
            b"VHDR" if body.len() >= 16 => {
                rate = u16::from_be_bytes([body[12], body[13]]) as u32;
                // Several octaves of the same note may follow each other; the highest one comes first.
                once = if body[14] > 1 { be32(body, 0).unwrap_or(0) as usize + be32(body, 4).unwrap_or(0) as usize } else { 0 };
                packed = body[15];
            }
            b"CHAN" => stereo = be32(body, 0) == Some(6),
            b"BODY" => {
                let halves = if stereo { body.len() / 2 } else { body.len() }.max(1);
                let ch = body.chunks(halves).take(if stereo { 2 } else { 1 }).map(|d| {
                    let mut v: Vec<f32> = match packed {
                        0 => d.iter().map(|v| *v as i8 as f32 / 128.0).collect(),
                        1 if d.len() > 2 => {
                            const STEPS: [i8; 16] = [-34, -21, -13, -8, -5, -3, -2, -1, 0, 1, 2, 3, 5, 8, 13, 21];
                            let mut x = d[1] as i8;
                            d[2..].iter().flat_map(|v| [v >> 4, v & 15]).map(|i| { x = x.wrapping_add(STEPS[i as usize]); x as f32 / 128.0 }).collect()
                        }
                        _ => return Err("This 8SVX file is packed in a way that is not known here."),
                    };
                    if once > 0 {
                        v.truncate(once);
                    }
                    Ok(v)
                }).collect::<Result<Vec<_>, _>>()?;
                if rate == 0 || ch.iter().any(|c| c.is_empty() || c.len() != ch[0].len()) {
                    return Err(SHORT.into());
                }
                return Ok((Sound::new(rate, ch), None));
            }
            _ => {}
        }
        at = at.saturating_add(8 + size as usize + size as usize % 2);
    }
    Err("There is no sound in this file.".into())
}

/// AMR, the speech of older mobile phones: narrow band (8000 Hz) and wide band (16000 Hz).
pub fn amr(b: &[u8], p: &Progress) -> Opened {
    let mut out = vec![];
    let mut lost = 0;
    let step = |n: usize| {
        p.done.store((n * 1000 / b.len()).min(999) as u32, Relaxed);
        if p.cancel.load(Relaxed) { Err(String::new()) } else { Ok(()) }
    };
    macro_rules! decode {
        ($c:ident, $rate:expr) => {{
            let mut d = $c::Decoder::new();
            let mut pcm = [0i16; $c::L_FRAME];
            for f in $c::rfc4867::read_storage(b).map_err(|_| "This AMR file has several channels; that is not known here.")? {
                match f {
                    Ok(f) => d.decode(f.frame_type, f.mode, &f.bits, &mut pcm),
                    Err($c::rfc4867::Error::Truncated) => { lost += 1; break }
                    Err(_) => { lost += 1; d.decode($c::RxFrameType::NoData, $c::Mode::default_mode(), &[0; $c::MAX_SERIAL_SIZE], &mut pcm) }
                }
                out.extend(pcm.iter().map(|v| *v as f32 / 32768.0));
                step(out.len() / 16)?;
            }
            $rate
        }};
    }
    let rate = if b.starts_with(b"#!AMR-WB") { decode!(amr_wb, 16000) } else { decode!(amr_nb, 8000) };
    if out.is_empty() {
        return Err("There is no sound in this file.".into());
    }
    Ok((Sound::new(rate, vec![out]), (lost > 0).then(|| format!("{lost} damaged pieces were filled in."))))
}

trait DefaultMode {
    fn default_mode() -> Self;
}
impl DefaultMode for amr_nb::Mode {
    fn default_mode() -> Self { amr_nb::Mode::MR475 }
}
impl DefaultMode for amr_wb::Mode {
    fn default_mode() -> Self { amr_wb::Mode::MD66 }
}

/// Boxes of a 3GP or MP4 file: name and content.
pub fn boxes(b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (size, name) = (be32(b, at)? as usize, b.get(at + 4..at + 8)?);
        let (head, size) = match size {
            0 => (8, b.len() - at),
            1 => (16, usize::try_from(u64::from_be_bytes(b.get(at + 8..at + 16)?.try_into().ok()?)).ok()?),
            n => (8, n),
        };
        let end = at.checked_add(size)?.min(b.len());
        let body = b.get(at + head..end)?;
        at = end;
        Some((name, body))
    })
}
pub fn find<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let Some((first, rest)) = path.split_first() else { return Some(b) };
    boxes(b).filter(|x| x.0 == &first[..]).find_map(|x| find(x.1, rest))
}

/// Makers of M4A files put a short silence before the sound and after it, and note how much. Gives where the sound really
/// begins and how long it is, in seconds.
pub fn real_part(f: &mut (impl std::io::Read + std::io::Seek)) -> Option<(f64, f64)> {
    use std::io::{Read, SeekFrom};
    let mut at = 0u64;
    let moov = loop {
        let mut h = [0u8; 16];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut h[..8]).ok()?;
        let (mut size, mut head) = (be32(&h, 0)? as u64, 8);
        if size == 1 {
            f.read_exact(&mut h[8..]).ok()?;
            (size, head) = (u64::from_be_bytes(h[8..].try_into().unwrap()), 16);
        }
        if at == 0 && &h[4..8] != b"ftyp" || size < head {
            return None;
        }
        if &h[4..8] == b"moov" {
            let mut b = vec![];
            f.by_ref().take((size - head).min(64 << 20)).read_to_end(&mut b).ok()?;
            break b;
        }
        at = at.checked_add(size)?;
    };
    let trak = boxes(&moov).filter(|x| x.0 == b"trak").find(|x| find(x.1, &[b"mdia", b"hdlr"]).and_then(|h| h.get(8..12)) == Some(b"soun"))?.1;
    // The clock of a part: its place depends on the version.
    let clock = |b: &[u8]| be32(b, if b.first()? == &1 { 20 } else { 12 }).filter(|n| *n > 0).map(|n| n as f64);
    let film = clock(find(&moov, &[b"mvhd"])?)?;
    let own = clock(find(trak, &[b"mdia", b"mdhd"])?)?;
    let Some(e) = find(trak, &[b"edts", b"elst"]) else {
        // The way of iTunes: a line of numbers, " 00000000 before after length", counted in samples.
        let at = moov.windows(8).position(|w| w == b"iTunSMPB")? + 24;
        let line = String::from_utf8_lossy(moov.get(at..(at + 60).min(moov.len()))?);
        let n: Vec<u64> = line.split_whitespace().map_while(|w| u64::from_str_radix(w, 16).ok()).collect();
        let (from, len) = (*n.get(1)? as f64 / own, *n.get(3)? as f64 / own);
        return (from < 0.5 && len > 0.0).then_some((from, len + 0.5 / own));
    };
    // Only the simple case: one piece. Anything else is a cut film.
    if be32(e, 4)? != 1 {
        return None;
    }
    let long = |k: usize| Some(u64::from_be_bytes(e.get(k..k + 8)?.try_into().ok()?) as f64);
    let (len, from) = if e[0] == 1 { (long(8)?, long(16)?) } else { (be32(e, 8)? as f64, be32(e, 12)? as f64) };
    let (from, len) = (from / own, len / film);
    (from < 0.5 && len > 0.0).then_some((from, len + 1.0 / film))
}

/// The AMR speech inside a 3GP file, as an AMR file; None: there is none.
pub fn speech_in_3gp(b: &[u8]) -> Option<Vec<u8>> {
    let moov = find(b, &[b"moov"])?;
    for (_, trak) in boxes(moov).filter(|x| x.0 == b"trak") {
        let Some(t) = find(trak, &[b"mdia", b"minf", b"stbl"]) else { continue };
        let mut out = match find(t, &[b"stsd"]).and_then(|s| s.get(12..16)) {
            Some(b"samr") => b"#!AMR\n".to_vec(),
            Some(b"sawb") => b"#!AMR-WB\n".to_vec(),
            _ => continue,
        };
        let (sizes, map) = (find(t, &[b"stsz"])?, find(t, &[b"stsc"])?);
        let one = be32(sizes, 4)? as usize;
        let count = be32(sizes, 8)? as usize;
        let size = |i: usize| if one > 0 { Some(one) } else { be32(sizes, 12 + i * 4).map(|v| v as usize) };
        let places: Vec<usize> = match (find(t, &[b"stco"]), find(t, &[b"co64"])) {
            (Some(p), _) => p.get(8..)?.chunks_exact(4).map(|v| be32(v, 0).unwrap() as usize).collect(),
            (_, Some(p)) => p.get(8..)?.chunks_exact(8).filter_map(|v| usize::try_from(u64::from_be_bytes(v.try_into().ok()?)).ok()).collect(),
            _ => return None,
        };
        // From which chunk on there are how many samples in each.
        let runs: Vec<(usize, usize)> = map.get(8..)?.chunks_exact(12).map(|v| (be32(v, 0).unwrap() as usize, be32(v, 4).unwrap() as usize)).collect();
        let mut i = 0;
        for (c, place) in places.iter().enumerate() {
            let n = runs.iter().rev().find(|r| r.0 <= c + 1)?.1;
            let mut at = *place;
            for _ in 0..n {
                if i >= count {
                    break;
                }
                let s = size(i)?;
                out.extend(b.get(at..at.checked_add(s)?)?);
                at += s;
                i += 1;
            }
        }
        return Some(out);
    }
    None
}

/// Tracker music (MOD, XM, S3M, IT): notes with small recordings, played once from start to end.
fn tracker(b: &[u8], p: &Progress) -> Opened {
    const RATE: u32 = 48000;
    const LONGEST: usize = RATE as usize * 3600;
    use crate::tunes::{engine, load};
    let load::Loaded { song, notes } = load::read(b)?;
    let title = song.name.trim_matches(['\0', ' ']).to_string();
    let song = std::sync::Arc::new(song);
    let all = (engine::length(&song) as f64 * RATE as f64) as usize;
    let mut play = engine::Engine::new(song, RATE);
    play.start(0, 0);
    let mut ch = vec![Vec::with_capacity(all.min(LONGEST)); 2];
    let mut part = vec![[0f32; 2]; 4096];
    while ch[0].len() < all.min(LONGEST) {
        let n = part.len().min(all.min(LONGEST) - ch[0].len());
        play.render(&mut part[..n]);
        part[..n].iter().for_each(|f| ch.iter_mut().zip(f).for_each(|(c, v)| c.push(*v)));
        p.done.store((ch[0].len() as f64 / all as f64 * 999.0) as u32, Relaxed);
        if p.cancel.load(Relaxed) {
            return Err(String::new());
        }
    }
    if ch[0].is_empty() {
        return Err("There are no notes in this file.".into());
    }
    let top = ch.iter().flatten().fold(1f32, |m, v| m.max(v.abs()));
    if top > 1.0 {
        ch.iter_mut().flatten().for_each(|v| *v /= top);
    }
    let note = if ch[0].len() >= LONGEST { "This tune never ends; the first hour was taken." } else { "Tracker music was turned into sound; the single notes cannot be edited here." };
    let note = notes.iter().fold(note.to_string(), |a, n| a + " " + n);
    Ok((Sound { tags: std::sync::Arc::new(crate::tags::Tags { title, ..Default::default() }), ..Sound::new(RATE, ch) }, Some(note)))
}

/// How to read a file nobody knows.
#[derive(Clone, PartialEq, Debug)]
pub struct Raw { pub kind: Kind, pub big: bool, pub rate: u32, pub channels: usize, pub skip: usize }

impl Raw {
    /// Tries every way; in real sound, neighbours are close to each other.
    pub fn guess(b: &[u8]) -> Raw {
        let from = (b.len() / 3).min(4 << 20) / 48 * 48;
        let b = &b[from..b.len().min(from + 48 * 4000)];
        let mut best = (f32::MAX, Raw { kind: Kind::S16, big: false, rate: 44100, channels: 2, skip: 0 });
        for (kind, _) in KINDS {
            for big in [false, true] {
                if big && kind.size() == 1 {
                    continue;
                }
                let v: Vec<f32> = b.chunks_exact(kind.size()).map(|x| kind.read(x, big)).collect();
                if v.len() < 100 || v.iter().any(|v| v.abs() > 8.0) {
                    continue;
                }
                let mean = v.iter().sum::<f32>() / v.len() as f32;
                let power = v.iter().map(|x| (x - mean).powi(2)).sum::<f32>().sqrt();
                if power < 1e-4 {
                    continue;
                }
                for channels in [1, 2] {
                    // Two channels must be clearly better, for any smooth sound is smooth in steps of two as well.
                    let rough = v.iter().zip(&v[channels..]).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt() / power * if channels == 2 { 1.9 } else { 1.0 }
                        // Two channels of 16 bits look like one of 32 bits.
                        * if kind == Kind::S32 { 2.5 } else { 1.0 };
                    if rough < best.0 * 0.98 {
                        best = (rough, Raw { kind, big, rate: if matches!(kind, Kind::Ulaw | Kind::Alaw) { 8000 } else { 44100 }, channels, skip: 0 });
                    }
                }
            }
        }
        best.1
    }
    pub fn open(&self, b: &[u8]) -> Result<Sound, String> {
        samples(b.get(self.skip..).ok_or("The file is shorter than what is to be left out.")?, self.kind, self.big, self.rate, self.channels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * 0.05).sin() * 0.5).collect()
    }
    fn open(b: &[u8]) -> Sound {
        reader(b, "").expect("known")(b, &Progress::default()).unwrap().0
    }
    fn near(a: &[f32], b: &[f32], d: f32) {
        assert_eq!(a.len(), b.len());
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            assert!((x - y).abs() <= d, "{i}: {x} {y}");
        }
    }

    #[test]
    fn au_in_every_way() {
        let t = tone(1000);
        for (kind, big) in [(2, true), (3, true), (3, false), (4, true), (5, true), (6, true), (7, true), (7, false)] {
            let mut b = if big { b".snd".to_vec() } else { b"dns.".to_vec() };
            for v in [28u32, u32::MAX, kind, 22050, 2] {
                b.extend(if big { v.to_be_bytes() } else { v.to_le_bytes() });
            }
            b.extend([0; 4]);
            for v in &t {
                for v in [*v, -*v] {
                    let mut x = match kind { 2 => vec![(v * 128.0) as i8 as u8], 3 => ((v * 32768.0) as i16).to_be_bytes().to_vec(), 4 => ((v * 8388608.0) as i32).to_be_bytes()[1..].to_vec(), 5 => ((v * 2147483648.0) as i32).to_be_bytes().to_vec(), 6 => v.to_be_bytes().to_vec(), _ => (v as f64).to_be_bytes().to_vec() };
                    if !big { x.reverse() }
                    b.extend(x);
                }
            }
            let s = open(&b);
            assert_eq!((s.rate, s.ch.len()), (22050, 2));
            near(&s.ch[0].data, &t, 1.0 / 127.0);
            near(&s.ch[1].data, &t.iter().map(|v| -v).collect::<Vec<_>>(), 1.0 / 127.0);
        }
    }
    #[test]
    fn telephone_sound() {
        // Known pairs of the ITU tables (G.711).
        for (b, v) in [(0xFFu8, 0), (0x7F, 0), (0x80, 32124), (0x00, -32124), (0xF0, 120), (0x70, -120)] {
            assert_eq!((Kind::Ulaw.read(&[b], true) * 32768.0) as i32, v, "u {b:x}");
        }
        for (b, v) in [(0xD5u8, 8), (0x55, -8), (0xAA, 32256), (0x2A, -32256)] {
            assert_eq!((Kind::Alaw.read(&[b], true) * 32768.0) as i32, v, "A {b:x}");
        }
    }
    #[test]
    fn voc_and_amiga() {
        let t = tone(600);
        let eight: Vec<u8> = t.iter().map(|v| (v * 128.0 + 128.0) as u8).collect();
        let mut b = b"Creative Voice File\x1A\x1A\0\x0A\x01\x29\x11".to_vec();
        b.extend([1, 2 + 300u16.to_le_bytes()[0], 1, 0, 131, 0]);
        b.extend(&eight[..300]);
        b.extend([2, 44, 1, 0]);
        b.extend(&eight[300..]);
        b.extend([3, 3, 0, 0, 99, 0, 131, 0]);
        let s = open(&b);
        assert_eq!((s.rate, s.len()), (8000, 700));
        near(&s.ch[0].data[..600], &t, 1.0 / 127.0);

        let mut b = b"FORM\0\0\0\x008SVXVHDR\0\0\0\x14".to_vec();
        b.extend([0; 12]);
        b.extend(8363u16.to_be_bytes());
        b.extend([1, 0, 0, 1, 0, 0]);
        b.extend(b"BODY");
        b.extend(600u32.to_be_bytes());
        b.extend(t.iter().map(|v| (v * 128.0) as i8 as u8));
        let s = open(&b);
        assert_eq!(s.rate, 8363);
        near(&s.ch[0].data, &t, 1.0 / 127.0);
    }
    #[test]
    fn phone_speech_in_3gp() {
        let pcm: Vec<i16> = (0..160 * 50).map(|i| ((i as f32 * 0.3).sin() * 9000.0) as i16).collect();
        let mut e = amr_nb::Encoder::new(amr_nb::Dtx::Off);
        let frames: Vec<_> = pcm.as_chunks::<160>().0.iter().map(|f| e.encode(amr_nb::Mode::MR122, f)).collect();
        let file = amr_nb::rfc4867::write_storage(&frames).unwrap();
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("sound-tests").join("speech");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("nb.amr"), &file).unwrap();
        let wide: Vec<i16> = (0..320 * 50).map(|i| ((i as f32 * 0.15).sin() * 9000.0) as i16).collect();
        let mut w = amr_wb::Encoder::new(amr_wb::Dtx::Off);
        let frames: Vec<_> = wide.as_chunks::<320>().0.iter().map(|f| w.encode(amr_wb::Mode::MD2385, f)).collect();
        let b = amr_wb::rfc4867::write_storage(&frames).unwrap();
        std::fs::write(d.join("wb.awb"), &b).unwrap();
        let s = open(&b);
        assert_eq!((s.rate, s.len()), (16000, 16000));
        assert!((0.2..0.35).contains(&s.loudest(2000..16000)));
        let straight = open(&file);
        assert_eq!((straight.rate, straight.len()), (8000, 8000));
        assert!((0.2..0.35).contains(&straight.loudest(2000..8000)));
        // The same frames, 32 bytes each, in a 3GP file with two chunks of different size, one behind the other but swapped.
        let make = |name: &[u8], body: Vec<u8>| [&(body.len() as u32 + 8).to_be_bytes()[..], name, &body].concat();
        let n = |v: &[u32]| v.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let data = &file[6..];
        let head = make(b"ftyp", b"3gp4\0\0\0\0".to_vec());
        let from = head.len() as u32 + 8;
        let media = make(b"mdat", [&data[30 * 32..], &data[..30 * 32]].concat());
        let stbl = [make(b"stsd", [&n(&[0, 1, 9])[..], b"samr"].concat()), make(b"stsz", n(&[0, 32, 50])), make(b"stsc", n(&[0, 2, 1, 30, 1, 2, 20, 1])), make(b"stco", n(&[0, 2, from + 20 * 32, from]))].concat();
        let all = [head, media, make(b"moov", make(b"trak", make(b"mdia", make(b"minf", make(b"stbl", stbl)))))].concat();
        let got = speech_in_3gp(&all).unwrap();
        assert!(got == file);
        assert!(speech_in_3gp(&all[..100]).is_none());
    }
    #[test]
    fn a_tune_of_an_amiga() {
        let t: Vec<u8> = (0..64).map(|i| ((i as f32 * std::f32::consts::TAU / 32.0).sin() * 100.0) as i8 as u8).collect();
        let mut b = vec![0u8; 1084 + 1024];
        b[42..44].copy_from_slice(&32u16.to_be_bytes());
        b[45] = 64;
        b[48..50].copy_from_slice(&32u16.to_be_bytes());
        b[950] = 1;
        b[1080..1084].copy_from_slice(b"M.K.");
        // Note C-2 (428) with the first instrument, in the first line.
        b[1084..1088].copy_from_slice(&[0x01, 0xAC, 0x10, 0]);
        b.extend(&t);
        let s = open(&b);
        assert_eq!((s.rate, s.ch.len()), (48000, 2));
        // 64 lines of 6 ticks, 50 ticks a second.
        assert!((s.seconds(s.len()) - 7.68).abs() < 0.1, "{}", s.seconds(s.len()));
        assert!(s.loudest(10_000..40_000) > 0.05);
        // The note sounds at 8287 / 32 Hz.
        let ups = s.ch[0].data[10_000..58_000].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!((255..264).contains(&ups), "{ups}");
    }
    #[test]
    fn raw_data_is_guessed() {
        let t: Vec<f32> = (0..200_000).map(|i| (i as f32 * 0.021).sin() * 0.4 + (i as f32 * 0.13).sin() * 0.1).collect();
        let u: Vec<f32> = (0..200_000).map(|i| (i as f32 * 0.043 + 1.0).cos() * 0.3).collect();
        let g = Raw::guess(&t.iter().flat_map(|v| ((v * 32767.0) as i16).to_be_bytes()).collect::<Vec<_>>());
        assert_eq!((g.kind, g.big, g.channels), (Kind::S16, true, 1));
        let b: Vec<u8> = t.iter().zip(&u).flat_map(|(a, b)| [*a, *b]).flat_map(|v| ((v * 32767.0) as i16).to_le_bytes()).collect();
        let g = Raw::guess(&b);
        assert_eq!((g.kind, g.big, g.channels), (Kind::S16, false, 2));
        near(&g.open(&b).unwrap().ch[1].data[..1000], &u[..1000], 1e-4);
        assert_eq!(Raw::guess(&t.iter().map(|v| (v * 127.0 + 128.0) as u8).collect::<Vec<_>>()).kind, Kind::U8);
        assert_eq!(Raw::guess(&t.iter().flat_map(|v| ((*v as f64 * 2147483647.0) as i32).to_le_bytes()).collect::<Vec<_>>()).kind, Kind::S32);
        assert_eq!(Raw::guess(&t.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()).kind, Kind::F32);
    }
    #[test]
    fn damaged_old_files_never_crash() {
        let mut r = 7u32;
        let heads: [&[u8]; 9] = [b".snd\0\0\0\x1C\0\0\0\xFF\0\0\0\x03\0\0\x1F\x40\0\0\0\x02", b"Creative Voice File\x1A\x1A\0", b"FORM\0\0\0\x108SVXVHDR\0\0\0\x14", b"#!AMR\n", b"#!AMR-WB\n", b"Extended Module: ", b"IMPM", b"M", b"\0\0\0\x18ftyp"];
        for h in heads {
            for round in 0..60 {
                let mut b = h.to_vec();
                b.extend((0..1500 + round * 20).map(|_| { r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (r >> 24) as u8 & if round % 2 == 0 { 255 } else { 15 } }));
                if h == b"M" {
                    b[1080..1084].copy_from_slice(b"M.K.");
                }
                let _ = speech_in_3gp(&b);
                if let Some(f) = reader(&b, "") {
                    // A damaged tune could play for an hour: stop after its first moment.
                    let p = Progress::default();
                    p.cancel.store(f as *const () == tracker as *const (), Relaxed);
                    let _ = f(&b, &p);
                }
            }
        }
    }
}
