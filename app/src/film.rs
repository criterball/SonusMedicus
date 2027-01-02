//! The sound of films as they come from DVDs (VOB), old video files (MPG), television (TS) and camcorders (M2TS, MTS).
//! Taken out of the film piece by piece, so the size of the film does not matter. Own code, made from the descriptions of the formats.

use crate::ac3::Ac3;
use crate::files::{plain, remark, Pile, Progress};
use crate::old::Opened;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    /// Packets of any length, one behind the other.
    Disc,
    /// Small packets of this length, and where in them the real packet begins.
    Air(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Mpeg, Aac, Dolby, DvdPlain, BluPlain, Dts, TrueHd, Other }

impl Kind {
    fn read_here(self) -> bool {
        matches!(self, Kind::Mpeg | Kind::Aac | Kind::Dolby | Kind::DvdPlain | Kind::BluPlain)
    }
    fn name(self) -> &'static str {
        match self { Kind::Dts => "DTS", Kind::TrueHd => "Dolby TrueHD", _ => "a kind of sound" }
    }
}

/// Is this a film of that sort? By the first bytes.
pub fn shape(head: &[u8]) -> Option<Shape> {
    // A disc may begin with the wrapping of a Video CD.
    if head.starts_with(&[0, 0, 1, 0xBA]) || head.starts_with(b"RIFF") && head.get(8..12) == Some(b"CDXA") {
        return Some(Shape::Disc);
    }
    for (size, lead) in [(188, 0), (192, 4), (204, 0)] {
        // The recording may begin in the middle of a packet; six beginnings in the right distance are no chance.
        const ROW: usize = 6;
        if (0..head.len().saturating_sub(size * (ROW - 1))).any(|from| (0..ROW).all(|k| head[from + k * size] == 0x47)) && head.iter().any(|b| *b != 0x47) {
            return Some(Shape::Air(size, lead));
        }
    }
    None
}

/// Some sound of one track: what stood before it, which says how plain samples are written, and the sound itself.
struct Piece { track: u16, about: [u8; 4], data: Vec<u8> }

#[derive(Default)]
struct Track { id: u16, kind: Option<Kind>, pieces: usize, locked: usize }

struct Film {
    file: File,
    len: u64,
    read: u64,
    buf: Vec<u8>,
    at: usize,
    shape: Shape,
    /// Only this track is wanted; none yet: all of them.
    want: Option<u16>,
    tracks: Vec<Track>,
    /// Lists of contents that are not complete yet, and where the lists of the programs are.
    lists: HashMap<u16, Vec<u8>>,
    programs: Vec<u16>,
    /// What came of each track since its last beginning, and the number of its last packet.
    open: HashMap<u16, Vec<u8>>,
    number: HashMap<u16, u8>,
    lost: usize,
    done: Arc<AtomicU32>,
}

const STEP: usize = 1 << 20;
/// So much is looked at before a track is chosen.
const LOOK: u64 = 48 << 20;

impl Film {
    fn new(path: &Path, shape: Shape) -> Result<Film, String> {
        let file = File::open(path).map_err(plain)?;
        let len = file.metadata().map_err(plain)?.len();
        Ok(Film { file, len, read: 0, buf: vec![], at: 0, shape, want: None, tracks: vec![], lists: HashMap::new(), programs: vec![], open: HashMap::new(), number: HashMap::new(), lost: 0, done: Arc::default() })
    }
    fn rewind(&mut self, want: u16) -> Result<(), String> {
        self.file.seek(SeekFrom::Start(0)).map_err(plain)?;
        (self.read, self.at, self.lost, self.want) = (0, 0, 0, Some(want));
        self.buf.clear();
        self.open.clear();
        self.number.clear();
        Ok(())
    }
    /// Are there so many bytes from here on?
    fn need(&mut self, n: usize) -> std::io::Result<bool> {
        while self.buf.len() - self.at < n {
            self.buf.drain(..self.at);
            self.at = 0;
            let k = (&mut self.file).take(STEP as u64).read_to_end(&mut self.buf)?;
            self.read += k as u64;
            self.done.store((self.read * 1000 / self.len.max(1)).min(999) as u32, Relaxed);
            if k == 0 {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn track(&mut self, id: u16, kind: Kind) -> &mut Track {
        let i = self.tracks.iter().position(|t| t.id == id).unwrap_or_else(|| {
            self.tracks.push(Track { id, kind: Some(kind), ..Default::default() });
            self.tracks.len() - 1
        });
        &mut self.tracks[i]
    }
    fn next(&mut self) -> std::io::Result<Option<Piece>> {
        match self.shape {
            Shape::Disc => self.next_disc(),
            Shape::Air(size, lead) => self.next_air(size, lead),
        }
    }
    fn next_disc(&mut self) -> std::io::Result<Option<Piece>> {
        while self.need(4)? {
            let b = &self.buf[self.at..];
            if b[..3] != [0, 0, 1] {
                self.at += 1;
                continue;
            }
            let id = b[3];
            if id < 0xBB {
                // The head of a group of packets; its first bits tell the older from the newer way.
                let more = if id == 0xBA && self.need(14)? { let b = &self.buf[self.at..]; if b[4] >> 6 == 1 { 14 + (b[13] & 7) as usize } else { 12 } } else { 4 };
                self.at += more.min(self.buf.len() - self.at);
                continue;
            }
            if !self.need(6)? {
                break;
            }
            let size = 6 + u16::from_be_bytes([self.buf[self.at + 4], self.buf[self.at + 5]]) as usize;
            // At the very end a packet may be cut off.
            self.need(size)?;
            let packet = self.at..(self.at + size).min(self.buf.len());
            self.at = packet.end;
            if !(id == 0xBD || (0xC0..0xE0).contains(&id)) {
                continue;
            }
            let Some((from, locked)) = inside(&self.buf[packet.clone()]) else { continue };
            let data = &self.buf[packet.start + from..packet.end];
            let (track, kind, lead) = if id != 0xBD { (id as u16, Kind::Mpeg, 0) } else {
                let Some(sub) = data.first() else { continue };
                match sub {
                    0x80..0x88 => (0xBD00 | *sub as u16, Kind::Dolby, 4),
                    0x88..0x90 => (0xBD00 | *sub as u16, Kind::Dts, 4),
                    0xA0..0xA8 => (0xBD00 | *sub as u16, Kind::DvdPlain, 7),
                    _ => continue,
                }
            };
            if self.want.is_some_and(|w| w != track) || data.len() <= lead {
                continue;
            }
            let about = if kind == Kind::DvdPlain { [data[5], 0, 0, 0] } else { [0; 4] };
            let data = data[lead..].to_vec();
            let t = self.track(track, kind);
            if locked {
                t.locked += 1;
                continue;
            }
            t.pieces += 1;
            return Ok(Some(Piece { track, about, data }));
        }
        Ok(None)
    }
    fn next_air(&mut self, size: usize, lead: usize) -> std::io::Result<Option<Piece>> {
        loop {
            if !self.need(lead + 188)? {
                break;
            }
            let more = self.need(lead + size + 1)?;
            let b = &self.buf[self.at..];
            if b[lead] != 0x47 || more && b[lead + size] != 0x47 {
                // The last good packet before a damaged place is given up as well: nothing tells it from a chance hit.
                self.at += 1;
                continue;
            }
            let p: [u8; 188] = b[lead..lead + 188].try_into().unwrap();
            self.at += size.min(b.len());
            let (pid, first) = (u16::from_be_bytes([p[1] & 0x1F, p[2]]), p[1] & 0x40 != 0);
            let locked = p[3] >> 6 != 0;
            let from = if p[3] & 0x20 != 0 { 5 + p[4] as usize } else { 4 };
            if p[3] & 0x10 == 0 || from >= 188 || p[1] & 0x80 != 0 {
                continue;
            }
            let body = &p[from..];
            if self.want.is_none() && (pid == 0 || self.programs.contains(&pid)) {
                self.list(pid, first, body);
                continue;
            }
            let Some(t) = self.tracks.iter_mut().find(|t| t.id == pid).filter(|_| self.want.is_none_or(|w| w == pid)) else { continue };
            if locked {
                t.locked += 1;
                continue;
            }
            let kind = t.kind;
            // Packets are numbered from 0 to 15; the same number twice is the same packet again.
            let fresh = p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x80 != 0;
            let number = p[3] & 15;
            match self.number.insert(pid, number) {
                Some(n) if n == number && !fresh => continue,
                Some(n) if (n + 1) & 15 != number && !fresh => {
                    self.lost += 1;
                    // What is torn in the middle can still be used by the kinds that find their own way.
                }
                _ => {}
            }
            let old = self.open.get_mut(&pid);
            let ready = match old {
                Some(o) if first || o.len() > 4 << 20 => Some(std::mem::replace(o, body.to_vec())),
                Some(o) => { o.extend_from_slice(body); None }
                None => { if first { self.open.insert(pid, body.to_vec()); } None }
            };
            if let Some(piece) = ready.and_then(|b| self.whole(pid, kind, &b)) {
                return Ok(Some(piece));
            }
        }
        // What was waiting for its end.
        while let Some(pid) = self.open.keys().next().copied() {
            let b = self.open.remove(&pid).unwrap();
            let kind = self.tracks.iter().find(|t| t.id == pid).and_then(|t| t.kind);
            if let Some(piece) = self.whole(pid, kind, &b) {
                return Ok(Some(piece));
            }
        }
        Ok(None)
    }
    fn whole(&mut self, pid: u16, kind: Option<Kind>, b: &[u8]) -> Option<Piece> {
        let t = self.tracks.iter_mut().find(|t| t.id == pid)?;
        let (from, locked) = inside(b)?;
        if locked {
            t.locked += 1;
            return None;
        }
        // The length, if it is told: behind it there is only filling.
        let told = u16::from_be_bytes([b[4], b[5]]) as usize;
        let data = b.get(from..if told > 0 { (told + 6).min(b.len()) } else { b.len() })?;
        let (about, data) = if kind == Some(Kind::BluPlain) { (data.get(..4)?.try_into().unwrap(), &data[4..]) } else { ([0; 4], data) };
        t.pieces += 1;
        Some(Piece { track: pid, about, data: data.to_vec() })
    }
    /// Lists of contents: which programs there are, and which tracks a program has.
    fn list(&mut self, pid: u16, first: bool, body: &[u8]) {
        if first {
            let from = 1 + body[0] as usize;
            self.lists.insert(pid, body.get(from..).unwrap_or(&[]).to_vec());
        } else if let Some(l) = self.lists.get_mut(&pid) {
            l.extend_from_slice(body);
        }
        let Some(l) = self.lists.get(&pid).filter(|l| l.len() >= 3) else { return };
        let end = 3 + (u16::from_be_bytes([l[1], l[2]]) & 0xFFF) as usize;
        if l.len() < end || end < 16 {
            return;
        }
        let l = self.lists.remove(&pid).unwrap();
        // The last four bytes are a checksum.
        let l = &l[..end - 4];
        let pid_at = |i: usize| u16::from_be_bytes([l[i] & 0x1F, l[i + 1]]);
        if pid == 0 && l[0] == 0 {
            for i in (8..l.len() - 3).step_by(4) {
                let p = pid_at(i + 2);
                if (l[i], l[i + 1]) != (0, 0) && !self.programs.contains(&p) {
                    self.programs.push(p);
                }
            }
        } else if pid != 0 && l[0] == 2 && l.len() >= 12 {
            let about = (u16::from_be_bytes([l[10], l[11]]) & 0xFFF) as usize;
            let blu = l.get(12..12 + about).is_some_and(|d| names(d).any(|(t, d)| t == 5 && d.starts_with(b"HDMV")));
            let mut i = 12 + about;
            while i + 5 <= l.len() {
                let more = (u16::from_be_bytes([l[i + 3], l[i + 4]]) & 0xFFF) as usize;
                let d = l.get(i + 5..i + 5 + more).unwrap_or(&[]);
                let kind = match l[i] {
                    3 | 4 => Some(Kind::Mpeg),
                    0x0F => Some(Kind::Aac),
                    0x11 => Some(Kind::Other),
                    0x80 if blu => Some(Kind::BluPlain),
                    0x81 | 0x87 => Some(Kind::Dolby),
                    0x84 if blu => Some(Kind::Dolby),
                    0x82 => Some(Kind::Dts),
                    0x85 | 0x86 if blu => Some(Kind::Dts),
                    0x83 if blu => Some(Kind::TrueHd),
                    // Private data: what it is stands behind it.
                    6 => names(d).find_map(|(t, d)| match t {
                        0x6A | 0x7A => Some(Kind::Dolby),
                        0x7B => Some(Kind::Dts),
                        0x7C => Some(Kind::Other),
                        5 if d.starts_with(b"AC-3") || d.starts_with(b"EAC3") => Some(Kind::Dolby),
                        5 if d.starts_with(b"DTS") => Some(Kind::Dts),
                        5 if d.starts_with(b"Opus") => Some(Kind::Other),
                        _ => None,
                    }),
                    _ => None,
                };
                if let Some(k) = kind {
                    self.track(pid_at(i + 1), k);
                }
                i += 5 + more;
            }
        }
    }
}

/// The remarks in a list of contents: number and content.
fn names(mut d: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    std::iter::from_fn(move || {
        let (t, n) = (*d.first()?, *d.get(1)? as usize);
        let r = d.get(2..2 + n)?;
        d = &d[2 + n..];
        Some((t, r))
    })
}

/// Where in a packet the content begins, and whether it is locked.
fn inside(b: &[u8]) -> Option<(usize, bool)> {
    if b.get(..3)? != [0, 0, 1] {
        return None;
    }
    let mut i = 6;
    if b.get(6)? >> 6 == 2 {
        i = 9 + *b.get(8)? as usize;
        return (i <= b.len()).then_some((i, b[6] >> 4 & 3 != 0));
    }
    // The older way.
    while *b.get(i)? == 0xFF {
        i += 1;
    }
    if b.get(i)? >> 6 == 1 {
        i += 2;
    }
    i += match b.get(i)? >> 4 { 2 => 5, 3 => 10, _ => 1 };
    (i <= b.len()).then_some((i, false))
}

/// The sound of one track as one long stream.
struct Stream { film: Film, piece: Vec<u8>, at: usize }

impl Read for Stream {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.at >= self.piece.len() {
            match self.film.next()? {
                Some(p) if Some(p.track) == self.film.want => (self.piece, self.at) = (p.data, 0),
                Some(_) => {}
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.piece.len() - self.at);
        out[..n].copy_from_slice(&self.piece[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Plain samples as DVDs and Blu-ray discs have them.
#[derive(Default)]
struct Plain { about: [u8; 4], rest: Vec<u8>, values: Vec<f32> }

impl Plain {
    /// Rate, and the channels; nothing for what the description does not allow.
    fn give(&mut self, p: &Piece, blu: bool) -> Option<(u32, Vec<Vec<f32>>)> {
        let a = p.about;
        let (rate, bits, order): (u32, u8, &[usize]) = if blu {
            let order: &[usize] = match a[2] >> 4 {
                1 => &[0],
                3 => &[0, 1],
                4 | 5 => &[0, 1, 2],
                6 | 7 => &[0, 1, 2, 3],
                8 => &[0, 1, 2, 3, 4],
                // The deep channel comes last there, but fourth everywhere else.
                9 => &[0, 1, 2, 5, 3, 4],
                10 => &[0, 1, 2, 4, 5, 3, 6],
                11 => &[0, 1, 2, 7, 4, 5, 3, 6],
                _ => return None,
            };
            (match a[2] & 15 { 1 => 48000, 4 => 96000, 5 => 192_000, _ => return None }, match a[3] >> 6 { 1 => 16, 2 => 20, 3 => 24, _ => return None }, order)
        } else {
            ([48000, 96000, 44100, 32000][(a[0] >> 4 & 3) as usize], *[16, 20, 24].get((a[0] >> 6) as usize)?, &[0, 1, 2, 3, 4, 5, 6, 7][..(a[0] & 7) as usize + 1])
        };
        // Every packet of a Blu-ray disc begins with the first channel.
        if blu || a != self.about {
            self.rest.clear();
            self.values.clear();
        }
        self.about = a;
        self.rest.extend_from_slice(&p.data);
        let wide = |h: u8, m: u8, l: u8| (i32::from_be_bytes([h, m, l, 0]) >> 8) as f32 / 8_388_608.0;
        let group = match (blu, bits) { (_, 16) => 2, (true, _) => 3, (false, 20) => 10, _ => 12 };
        let whole = self.rest.len() / group * group;
        for g in self.rest[..whole].chunks_exact(group) {
            match group {
                2 => self.values.push(i16::from_be_bytes([g[0], g[1]]) as f32 / 32768.0),
                3 => self.values.push(wide(g[0], g[1], g[2])),
                // Four values: first the upper 16 bits of each, then what is below.
                10 => (0..4).for_each(|i| self.values.push(wide(g[i * 2], g[i * 2 + 1], if i % 2 == 0 { g[8 + i / 2] & 0xF0 } else { g[8 + i / 2] << 4 }))),
                _ => (0..4).for_each(|i| self.values.push(wide(g[i * 2], g[i * 2 + 1], g[8 + i]))),
            }
        }
        self.rest.drain(..whole);
        // On Blu-ray discs an odd number of channels is filled up with an empty one.
        let n = if blu { order.len().next_multiple_of(2) } else { order.len() };
        let whole = self.values.len() / n * n;
        let ch = order.iter().map(|c| self.values[..whole].iter().skip(*c).step_by(n).copied().collect()).collect();
        self.values.drain(..whole);
        Some((rate, ch))
    }
}

pub enum Failed {
    /// Perhaps the system can do it.
    Unknown(String),
    /// Nobody can, or the user stopped it.
    Final(String),
}

pub fn open(path: &Path, shape: Shape, p: &Progress) -> Result<Opened, Failed> {
    let fail = |e: std::io::Error| Failed::Final(plain(e));
    let stop = || Failed::Final(String::new());
    let mut film = Film::new(path, shape).map_err(Failed::Final)?;
    // First a look at what is there.
    while film.read < LOOK || film.tracks.iter().all(|t| t.pieces + t.locked == 0) {
        if p.cancel.load(Relaxed) {
            return Err(stop());
        }
        if film.next().map_err(fail)?.is_none() {
            break;
        }
    }
    let there: Vec<&Track> = film.tracks.iter().filter(|t| t.pieces > 0).collect();
    // On a DVD the last digits are the number of the track, whatever kind it is.
    let number = |t: &&&Track| if shape == Shape::Disc { (t.id & 7) as usize } else { 0 };
    let Some(t) = there.iter().filter(|t| t.kind.is_some_and(Kind::read_here)).min_by_key(number) else {
        return Err(if film.tracks.iter().any(|t| t.locked > 0) {
            Failed::Final("This film is locked (copy protection or pay television); its sound cannot be read.".into())
        } else if let Some(t) = there.first() {
            Failed::Unknown(format!("The sound of this film is {}, which cannot be read here.", t.kind.unwrap_or(Kind::Other).name()))
        } else {
            Failed::Unknown("There is no sound in this film.".into())
        });
    };
    let (id, kind, many) = (t.id, t.kind.unwrap_or(Kind::Other), there.len());
    let which = there.iter().position(|x| x.id == id).unwrap_or(0);
    film.rewind(id).map_err(Failed::Final)?;
    let done = film.done.clone();
    let mut pile = Pile::new(0);
    let (mut damaged, mut early) = (0, false);
    let opened = match kind {
        Kind::Mpeg | Kind::Aac => {
            let r = crate::files::stream(Box::new(Stream { film, piece: vec![], at: 0 }), if kind == Kind::Aac { "aac" } else { "mp2" }, done, p);
            match r {
                Err(e) if e.is_empty() => return Err(stop()),
                Err(e) => return Err(Failed::Unknown(e)),
                // So low a rate is often only the lower half of the sound; the system may know how to add the upper one.
                Ok((s, note)) if kind == Kind::Aac && s.rate <= 24000 && which == 0 => {
                    let better = crate::system::open(path, p).ok().filter(|b| b.rate > s.rate);
                    if p.cancel.load(Relaxed) {
                        return Err(stop());
                    }
                    Ok(better.map_or((s, note), |b| (b, None)))
                }
                r => r,
            }
        }
        _ => {
            let (mut dolby, mut plain): (Option<Ac3>, _) = (None, Plain::default());
            // What came before the first whole beginning.
            let mut lead: Vec<u8> = vec![];
            while let Some(x) = film.next().map_err(fail)? {
                if p.cancel.load(Relaxed) {
                    return Err(stop());
                }
                p.done.store(done.load(Relaxed).min(999), Relaxed);
                if x.track != id {
                    continue;
                }
                if kind == Kind::Dolby {
                    if let Some(d) = &mut dolby {
                        d.give(&x.data, &mut pile);
                        continue;
                    }
                    lead.extend_from_slice(&x.data);
                    if let Some(at) = crate::ac3::find(&lead) {
                        dolby = Ac3::new(&lead[at..]);
                        if let Some(d) = &mut dolby {
                            d.give(&lead[at..], &mut pile);
                        }
                        lead = vec![];
                    } else if lead.len() > 1 << 20 {
                        lead.drain(..1 << 19);
                    }
                } else {
                    match plain.give(&x, kind == Kind::BluPlain) {
                        Some((rate, ch)) => if !pile.add(rate, &ch) { early = true; break },
                        None => damaged += 1,
                    }
                }
            }
            if let Some(d) = &mut dolby {
                d.end(&mut pile);
                damaged += d.damaged;
            }
            damaged += film.lost;
            let changed = pile.changed;
            match pile.done() {
                Some(s) => Ok((s, remark(early, damaged, changed))),
                None => return Err(Failed::Unknown("No sound could be read from this film. It may be damaged.".into())),
            }
        }
    };
    let mut says = vec![];
    if many > 1 {
        says.push(format!("This film has {many} sound tracks; this is number {}.", which + 1));
    }
    if let Some(next) = goes_on(path) {
        says.push(format!("The film goes on in {next}."));
    }
    Ok(opened.map(|(s, note)| {
        says.extend(note);
        (s, (!says.is_empty()).then(|| says.join(" ")))
    }))
}

/// DVDs cut their films into files of 1 GB: VTS_01_1.VOB, VTS_01_2.VOB and so on.
fn goes_on(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let b = name.as_bytes();
    let shaped = b.len() == 12 && b[..4].eq_ignore_ascii_case(b"VTS_") && b[6] == b'_' && b[8..].eq_ignore_ascii_case(b".VOB") && name.is_ascii();
    let n = b.get(7).filter(|c| shaped && (b'1'..b'9').contains(c))?;
    let next = format!("{}{}{}", &name[..7], (n + 1) as char, &name[8..]);
    path.with_file_name(&next).is_file().then_some(next)
}

/// The sound of a track, for those who can only read forwards.
pub type Forwards = Box<dyn Read + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files;

    fn folder(name: &str) -> std::path::PathBuf {
        let d = std::path::PathBuf::from("target/sound-tests").join(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    /// A packet with its head, in the newer way or the older one.
    fn packet(id: u8, body: &[u8], new: bool, locked: bool) -> Vec<u8> {
        let head: &[u8] = if new { &[if locked { 0x90 } else { 0x80 }, 0x80, 5, 0x21, 0, 1, 0, 1] } else { &[0xFF, 0xFF, 0x60, 0x20, 0x21, 0, 1, 0, 1] };
        let mut p = vec![0, 0, 1, id];
        p.extend(((head.len() + body.len()) as u16).to_be_bytes());
        p.extend_from_slice(head);
        p.extend_from_slice(body);
        p
    }
    fn group(new: bool) -> Vec<u8> {
        if new { vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 0, 0, 3, 0xFA, 0xFF, 0xFF] } else { vec![0, 0, 1, 0xBA, 0x21, 0, 1, 0, 1, 0x80, 0, 1] }
    }
    fn disc(tracks: &[(u8, Vec<u8>)], new: bool, locked: bool) -> Vec<u8> {
        let mut out = vec![];
        let longest = tracks.iter().map(|t| t.1.len()).max().unwrap();
        for at in (0..longest).step_by(1800) {
            out.extend(group(new));
            // A picture packet whose content looks like the beginning of sound.
            out.extend(packet(0xE0, &[0, 0, 1, 0xC0, 0, 9, 1, 2, 3, 0, 0, 1, 0xBD], new, false));
            for (sub, d) in tracks {
                let part = &d[at.min(d.len())..(at + 1800).min(d.len())];
                let lead: &[u8] = if *sub >= 0xA0 { &[*sub, 1, 0, 0, 0, 0x01, 0x80] } else { &[*sub, 1, 0, 1] };
                out.extend(packet(0xBD, &[lead, part].concat(), new, locked));
            }
        }
        out.extend([0, 0, 1, 0xB9]);
        out
    }
    fn wave(n: usize, k: f32) -> Vec<i16> {
        (0..n).flat_map(|i| [(i as f32 * k).sin() * 9000.0, (i as f32 * k * 1.7).sin() * 5000.0]).map(|v| v as i16).collect()
    }
    fn bytes(w: &[i16]) -> Vec<u8> {
        w.iter().flat_map(|v| v.to_be_bytes()).collect()
    }
    fn same(s: &crate::sound::Sound, w: &[i16]) {
        assert_eq!((s.ch.len(), s.len()), (2, w.len() / 2));
        for c in 0..2 {
            assert!(s.ch[c].data.iter().zip(w.iter().skip(c).step_by(2)).all(|(a, b)| *a == *b as f32 / 32768.0));
        }
    }
    /// In small packets, each wrapped as `size` asks for.
    fn air(pieces: &[(u16, Vec<u8>)], list: &[(u8, u16, &[u8])], blu: bool, size: usize) -> Vec<u8> {
        let mut out = vec![];
        let mut number = HashMap::<u16, u8>::new();
        let mut put = |pid: u16, body: &[u8], section: bool| {
            let body = if section { [&[0u8][..], body].concat() } else { body.to_vec() };
            for (i, part) in body.chunks(184).enumerate() {
                let n = number.entry(pid).or_insert(15);
                *n = (*n + 1) & 15;
                out.extend(vec![1u8; if size == 192 { 4 } else { 0 }]);
                out.extend([0x47, (pid >> 8) as u8 | if i == 0 { 0x40 } else { 0 }, pid as u8]);
                let fill = 184 - part.len();
                if section || fill == 0 {
                    out.push(0x10 | *n);
                    out.extend_from_slice(part);
                    out.extend(vec![0xFF; fill]);
                } else {
                    out.extend([0x30 | *n, fill as u8 - 1]);
                    if fill > 1 { out.push(0) }
                    out.extend(vec![0xFF; fill.saturating_sub(2)]);
                    out.extend_from_slice(part);
                }
                out.extend(vec![0u8; if size == 204 { 16 } else { 0 }]);
            }
        };
        let section = |id: u8, body: Vec<u8>| [vec![id, 0xB0, body.len() as u8 + 4], body, vec![0; 4]].concat();
        put(0, &section(0, vec![0, 1, 0xC1, 0, 0, 0, 0, 0xE0, 0x10, 0, 1, 0xE1, 0]), true);
        let about: &[u8] = if blu { b"\x05\x04HDMV" } else { b"" };
        let mut l = vec![0, 1, 0xC1, 0, 0, 0xE1, 1, 0xF0, about.len() as u8];
        l.extend_from_slice(about);
        for (kind, pid, d) in list {
            l.extend([*kind, 0xE0 | (pid >> 8) as u8, *pid as u8, 0xF0, d.len() as u8]);
            l.extend_from_slice(d);
        }
        put(0x100, &section(2, l), true);
        for (pid, d) in pieces {
            put(*pid, d, false);
        }
        out
    }
    fn dolby(seconds: usize, channels: u16, k: f32) -> Vec<u8> {
        use oxideav_core::{CodecId, CodecParameters, Frame};
        let mut want = CodecParameters::audio(CodecId::new("ac3"));
        (want.sample_rate, want.channels, want.bit_rate, want.sample_format) = (Some(48000), Some(channels), Some(192_000), Some(oxideav_core::SampleFormat::S16));
        let mut e = oxideav_ac3::encoder::make_encoder(&want).unwrap();
        let n = seconds * 48000;
        let data = (0..n).flat_map(|i| vec![((i as f32 * k).sin() * 12000.0) as i16; channels as usize]).flat_map(i16::to_le_bytes).collect();
        e.send_frame(&Frame::Audio(oxideav_core::AudioFrame { samples: n as u32, pts: Some(0), data: vec![data] })).unwrap();
        e.flush().unwrap();
        std::iter::from_fn(|| e.receive_packet().ok()).flat_map(|k| k.data.to_vec()).collect()
    }

    #[test]
    fn plain_sound_of_discs() {
        let d = folder("film");
        let (a, b) = (wave(20_000, 0.05), wave(20_000, 0.09));
        for new in [true, false] {
            let f = d.join(format!("VTS_0{}_1.VOB", 1 + new as u8));
            std::fs::write(&f, disc(&[(0xA1, bytes(&b)), (0xA0, bytes(&a))], new, false)).unwrap();
            let (s, note) = files::open(&f, &Progress::default()).unwrap();
            same(&s, &a);
            assert_eq!(s.rate, 48000);
            assert!(note.unwrap().contains("2 sound tracks"));
        }
        std::fs::write(d.join("VTS_01_2.VOB"), b"x").unwrap();
        assert!(files::open(&d.join("VTS_01_1.VOB"), &Progress::default()).unwrap().1.unwrap().contains("VTS_01_2.VOB"));
        let f = d.join("locked.vob");
        std::fs::write(&f, disc(&[(0xA0, bytes(&a))], true, true)).unwrap();
        assert!(files::open(&f, &Progress::default()).err().unwrap().contains("locked"));
    }
    #[test]
    fn plain_sound_of_blu_ray_and_television() {
        let d = folder("film");
        let a = wave(9_600, 0.05);
        let pieces: Vec<_> = a.chunks(960).map(|w| (0x1100, packet(0xBD, &[vec![0x07, 0x80, 0x31, 0x40], bytes(w)].concat(), true, false))).collect();
        for size in [188, 192, 204] {
            let f = d.join(format!("{size}.m2ts"));
            let all = air(&pieces, &[(0x1B, 0x1011, b""), (0x80, 0x1100, b"")], true, size);
            std::fs::write(&f, &all).unwrap();
            let (s, note) = files::open(&f, &Progress::default()).unwrap();
            same(&s, &a);
            assert_eq!(note, None);
            // Cut off in the middle of a packet, and a lost packet: most of it is still there.
            let mut cut = all[77..].to_vec();
            cut.splice(..0, all.iter().copied().take(size * 2).collect::<Vec<_>>());
            cut.drain(size * 50..size * 51);
            std::fs::write(&f, &cut).unwrap();
            let (s, note) = files::open(&f, &Progress::default()).unwrap();
            assert!(s.len() > 7_000 && note.unwrap().contains("damaged"), "{}", s.len());
        }
    }
    #[test]
    fn dolby_in_films_and_changing_channels() {
        let d = folder("film");
        // Advertising in stereo, then the film with six channels.
        let (two, six) = (dolby(1, 2, 0.05), dolby(1, 6, 0.05));
        let all = [two.clone(), six].concat();
        let pieces: Vec<_> = all.chunks(3000).map(|c| (0x200, packet(0xBD, c, true, false))).collect();
        for (kind, about) in [(0x81, &b""[..]), (6, &b"\x6A\x01\x00"[..])] {
            let f = d.join(format!("dolby{kind}.ts"));
            std::fs::write(&f, air(&pieces, &[(2, 0x1FF, b""), (kind, 0x200, about)], false, 188)).unwrap();
            let (s, note) = files::open(&f, &Progress::default()).unwrap();
            assert_eq!((s.rate, s.ch.len()), (48000, 2));
            assert!(s.len() >= 96_000 - 1536 && note.unwrap().contains("channels"), "{}", s.len());
            assert!(s.loudest(70_000..90_000) > 0.3);
        }
        // The film begins in the middle of a piece.
        let f = d.join("middle.vob");
        std::fs::write(&f, disc(&[(0x80, two[500..].to_vec())], true, false)).unwrap();
        let (s, _) = files::open(&f, &Progress::default()).unwrap();
        assert!(s.len() > 40_000);
    }
    #[test]
    fn damage_does_no_harm() {
        let d = folder("film-damaged");
        let a = bytes(&wave(4_000, 0.05));
        let good = [disc(&[(0xA0, a.clone()), (0x80, dolby(1, 2, 0.05))], true, false),
            air(&a.chunks(960).map(|w| (0x1100, packet(0xBD, &[&[7, 0x80, 0x31, 0x40], w].concat(), true, false))).collect::<Vec<_>>(), &[(0x80, 0x1100, b""), (3, 0x1101, b"\x0A\x04eng\x00")], true, 192)];
        let mut r = 7u32;
        let mut dice = |n: usize| { r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (r >> 8) as usize % n };
        for turn in 0..120 {
            let mut b = good[turn % 2].clone();
            b.truncate(b.len() - dice(b.len() / 2));
            for _ in 0..1 + dice(60) {
                let i = if turn % 3 == 0 { 12 + dice(600) } else { 12 + dice(b.len() - 12) };
                b[i] = [0, 255, 1, dice(256) as u8][dice(4)];
            }
            let f = d.join("x");
            std::fs::write(&f, &b).unwrap();
            if let Some(s) = shape(&b[..2048]) {
                let _ = open(&f, s, &Progress::default());
            }
        }
    }
    #[test]
    fn other_files_are_not_films() {
        assert_eq!(shape(&[0x47; 300]), None);
        assert_eq!(shape(b"RIFF\0\0\0\0WAVEfmt "), None);
        let text: Vec<u8> = b"export const A = 'GGGG';\n".iter().copied().cycle().take(2048).collect();
        assert_eq!(shape(&text), None);
    }
}
