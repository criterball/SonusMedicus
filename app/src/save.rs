//! Saving: every kind of file with its options.

use crate::files::{plain, Progress};
use crate::sound::Sound;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Format { Mp3, Wav, Flac, M4a, Ogg, Opus, Aiff }

/// Everything that can be chosen when saving. Remembered for the next time.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Options {
    pub format: Format,
    /// 0: as it is.
    pub rate: u32,
    /// 0: as it is.
    pub channels: usize,
    /// Fine noise that hides the steps of 8 and 16 bits.
    pub dither: bool,
    /// 32: float.
    pub wav_bits: u32,
    pub flac_bits: u32,
    /// 0: quick, 1: small.
    pub flac_effort: u32,
    pub aiff_bits: u32,
    pub mp3_variable: bool,
    pub mp3_rate: u32,
    /// 0 is the best, 9 the smallest.
    pub mp3_quality: u32,
    pub mp3_joint: bool,
    pub m4a_rate: u32,
    /// -1 to 10.
    pub ogg_quality: f32,
    pub opus_rate: u32,
    /// 0 music, 1 speech, 2 shortest delay.
    pub opus_for: u32,
    /// 0 variable, 1 nearly even, 2 even.
    pub opus_way: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options { format: Format::Mp3, rate: 0, channels: 0, dither: true, wav_bits: 24, flac_bits: 24, flac_effort: 1, aiff_bits: 24, mp3_variable: false, mp3_rate: 256, mp3_quality: 2, mp3_joint: true, m4a_rate: 192, ogg_quality: 6.0, opus_rate: 128, opus_for: 0, opus_way: 0 }
    }
}

pub const MP3_RATES: [u32; 16] = [320, 256, 224, 192, 160, 128, 112, 96, 80, 64, 48, 40, 32, 24, 16, 8];
pub const M4A_RATES: [u32; 4] = [192, 160, 128, 96];
pub const OPUS_RATES: [u32; 13] = [510, 320, 256, 192, 160, 128, 96, 80, 64, 48, 32, 24, 12];
pub const RATES: [u32; 10] = [8000, 11025, 16000, 22050, 32000, 44100, 48000, 88200, 96000, 192000];

impl Options {
    /// The rates this kind of file can have; empty: all.
    fn allowed(&self) -> &'static [u32] {
        match self.format {
            Format::Mp3 => &[8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000],
            Format::M4a => &[44100, 48000],
            Format::Opus => &[8000, 12000, 16000, 24000, 48000],
            _ => &[],
        }
    }
    pub fn can(&self, rate: u32) -> bool {
        self.allowed().is_empty() || self.allowed().contains(&rate)
    }
    /// The rate the file will have.
    pub fn final_rate(&self, now: u32) -> u32 {
        let want = if self.rate > 0 { self.rate } else { now };
        if self.can(want) {
            return want;
        }
        // Twice or four times a possible rate goes there; everything else to the next one above.
        let a = self.allowed();
        a.iter().rev().find(|r| want > a[a.len() - 1] && want % **r == 0).or(a.iter().find(|r| **r >= want)).copied().unwrap_or(a[a.len() - 1])
    }
    pub fn final_channels(&self, now: usize) -> usize {
        let n = if self.channels > 0 { self.channels } else { now };
        if matches!(self.format, Format::Mp3 | Format::M4a | Format::Opus) { n.min(2) } else { n }
    }
    /// About how many bytes the file will have.
    pub fn size(&self, s: &Sound) -> u64 {
        let (secs, n) = (s.seconds(s.len()), self.final_channels(s.ch.len()) as f64);
        let plain = |bits: u32| self.final_rate(s.rate) as f64 * n * bits as f64;
        let share = if n < 2.0 { 0.55 } else { 1.0 };
        let bits = match self.format {
            Format::Wav => plain(self.wav_bits),
            Format::Aiff => plain(self.aiff_bits),
            Format::Flac => plain(self.flac_bits) * 0.6,
            Format::Mp3 if self.mp3_variable => [245.0, 225.0, 190.0, 175.0, 165.0, 130.0, 115.0, 100.0, 85.0, 65.0][self.mp3_quality.min(9) as usize] * 1000.0 * share,
            Format::Mp3 => self.mp3_rate as f64 * 1000.0,
            Format::M4a => self.m4a_rate as f64 * 1000.0,
            Format::Ogg => [45.0, 64.0, 80.0, 96.0, 112.0, 128.0, 160.0, 192.0, 224.0, 256.0, 320.0, 500.0][(self.ogg_quality.round() + 1.0).clamp(0.0, 11.0) as usize] * 1000.0 * share,
            Format::Opus => self.opus_rate as f64 * 1000.0,
        };
        (secs * bits / 8.0) as u64
    }
}

/// Whole numbers of 8, 16 or 24 bits.
#[derive(Clone, Copy)]
struct Grain { full: f64, dither: bool }

impl Grain {
    fn new(s: &Sound, bits: u32, dither: bool) -> Grain {
        let full = (1u64 << (bits - 1)) as f64;
        // A sound that already fits (an unchanged 16-bit file) is never touched.
        let dither = dither && bits < 24 && s.ch.iter().any(|c| c.data.iter().any(|v| (*v as f64 * full).fract() != 0.0));
        Grain { full, dither }
    }
    fn at(&self, s: &Sound, c: usize, i: usize) -> i32 {
        let mut v = s.ch[c].data[i] as f64 * self.full;
        if self.dither {
            // The same noise for the same place, whoever asks.
            let mut x = (i as u64 * 8 + c as u64).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^= x >> 31;
            v += ((x >> 32) as f64 - (x & 0xFFFF_FFFF) as f64) / 4_294_967_296.0;
        }
        v.round().clamp(-self.full, self.full - 1.0) as i32
    }
}

/// The rate as the 80-bit number AIFF wants.
fn extended(rate: u32) -> [u8; 10] {
    let shift = rate.leading_zeros();
    let mut b = [0; 10];
    b[..2].copy_from_slice(&((16383 + 31 - shift) as u16).to_be_bytes());
    b[2..6].copy_from_slice(&(rate << shift).to_be_bytes());
    b
}

/// A writer that can be stopped, and tells how far it is by the size expected.
struct Stoppable<'a, W> { w: &'a mut W, p: &'a Progress, done: u64, all: u64 }
impl<W: Write> Write for Stoppable<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self.p.cancel.load(Relaxed) {
            return Err(std::io::Error::other("stopped"));
        }
        let n = self.w.write(b)?;
        self.done += n as u64;
        self.p.done.store((self.done * 1000 / self.all.max(1)).min(999) as u32, Relaxed);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.w.flush()
    }
}

pub fn write(s: &Sound, o: &Options, w: &mut (impl Write + Seek), p: &Progress) -> Result<(), String> {
    let (n, len) = (s.ch.len(), s.len());
    let marks = s.places();
    let step = |at: usize| {
        p.done.store((at as u64 * 1000 / len.max(1) as u64) as u32, Relaxed);
        if p.cancel.load(Relaxed) { Err(String::new()) } else { Ok(()) }
    };
    match o.format {
        Format::Wav | Format::Aiff => {
            let wav = o.format == Format::Wav;
            let bits = if wav { o.wav_bits } else { o.aiff_bits };
            let bytes = bits / 8;
            let size = (len * n) as u64 * bytes as u64;
            if size > u32::MAX as u64 - 100 {
                return Err("This sound is too long for this kind of file (4 GB at most). FLAC can hold it.".into());
            }
            let size = size as u32;
            let float = bits == 32;
            let mut head = vec![];
            if wav {
                let extra = if float { 14 } else { 0 };
                head.extend(b"RIFF");
                head.extend((36 + extra + size + size % 2).to_le_bytes());
                head.extend(b"WAVEfmt ");
                head.extend((if float { 18u32 } else { 16 }).to_le_bytes());
                head.extend((if float { 3u16 } else { 1 }).to_le_bytes());
                head.extend((n as u16).to_le_bytes());
                head.extend(s.rate.to_le_bytes());
                head.extend((s.rate * n as u32 * bytes).to_le_bytes());
                head.extend((n as u16 * bytes as u16).to_le_bytes());
                head.extend((bits as u16).to_le_bytes());
                if float {
                    head.extend([0, 0]);
                    head.extend(b"fact\x04\0\0\0");
                    head.extend((len as u32).to_le_bytes());
                }
                head.extend(b"data");
                head.extend(size.to_le_bytes());
            } else {
                head.extend(b"FORM");
                head.extend((46 + size + size % 2).to_be_bytes());
                head.extend(b"AIFFCOMM");
                head.extend(18u32.to_be_bytes());
                head.extend((n as u16).to_be_bytes());
                head.extend((len as u32).to_be_bytes());
                head.extend((bits as u16).to_be_bytes());
                head.extend(extended(s.rate));
                head.extend(b"SSND");
                head.extend((size + 8).to_be_bytes());
                head.extend([0; 8]);
            }
            w.write_all(&head).map_err(plain)?;
            let g = Grain::new(s, bits.min(24), o.dither);
            let mut b = vec![];
            for from in (0..len).step_by(65536) {
                step(from)?;
                b.clear();
                for i in from..(from + 65536).min(len) {
                    for c in 0..n {
                        if float {
                            b.extend(s.ch[c].data[i].to_le_bytes());
                            continue;
                        }
                        let v = g.at(s, c, i);
                        match (wav, bytes) {
                            // The middle of 8 bits is 128 in a WAV file.
                            (true, 1) => b.push((v + 128) as u8),
                            (true, k) => b.extend(&v.to_le_bytes()[..k as usize]),
                            (false, k) => b.extend(&v.to_be_bytes()[4 - k as usize..]),
                        }
                    }
                }
                w.write_all(&b).map_err(plain)?;
            }
            if size % 2 == 1 {
                w.write_all(&[0]).map_err(plain)?;
            }
            let mut end = vec![];
            let more: &[(&[u8; 4], Vec<u8>)] = &if wav { vec![(b"cue ", crate::tags::cue(&s.marks)), (b"LIST", crate::tags::cue_names(&s.marks)), (b"LIST", s.tags.info()), (b"id3 ", s.tags.id3(&[]))] } else { vec![(b"ID3 ", s.tags.id3(&marks))] };
            for (id, b) in more.iter().filter(|m| !m.1.is_empty()) {
                let n = b.len() as u32;
                end.extend(*id);
                end.extend(if wav { n.to_le_bytes() } else { n.to_be_bytes() });
                end.extend(b);
                end.resize(end.len().next_multiple_of(2), 0);
            }
            if !end.is_empty() {
                w.write_all(&end).map_err(plain)?;
                let all = u32::try_from(w.stream_position().map_err(plain)? - 8).map_err(|_| "This sound is too long for this kind of file (4 GB at most). FLAC can hold it.")?;
                w.seek(SeekFrom::Start(4)).map_err(plain)?;
                w.write_all(&if wav { all.to_le_bytes() } else { all.to_be_bytes() }).map_err(plain)?;
                w.seek(SeekFrom::End(0)).map_err(plain)?;
            }
        }
        Format::Flac => {
            let g = Grain::new(s, o.flac_bits, o.dither);
            crate::flac::write(w, n, len, s.rate, o.flac_bits, o.flac_effort > 0, &s.tags.flac(&marks), |c, i| g.at(s, c, i), step)?;
        }
        Format::Mp3 => {
            use mp3lame_encoder::{Bitrate::*, Builder, DualPcm, FlushGap, Mode, MonoPcm, Quality, VbrMode};
            let e = |x: mp3lame_encoder::BuildError| format!("MP3 could not be set up: {x}");
            let mut b = Builder::new().ok_or("MP3 could not be set up.")?;
            b.set_num_channels(n as u8).map_err(e)?;
            b.set_sample_rate(s.rate).map_err(e)?;
            b.set_output_sample_rate(std::num::NonZeroU32::new(s.rate)).map_err(e)?;
            b.set_mode(if n == 1 { Mode::Mono } else if o.mp3_joint { Mode::JointStereo } else { Mode::Stereo }).map_err(e)?;
            if o.mp3_variable {
                use Quality::*;
                b.set_vbr_mode(VbrMode::Mtrh).map_err(e)?;
                b.set_vbr_quality([Best, SecondBest, NearBest, VeryNice, Nice, Good, Decent, Ok, SecondWorst, Worst][o.mp3_quality.min(9) as usize]).map_err(e)?;
            } else {
                let all = [Kbps320, Kbps256, Kbps224, Kbps192, Kbps160, Kbps128, Kbps112, Kbps96, Kbps80, Kbps64, Kbps48, Kbps40, Kbps32, Kbps24, Kbps16, Kbps8];
                // Low sample rates know only small sizes, high ones no tiny sizes.
                let (low, high) = if s.rate < 16000 { (8, 64) } else if s.rate < 32000 { (8, 160) } else { (32, 320) };
                let k = o.mp3_rate.clamp(low, high);
                b.set_brate(all[MP3_RATES.iter().position(|r| *r <= k).unwrap_or(15)]).map_err(e)?;
            }
            b.set_quality(Quality::NearBest).map_err(e)?;
            b.set_to_write_vbr_tag(true).map_err(e)?;
            w.write_all(&s.tags.id3(&marks)).map_err(plain)?;
            let start = w.stream_position().map_err(plain)?;
            let mut lame = b.build().map_err(e)?;
            let mut out: Vec<u8> = vec![];
            for from in (0..len).step_by(44100) {
                step(from)?;
                let r = from..(from + 44100).min(len);
                out.clear();
                out.reserve(mp3lame_encoder::max_required_buffer_size(r.len()));
                let l: Vec<f32> = s.ch[0].data[r.clone()].iter().map(|v| v.clamp(-1.0, 1.0)).collect();
                if n == 1 { lame.encode_to_vec(MonoPcm(&l[..]), &mut out) } else {
                    let right: Vec<f32> = s.ch[1].data[r].iter().map(|v| v.clamp(-1.0, 1.0)).collect();
                    lame.encode_to_vec(DualPcm { left: &l[..], right: &right[..] }, &mut out)
                }.map_err(|e| format!("MP3 could not be made: {e}"))?;
                w.write_all(&out).map_err(plain)?;
            }
            out.clear();
            out.reserve(7200);
            lame.flush_to_vec::<FlushGap>(&mut out).map_err(|e| format!("MP3 could not be made: {e}"))?;
            w.write_all(&out).map_err(plain)?;
            // The first piece tells players the exact length; it is known only now.
            out.clear();
            out.reserve(lame.lame_tag_size().max(2880));
            if lame.lame_tag_encode_to_vec(&mut out).is_some() {
                let end = w.stream_position().map_err(plain)?;
                w.seek(SeekFrom::Start(start)).map_err(plain)?;
                w.write_all(&out).map_err(plain)?;
                w.seek(SeekFrom::Start(end)).map_err(plain)?;
            }
        }
        Format::Ogg => {
            use std::num::{NonZeroU32, NonZeroU8};
            use vorbis_enc::{BitrateManagementStrategy::QualityVbr, EncoderBuilder};
            let e = |x: vorbis_enc::Error| format!("OGG could not be made: {x}");
            let (rate, ch) = (NonZeroU32::new(s.rate).ok_or("no rate")?, NonZeroU8::new(n as u8).ok_or("no sound")?);
            let mut b = EncoderBuilder::new(rate, ch, w).bitrate_management_strategy(QualityVbr { target_quality: o.ogg_quality.clamp(-1.0, 10.0) / 10.0 });
            for (k, v) in s.tags.names(&marks) {
                b = b.comment_tag(k, v);
            }
            if let Some(v) = s.tags.picture_letters() {
                b = b.comment_tag("METADATA_BLOCK_PICTURE", v);
            }
            let mut enc = b.build().map_err(e)?;
            for from in (0..len).step_by(16384) {
                step(from)?;
                let r = from..(from + 16384).min(len);
                enc.encode_audio_block(s.ch.iter().map(|c| &c.data[r.clone()]).collect::<Vec<_>>()).map_err(e)?;
            }
            enc.finish().map_err(e)?;
        }
        Format::Opus => {
            use opus_pure::{Application, OpusEncoder, OpusTags, RateControl};
            let e = |x: opus_pure::Error| if p.cancel.load(Relaxed) { String::new() } else { format!("OPUS could not be made: {x}") };
            let mut enc = OpusEncoder::new(s.rate as i32, n, [Application::Audio, Application::Voip, Application::RestrictedLowDelay][o.opus_for.min(2) as usize]).map_err(e)?;
            enc.bitrate_bps = o.opus_rate.clamp(6, 255 * n as u32) as i32 * 1000;
            enc.rate_control = [RateControl::Vbr, RateControl::ConstrainedVbr, RateControl::Cbr][o.opus_way.min(2) as usize];
            enc.complexity = 10;
            let all: Vec<f32> = (0..len).flat_map(|i| s.ch.iter().map(move |c| c.data[i])).collect();
            let w = Stoppable { w, p, done: 0, all: o.size(s) };
            let mut tags = OpusTags::new();
            for (k, v) in s.tags.names(&marks) {
                tags.push(&k, &v).map_err(e)?;
            }
            if let Some(v) = s.tags.picture_letters() {
                tags.push("METADATA_BLOCK_PICTURE", &v).map_err(e)?;
            }
            enc.encode_ogg_with_tags(&all, w, tags).map_err(e)?;
        }
        Format::M4a => unreachable!("written by the system"),
    }
    Ok(())
}

/// Writes a new file beside the target first, so that a failure never harms a file that is already there.
pub fn save(s: &Sound, o: &Options, path: &Path, p: &Progress) -> Result<(), String> {
    if s.len() == 0 {
        return Err("There is nothing to save: the sound is empty.".into());
    }
    let n = o.final_channels(s.ch.len());
    let mut fitted;
    let mut s = s;
    if n != s.ch.len() {
        fitted = s.in_channels(n);
        s = &fitted;
    }
    let rate = o.final_rate(s.rate);
    if rate != s.rate {
        p.done.store(2000, Relaxed);
        fitted = s.at_rate(rate);
        s = &fitted;
    }
    if p.cancel.load(Relaxed) {
        return Err(String::new());
    }
    beside(path, |part, file| if o.format == Format::M4a {
        drop(file);
        crate::system::save_m4a(s, o.m4a_rate, part, p).and_then(|()| File::options().read(true).write(true).open(part).and_then(|mut f| { s.tags.into_m4a(&mut f, &s.places())?; f.sync_all() }).map_err(plain))
    } else {
        through(file, |w| write(s, o, w, p))
    })
}

/// A file of any kind, as careful as `save`.
pub fn put(path: &Path, f: impl FnOnce(&mut BufWriter<File>) -> Result<(), String>) -> Result<(), String> {
    beside(path, |_, file| through(file, f))
}

fn through(file: File, f: impl FnOnce(&mut BufWriter<File>) -> Result<(), String>) -> Result<(), String> {
    let mut w = BufWriter::new(file);
    f(&mut w)?;
    w.into_inner().map_err(|e| plain(e.into_error()))?.sync_all().map_err(plain)
}

fn beside(path: &Path, f: impl FnOnce(&Path, File) -> Result<(), String>) -> Result<(), String> {
    let mut name = path.file_name().ok_or("No file name.")?.to_os_string();
    name.push(".part");
    let part = path.with_file_name(name);
    // Never touches a file of this name that is already there.
    let file = File::options().write(true).create_new(true).open(&part).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("A left-over file is in the way: {}. Move it away, or choose another name.", part.display()),
        _ => plain(e),
    })?;
    let r = f(&part, file).and_then(|()| std::fs::rename(&part, path).map_err(plain));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}
