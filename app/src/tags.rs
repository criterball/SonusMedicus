//! Title, artist and the rest of what a file says about itself, and how each kind of file writes it down.

use crate::sound::Mark;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{Metadata, MetadataReader, MetadataRevision, RawValue, StandardTag, StandardVisualKey};
use symphonia::default::meta::Id3v2Reader;

/// A marker as files hold it: seconds, and a name if it has one.
pub type Place = (f64, String);

/// Every file wants a name; "Marker 3" is none for us.
fn label(i: usize, name: &str) -> String {
    if name.is_empty() { format!("Marker {}", i + 1) } else { name.into() }
}
fn own_name(v: &str) -> String {
    let v = v.trim_matches(['\0', ' ']);
    if v.strip_prefix("Marker ").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) { String::new() } else { v.into() }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub composer: String,
    /// A year, or a whole date.
    pub year: String,
    pub track: String,
    pub genre: String,
    pub comment: String,
    /// Kind (image/jpeg or image/png) and the picture file itself.
    pub cover: Option<(String, Vec<u8>)>,
}

/// The kind of a picture by its first bytes.
pub fn picture_kind(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) { Some("image/jpeg") } else if b.starts_with(b"\x89PNG\r\n\x1a\n") { Some("image/png") } else { None }
}

/// A number, small end first.
fn num(b: &[u8], at: usize, n: usize) -> Option<usize> {
    Some(b.get(at..at.checked_add(n)?)?.iter().rev().fold(0u64, |a, v| a << 8 | *v as u64) as usize)
}
fn words(b: &[u8]) -> String {
    String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect::<Vec<_>>())
}

fn little(n: usize) -> [u8; 4] {
    (n as u32).to_le_bytes()
}
fn big(n: usize) -> [u8; 4] {
    (n as u32).to_be_bytes()
}

impl Tags {
    pub fn is_empty(&self) -> bool {
        *self == Tags::default()
    }
    /// One entry by the name that AU and Windows Media files give it. The first answer counts.
    fn named(&mut self, name: &str, v: &str) {
        let name = name.to_lowercase();
        let to = match name.strip_prefix("wm/").unwrap_or(&name) {
            "title" => &mut self.title,
            "artist" | "author" => &mut self.artist,
            "album" | "albumtitle" => &mut self.album,
            "albumartist" | "album_artist" => &mut self.album_artist,
            "composer" => &mut self.composer,
            "year" | "date" => &mut self.year,
            "track" | "tracknumber" => &mut self.track,
            "genre" => &mut self.genre,
            "comment" | "description" => &mut self.comment,
            _ => return,
        };
        if to.is_empty() {
            *to = v.trim_matches(['\0', ' ', '\r', '\n']).to_string();
        }
    }
    /// The words in the head of an AU file: lines like "title=...", or just a remark.
    pub fn au(b: &[u8]) -> Tags {
        let text = String::from_utf8_lossy(b);
        let text = text.trim_matches(['\0', ' ', '\r', '\n']);
        let mut t = Tags::default();
        for (n, v) in text.lines().filter_map(|l| l.split_once('=')) {
            t.named(n.trim(), v);
        }
        if t.is_empty() {
            t.comment = text.to_string();
        }
        t
    }
    /// One entry of a Windows Media file.
    fn media(&mut self, name: &str, kind: usize, v: &[u8]) {
        match kind {
            0 => self.named(name, &words(v)),
            3..=5 => self.named(name, &num(v, 0, v.len().min(8)).unwrap_or(0).to_string()),
            // Kind, size, type and name of the picture, then the picture itself.
            1 if name == "WM/Picture" && self.cover.is_none() => {
                let mut from = 5;
                for _ in 0..2 {
                    while v.get(from..from + 2).is_some_and(|c| c != [0, 0]) { from += 2 }
                    from += 2;
                }
                self.cover = v.get(from..).and_then(|p| Some((picture_kind(p)?.to_string(), p.to_vec())));
            }
            _ => {}
        }
    }
    /// The head of a Windows Media file (ASF).
    pub fn asf(b: &[u8]) -> Tags {
        let mut t = Tags::default();
        let Some(whole) = num(b, 16, 8) else { return t };
        let mut rest = b.get(30..whole.min(b.len())).unwrap_or(&[]);
        while let Some(size) = num(rest, 16, 8).filter(|s| (24..=rest.len()).contains(s)) {
            let body = &rest[24..size];
            if rest.starts_with(&[0x33, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0, 0xAA, 0, 0x62, 0xCE, 0x6C]) {
                // Five lengths, then the texts: title, artist, rights, description, rating.
                let mut at = 10;
                for (i, name) in ["title", "artist", "", "description", ""].into_iter().enumerate() {
                    let n = num(body, i * 2, 2).unwrap_or(0);
                    if let Some(v) = body.get(at..at + n) { t.named(name, &words(v)) }
                    at += n;
                }
            } else if rest.starts_with(&[0x40, 0xA4, 0xD0, 0xD2, 0x07, 0xE3, 0xD2, 0x11, 0x97, 0xF0, 0, 0xA0, 0xC9, 0x5E, 0xA8, 0x50]) {
                let mut at = 2;
                for _ in 0..num(body, 0, 2).unwrap_or(0) {
                    let mut part = || { let n = num(body, at, 2)?; let p = body.get(at + 2..at + 2 + n)?; at += 2 + n; Some(p) };
                    let Some(name) = part().map(words) else { break };
                    let Some(kind) = num(body, at, 2) else { break };
                    at += 2;
                    let mut part = || { let n = num(body, at, 2)?; let p = body.get(at + 2..at + 2 + n)?; at += 2 + n; Some(p) };
                    let Some(v) = part() else { break };
                    t.media(&name, kind, v);
                }
            } else if rest.starts_with(&[0xB5, 0x03, 0xBF, 0x5F, 0x2E, 0xA9, 0xCF, 0x11, 0x8E, 0xE3, 0, 0xC0, 0x0C, 0x20, 0x53, 0x65]) {
                // A second head inside: entries that are too large for the first place, such as pictures.
                let mut inner = body.get(22..).unwrap_or(&[]);
                while let Some(size) = num(inner, 16, 8).filter(|s| (24..=inner.len()).contains(s)) {
                    let list = &inner[24..size];
                    if inner.starts_with(&[0x94, 0x1C, 0x23, 0x44, 0x98, 0x94, 0xD1, 0x49, 0xA1, 0x41, 0x1D, 0x13, 0x4E, 0x45, 0x70, 0x54]) {
                        let mut at = 2;
                        for _ in 0..num(list, 0, 2).unwrap_or(0) {
                            let (Some(n), Some(kind), Some(len)) = (num(list, at + 4, 2), num(list, at + 6, 2), num(list, at + 8, 4)) else { break };
                            let (Some(name), Some(v)) = (list.get(at + 12..at + 12 + n), list.get(at + 12 + n..at + 12 + n + len)) else { break };
                            t.media(&words(name), kind, v);
                            at += 12 + n + len;
                        }
                    }
                    inner = &inner[size..];
                }
            }
            rest = &rest[size..];
        }
        t
    }
    /// Takes in what the reader of a file has found. The first answer counts, unless a later one is the same but longer:
    /// old MP3 files keep a second, shortened list at their end.
    pub fn collect(&mut self, mut from: Metadata<'_>) {
        while let Some(m) = from.current().cloned() {
            self.take(&m);
            if from.pop().is_none() {
                break;
            }
        }
    }
    fn take(&mut self, m: &MetadataRevision) {
        for t in &m.media.tags {
            use StandardTag::*;
            let year = |y: &u16| y.to_string();
            let raw = match &t.raw.value { RawValue::String(s) => s.to_string(), _ => String::new() };
            let (to, v) = match &t.std {
                Some(TrackTitle(v)) => (&mut self.title, v.to_string()),
                Some(Artist(v)) => (&mut self.artist, v.to_string()),
                Some(Album(v)) => (&mut self.album, v.to_string()),
                Some(AlbumArtist(v)) => (&mut self.album_artist, v.to_string()),
                Some(Composer(v) | Writer(v)) => (&mut self.composer, v.to_string()),
                Some(ReleaseDate(v) | RecordingDate(v)) => (&mut self.year, v.to_string()),
                Some(ReleaseYear(v) | RecordingYear(v)) => (&mut self.year, year(v)),
                Some(TrackNumber(v)) => (&mut self.track, v.to_string()),
                Some(Genre(v)) => (&mut self.genre, v.to_string()),
                Some(Comment(v)) => (&mut self.comment, v.to_string()),
                _ => match t.raw.key.to_uppercase().as_str() {
                    "TYER" | "DATE" | "ICRD" | "YEAR" => (&mut self.year, raw),
                    _ => continue,
                },
            };
            let v = v.trim_matches(['\0', ' ']);
            if to.is_empty() || v.len() > to.len() && v.starts_with(to.as_str()) {
                *to = v.into();
            }
        }
        for v in &m.media.visuals {
            let front = v.usage == Some(StandardVisualKey::FrontCover);
            if let Some(k) = picture_kind(&v.data) && (self.cover.is_none() || front) {
                self.cover = Some((k.into(), v.data.to_vec()));
            }
        }
    }

    /// WAV and AIFF files often have their lists after the sound, where the library does not look.
    pub fn collect_chunks(&mut self, f: &mut File, marks: &mut Vec<Place>) -> std::io::Result<()> {
        let len = f.metadata()?.len();
        let mut h = [0u8; 12];
        f.seek(SeekFrom::Start(0))?;
        f.read_exact(&mut h)?;
        let wav = match (&h[..4], &h[8..]) { (b"RIFF", b"WAVE") => true, (b"FORM", b"AIFF" | b"AIFC") => false, _ => return Ok(()) };
        let number = |b: &[u8]| { let b = b[..4].try_into().unwrap(); (if wav { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }) as u64 };
        let mut at = 12;
        let mut rate = 0;
        // WAV: number, place and name of the markers; the names come in a list of their own.
        let (mut cues, mut called) = (vec![], vec![]);
        while at + 8 <= len {
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut h[..8])?;
            let size = number(&h[4..]);
            let id = h[..4].to_ascii_lowercase();
            if wav && id == *b"fmt " {
                f.read_exact(&mut h[..8])?;
                rate = number(&h[4..]);
            }
            if wav && id == *b"cue " && rate > 0 && size < 1 << 20 && at + 8 + size <= len {
                let mut b = vec![0; size as usize];
                f.read_exact(&mut b)?;
                cues.extend(b.get(4..).unwrap_or(&[]).chunks_exact(24).map(|c| (number(c), number(&c[20..]) as f64 / rate as f64)));
            }
            if (id == *b"id3 " || id == *b"list") && size < 32 << 20 && at + 8 + size <= len {
                let mut b = vec![0; size as usize];
                f.read_exact(&mut b)?;
                if id == *b"id3 " && b.starts_with(b"ID3") {
                    if !wav { id3_marks(&b, marks) }
                    let s = MediaSourceStream::new(Box::new(std::io::Cursor::new(b)), Default::default());
                    if let Ok(m) = Id3v2Reader::try_new(s, Default::default()).and_then(|mut r| r.read_all()) {
                        self.take(&m.revision);
                    }
                } else if wav && b.starts_with(b"adtl") {
                    let mut k = 4;
                    while k + 12 <= b.len() {
                        let n = number(&b[k + 4..]) as usize;
                        let Some(v) = b.get(k + 8..k + 8 + n) else { break };
                        if &b[k..k + 4] == b"labl" && n > 4 {
                            let w = v[4..].split(|c| *c == 0).next().unwrap_or(&[]);
                            called.push((number(v), String::from_utf8(w.to_vec()).unwrap_or_else(|_| w.iter().map(|c| *c as char).collect())));
                        }
                        k += 8 + n.next_multiple_of(2);
                    }
                } else if wav && b.starts_with(b"INFO") {
                    let mut k = 4;
                    while k + 8 <= b.len() {
                        let n = number(&b[k + 4..]) as usize;
                        let Some(v) = b.get(k + 8..k + 8 + n) else { break };
                        let v = v.split(|c| *c == 0).next().unwrap_or(&[]);
                        // Old programs wrote one byte for each letter.
                        let v = String::from_utf8(v.to_vec()).unwrap_or_else(|_| v.iter().map(|c| *c as char).collect());
                        let to = match &b[k..k + 4] { b"INAM" => &mut self.title, b"IART" => &mut self.artist, b"IPRD" => &mut self.album, b"ICRD" => &mut self.year, b"ITRK" | b"IPRT" => &mut self.track, b"IGNR" => &mut self.genre, b"ICMT" => &mut self.comment, _ => &mut String::new() };
                        if to.is_empty() {
                            *to = v.trim().into();
                        }
                        k += 8 + n.next_multiple_of(2);
                    }
                }
            }
            at += 8 + size + size % 2;
        }
        marks.extend(cues.into_iter().map(|(id, t)| (t, called.iter().find(|c| c.0 == id).map_or(String::new(), |c| own_name(&c.1)))));
        Ok(())
    }

    /// The list MP3, WAV and AIFF files carry (ID3 version 2.3: the one every player reads).
    pub fn id3(&self, marks: &[Place]) -> Vec<u8> {
        let mut b = vec![];
        let wide = |s: &str| -> Vec<u8> { [0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect() };
        let mut put = |id: &[u8; 4], body: Vec<u8>| {
            b.extend(id);
            b.extend(big(body.len()));
            b.extend([0, 0]);
            b.extend(body);
        };
        let year: String = self.year.chars().take(4).collect();
        for (id, v) in [(b"TIT2", &self.title), (b"TPE1", &self.artist), (b"TALB", &self.album), (b"TPE2", &self.album_artist), (b"TCOM", &self.composer), (b"TYER", &year), (b"TRCK", &self.track), (b"TCON", &self.genre)] {
            if !v.is_empty() {
                put(id, [vec![1], wide(v)].concat());
            }
        }
        if !self.comment.is_empty() {
            put(b"COMM", [b"\x01eng".to_vec(), wide(""), vec![0, 0], wide(&self.comment)].concat());
        }
        for (i, (t, name)) in marks.iter().enumerate() {
            let name = [vec![1], wide(&label(i, name))].concat();
            let ms = |t: f64| big((t * 1000.0).round() as usize);
            let end = marks.get(i + 1).map_or(t + 1.0, |m| m.0);
            put(b"CHAP", [format!("m{i}\0").as_bytes(), &ms(*t), &ms(end), &[0xFF; 8], b"TIT2", &big(name.len()), &[0, 0], &name].concat());
        }
        if let Some((kind, data)) = &self.cover {
            put(b"APIC", [&[0][..], kind.as_bytes(), &[0, 3, 0], data].concat());
        }
        if b.is_empty() {
            return b;
        }
        // The length has only 7 bits in each byte.
        let n = b.len();
        [b"ID3\x03\0\0".to_vec(), [21, 14, 7, 0].map(|s| (n >> s & 0x7F) as u8).to_vec(), b].concat()
    }

    /// The short list of a WAV file, which older programs know.
    pub fn info(&self) -> Vec<u8> {
        let mut b = b"INFO".to_vec();
        for (id, v) in [(b"INAM", &self.title), (b"IART", &self.artist), (b"IPRD", &self.album), (b"ICRD", &self.year), (b"ITRK", &self.track), (b"IGNR", &self.genre), (b"ICMT", &self.comment)] {
            if !v.is_empty() {
                b.extend(id);
                b.extend(little(v.len() + 1));
                b.extend(v.as_bytes());
                b.push(0);
                if v.len() % 2 == 0 { b.push(0) }
            }
        }
        if b.len() == 4 { vec![] } else { b }
    }

    /// Names and values as in FLAC, OGG and OPUS files, without the picture.
    pub fn names(&self, marks: &[Place]) -> Vec<(String, String)> {
        [("TITLE", &self.title), ("ARTIST", &self.artist), ("ALBUM", &self.album), ("ALBUMARTIST", &self.album_artist), ("COMPOSER", &self.composer), ("DATE", &self.year), ("TRACKNUMBER", &self.track), ("GENRE", &self.genre), ("COMMENT", &self.comment)]
            .into_iter().filter(|v| !v.1.is_empty()).map(|(k, v)| (k.to_string(), v.clone()))
            .chain(marks.iter().enumerate().flat_map(|(i, (t, name))| {
                let (k, ms) = (format!("CHAPTER{:03}", i + 1), (t * 1000.0).round() as u64);
                [(k.clone(), format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)), (k + "NAME", label(i, name))]
            })).collect()
    }

    /// The picture as FLAC files hold it.
    fn picture(&self) -> Option<Vec<u8>> {
        let (kind, data) = self.cover.as_ref()?;
        let mut b = big(3).to_vec();
        b.extend(big(kind.len()));
        b.extend(kind.as_bytes());
        // No description; size and colours 0: "look into the picture".
        b.extend([0; 20]);
        b.extend(big(data.len()));
        b.extend(data);
        Some(b)
    }
    /// The same as letters, for OGG and OPUS.
    pub fn picture_letters(&self) -> Option<String> {
        const L: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        Some(self.picture()?.chunks(3).flat_map(|c| {
            let v = (c[0] as usize) << 16 | (*c.get(1).unwrap_or(&0) as usize) << 8 | *c.get(2).unwrap_or(&0) as usize;
            [18, 12, 6, 0].into_iter().enumerate().map(move |(i, s)| if i <= c.len() { L[v >> s & 63] as char } else { '=' })
        }).collect())
    }

    /// The blocks that follow the first one of a FLAC file; the last one is marked as the last.
    pub fn flac(&self, marks: &[Place]) -> Vec<u8> {
        let maker = crate::NAME.as_bytes();
        let names = self.names(marks);
        let mut list = vec![];
        if !names.is_empty() {
            let mut b = [&little(maker.len())[..], maker, &little(names.len())].concat();
            for (k, v) in names {
                b.extend(little(k.len() + 1 + v.len()));
                b.extend(format!("{k}={v}").into_bytes());
            }
            list.push((4u8, b));
        }
        // A block holds 16 MB at most.
        list.extend(self.picture().map(|p| (6, p)));
        list.retain(|l| l.1.len() < 1 << 24);
        let n = list.len();
        list.into_iter().enumerate().flat_map(|(i, (kind, b))| [&[kind | if i + 1 == n { 0x80 } else { 0 }][..], &big(b.len())[1..], &b].concat()).collect()
    }

    /// The list of an M4A file.
    fn m4a(&self, marks: &[Place], more: &[u8]) -> Vec<u8> {
        let item = |id: &[u8], kind: usize, body: &[u8]| cell(id, &cell(b"data", &[&big(kind)[..], &[0; 4], body].concat()));
        let mut l = vec![];
        for (id, v) in [(b"\xA9nam", &self.title), (b"\xA9ART", &self.artist), (b"\xA9alb", &self.album), (b"aART", &self.album_artist), (b"\xA9wrt", &self.composer), (b"\xA9day", &self.year), (b"\xA9gen", &self.genre), (b"\xA9cmt", &self.comment)] {
            if !v.is_empty() {
                l.extend(item(id, 1, v.as_bytes()));
            }
        }
        if let Ok(n) = self.track.split('/').next().unwrap_or("").trim().parse::<u16>() {
            l.extend(item(b"trkn", 0, &[&[0, 0][..], &n.to_be_bytes(), &[0; 4]].concat()));
        }
        if let Some((kind, data)) = &self.cover {
            l.extend(item(b"covr", if kind == "image/png" { 14 } else { 13 }, data));
        }
        l.extend(more);
        let handler = cell(b"hdlr", &[&[0; 8][..], b"mdirappl", &[0; 9]].concat());
        // Places: at most 255, in ten-millionths of a second.
        let n = marks.len().min(255);
        let mut c = vec![1, 0, 0, 0, 0, 0, 0, 0, n as u8];
        for (i, (t, name)) in marks[..n].iter().enumerate() {
            let mut name = label(i, name);
            // One byte tells the length.
            while name.len() > 255 { name.pop(); }
            c.extend(((t * 1e7).round() as u64).to_be_bytes());
            c.push(name.len() as u8);
            c.extend(name.as_bytes());
        }
        let places = if n > 0 { cell(b"chpl", &c) } else { vec![] };
        cell(b"udta", &[places, cell(b"meta", &[&[0; 4][..], &handler, &cell(b"ilst", &l)].concat())].concat())
    }

    /// Puts the list into a finished M4A file: the index is written anew at the end, and the old one becomes empty space.
    /// So no sound moves, and no address in the file changes.
    pub fn into_m4a(&self, f: &mut File, marks: &[Place]) -> std::io::Result<()> {
        if self.is_empty() && marks.is_empty() {
            return Ok(());
        }
        let len = f.metadata()?.len();
        let mut at = 0;
        while at + 8 <= len {
            let mut h = [0u8; 16];
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut h[..8])?;
            let mut size = u32::from_be_bytes(h[..4].try_into().unwrap()) as u64;
            if size == 1 {
                f.read_exact(&mut h[8..])?;
                size = u64::from_be_bytes(h[8..].try_into().unwrap());
            } else if size == 0 {
                size = len - at;
            }
            if size < 8 || at + size > len {
                break;
            }
            if &h[4..8] == b"moov" {
                let mut old = vec![0; size as usize];
                f.seek(SeekFrom::Start(at))?;
                f.read_exact(&mut old)?;
                // One list only: what the maker noted about the length moves over into ours.
                let own = crate::old::find(&old[8..], &[b"udta", b"meta"]).and_then(|m| crate::old::find(m.get(4..)?, &[b"ilst"])).map(|l| crate::old::boxes(l).filter(|b| b.0 == b"----").map(|b| cell(b"----", b.1)).collect::<Vec<_>>().concat()).unwrap_or_default();
                let rest: Vec<u8> = crate::old::boxes(&old[8..]).filter(|b| b.0 != b"udta").flat_map(|b| cell(b.0, b.1)).collect();
                old.truncate(8);
                old.extend(rest);
                old.extend(self.m4a(marks, &own));
                let n = big(old.len());
                old[..4].copy_from_slice(&n);
                f.seek(SeekFrom::End(0))?;
                f.write_all(&old)?;
                f.seek(SeekFrom::Start(at + 4))?;
                return f.write_all(b"free");
            }
            at += size;
        }
        Err(std::io::Error::other("the index of the file was not found"))
    }
}

fn cell(id: &[u8], body: &[u8]) -> Vec<u8> {
    [&big(body.len() + 8)[..], id, body].concat()
}

/// CHAPTER001=00:01:02.500
fn chapter(line: &str) -> Option<f64> {
    let (n, v) = line.split_once('=')?;
    let n = n.to_uppercase();
    let n = n.strip_prefix("CHAPTER")?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.trim().split(':').try_fold(0.0, |s, p| p.parse::<f64>().ok().filter(|p| *p >= 0.0).map(|p| s * 60.0 + p))
}

/// The places an ID3 list names.
fn id3_marks(b: &[u8], marks: &mut Vec<Place>) {
    let packed = |b: &[u8]| b.iter().fold(0usize, |n, v| n << 7 | (*v & 0x7F) as usize);
    let plain = |b: &[u8]| b.iter().fold(0usize, |n, v| n << 8 | *v as usize);
    // Only the simple form: no scrambling, no extra head.
    if b.len() < 10 || !b.starts_with(b"ID3") || !(3..=4).contains(&b[3]) || b[5] & 0xC0 != 0 {
        return;
    }
    let end = (10 + packed(&b[6..10])).min(b.len());
    let mut at = 10;
    while at + 10 <= end && b[at] != 0 {
        let n = if b[3] == 4 { packed(&b[at + 4..at + 8]) } else { plain(&b[at + 4..at + 8]) };
        let Some(body) = b.get(at + 10..at + 10 + n) else { return };
        if &b[at..at + 4] == b"CHAP" && let Some(z) = body.iter().position(|v| *v == 0) && let Some(t) = body.get(z + 1..z + 5) {
            // Inside it, after four numbers, its own title.
            let name = body.get(z + 17..).filter(|f| f.starts_with(b"TIT2")).and_then(|f| {
                let n = if b[3] == 4 { packed(&f.get(4..8)?[..]) } else { plain(&f.get(4..8)?[..]) };
                let v = f.get(10..10usize.checked_add(n)?)?;
                let (kind, v) = v.split_first()?;
                Some(match kind {
                    1 | 2 => {
                        let small = *kind == 1 && !v.starts_with(&[0xFE, 0xFF]);
                        let v = v.strip_prefix(&[0xFF, 0xFE]).or(v.strip_prefix(&[0xFE, 0xFF])).unwrap_or(v);
                        String::from_utf16_lossy(&v.as_chunks::<2>().0.iter().map(|c| if small { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) }).collect::<Vec<_>>())
                    }
                    3 => String::from_utf8_lossy(v).into_owned(),
                    _ => v.iter().map(|c| *c as char).collect(),
                })
            });
            marks.push((plain(t) as f64 / 1000.0, own_name(&name.unwrap_or_default())));
        }
        at += 10 + n;
    }
}

/// The chapters the library has found.
pub fn chapters(g: &symphonia::core::meta::ChapterGroup, marks: &mut Vec<Place>) {
    use symphonia::core::meta::ChapterGroupItem as Item;
    for i in &g.items {
        match i {
            Item::Group(g) => chapters(g, marks),
            Item::Chapter(c) => marks.push((c.start_time.as_secs_f64(), c.tags.iter().find_map(|t| if let Some(StandardTag::ChapterTitle(v)) = &t.std { Some(own_name(v)) } else { None }).unwrap_or_default())),
        }
    }
}

/// Markers which the library passes over: MP3, FLAC and M4A.
pub fn more_marks(f: &mut File, marks: &mut Vec<Place>) -> std::io::Result<()> {
    let len = f.metadata()?.len();
    let mut h = [0u8; 10];
    f.seek(SeekFrom::Start(0))?;
    f.read_exact(&mut h)?;
    if h.starts_with(b"ID3") {
        let n = h[6..].iter().fold(0u64, |n, v| n << 7 | (*v & 0x7F) as u64);
        let mut b = h.to_vec();
        f.take(n).read_to_end(&mut b)?;
        id3_marks(&b, marks);
    } else if h.starts_with(b"fLaC") {
        let mut at = 4;
        loop {
            let mut h = [0u8; 4];
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut h)?;
            let n = u32::from_be_bytes([0, h[1], h[2], h[3]]) as u64;
            if h[0] & 127 == 4 {
                let mut b = vec![];
                f.take(n).read_to_end(&mut b)?;
                let size = |k: usize| b.get(k..k + 4).map(|v| u32::from_le_bytes(v.try_into().unwrap()) as usize);
                let mut k = size(0).unwrap_or(0) + 8;
                while let Some(line) = size(k).and_then(|n| b.get(k + 4..k + 4 + n)) {
                    let line = String::from_utf8_lossy(line);
                    marks.extend(chapter(&line).map(|t| (t, String::new())));
                    // Its name follows right after it.
                    if let (Some((k, v)), Some(m)) = (line.split_once('='), marks.last_mut()) && k.to_uppercase().strip_prefix("CHAPTER").is_some_and(|k| k.strip_suffix("NAME").is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))) {
                        m.1 = own_name(v);
                    }
                    k += 4 + size(k).unwrap_or(0);
                }
            }
            if h[0] > 127 {
                break;
            }
            at += 4 + n;
        }
    } else if &h[4..8] == b"ftyp" {
        // moov / udta / chpl: down into the first two, past everything else.
        let (mut at, end) = (0, len);
        while at + 8 <= end {
            f.seek(SeekFrom::Start(at))?;
            let mut h = [0u8; 16];
            f.read_exact(&mut h[..8])?;
            let (mut size, mut head) = (u32::from_be_bytes(h[..4].try_into().unwrap()) as u64, 8);
            if size == 1 {
                f.read_exact(&mut h[8..])?;
                (size, head) = (u64::from_be_bytes(h[8..].try_into().unwrap()), 16);
            } else if size == 0 {
                size = end - at;
            }
            if size < head || size > end - at {
                break;
            }
            match &h[4..8] {
                // Go in, and on after it: there can be more than one "udta".
                b"moov" | b"udta" => at += head,
                b"chpl" if size < 1 << 20 => {
                    let mut b = vec![0; (size - head) as usize];
                    f.read_exact(&mut b)?;
                    let mut k = 9;
                    while let (Some(t), Some(n)) = (b.get(k..k + 8), b.get(k + 8)) {
                        let name = b.get(k + 9..k + 9 + *n as usize).map(|v| own_name(&String::from_utf8_lossy(v)));
                        marks.push((u64::from_be_bytes(t.try_into().unwrap()) as f64 / 1e7, name.unwrap_or_default()));
                        k += 9 + *n as usize;
                    }
                    break;
                }
                _ => at += size,
            }
        }
    }
    Ok(())
}

/// The markers of a WAV file.
pub fn cue(marks: &[Mark]) -> Vec<u8> {
    if marks.is_empty() {
        return vec![];
    }
    let mut b = little(marks.len()).to_vec();
    for (i, m) in marks.iter().enumerate() {
        b.extend([&little(i + 1)[..], &little(m.at), b"data", &[0; 8], &little(m.at)].concat());
    }
    b
}

/// Their names, for those that have one.
pub fn cue_names(marks: &[Mark]) -> Vec<u8> {
    let l: Vec<u8> = marks.iter().enumerate().filter(|m| !m.1.name.is_empty()).flat_map(|(i, m)| {
        let mut b = [b"labl", &little(m.name.len() + 5)[..], &little(i + 1), m.name.as_bytes(), &[0]].concat();
        b.resize(b.len().next_multiple_of(2), 0);
        b
    }).collect();
    if l.is_empty() { l } else { [&b"adtl"[..], &l].concat() }
}

#[cfg(test)]
mod media_tests {
    use super::*;
    #[test]
    fn windows_media_and_au() {
        let w = |s: &str| s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let object = |id: [u8; 16], body: Vec<u8>| [&id[..], &(body.len() as u64 + 24).to_le_bytes(), &body].concat();
        let short = |n: usize| (n as u16).to_le_bytes();
        let png = [b"\x89PNG\r\n\x1a\n".to_vec(), vec![9; 500]].concat();
        let picture = [&[3u8][..], &(png.len() as u32).to_le_bytes(), &w("image/png"), &w("Front"), &png].concat();
        let (title, artist) = (w("Evening"), w("Neighbours"));
        let plain = [&short(title.len())[..], &short(artist.len()), &[0; 6], &title, &artist].concat();
        let entry = |n: &str, kind: usize, v: &[u8]| [&short(w(n).len())[..], &w(n), &short(kind), &short(v.len()), v].concat();
        let more = [&short(3)[..], &entry("WM/Year", 0, &w("1987")), &entry("Title", 0, &w("not this one")), &entry("WM/TrackNumber", 3, &7u32.to_le_bytes())].concat();
        let name = w("WM/Picture");
        let large = [&short(1)[..], &[0; 4], &short(name.len()), &short(1), &(picture.len() as u32).to_le_bytes(), &name, &picture].concat();
        let library = object([0x94, 0x1C, 0x23, 0x44, 0x98, 0x94, 0xD1, 0x49, 0xA1, 0x41, 0x1D, 0x13, 0x4E, 0x45, 0x70, 0x54], large);
        let all = [object([0x33, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0, 0xAA, 0, 0x62, 0xCE, 0x6C], plain),
            object([0x40, 0xA4, 0xD0, 0xD2, 0x07, 0xE3, 0xD2, 0x11, 0x97, 0xF0, 0, 0xA0, 0xC9, 0x5E, 0xA8, 0x50], more),
            object([0xB5, 0x03, 0xBF, 0x5F, 0x2E, 0xA9, 0xCF, 0x11, 0x8E, 0xE3, 0, 0xC0, 0x0C, 0x20, 0x53, 0x65], [vec![0; 22], library].concat())].concat();
        let b = [&[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0, 0xAA, 0, 0x62, 0xCE, 0x6C][..], &(all.len() as u64 + 30).to_le_bytes(), &[0; 6], &all].concat();
        let t = Tags::asf(&b);
        assert_eq!((&*t.title, &*t.artist, &*t.year, &*t.track), ("Evening", "Neighbours", "1987", "7"));
        assert!(t.cover == Some(("image/png".into(), png)));
        // Cut off or damaged anywhere: fewer words, but no crash.
        for i in 0..b.len() {
            Tags::asf(&b[..i]);
            let mut d = b.clone();
            d[i] ^= 0xFF;
            Tags::asf(&d);
        }
        assert_eq!(Tags::au(b"title=One\nartist=Two\n\0\0").artist, "Two");
        assert_eq!(Tags::au(b"made in 1991\0").comment, "made in 1991");
        assert!(Tags::au(&[0; 8]).is_empty());
    }
}
