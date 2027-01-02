//! Dolby Digital (AC3) and Dolby Digital Plus (E-AC3): the sound of DVDs and many films, as a file of its own or inside a film.

use crate::files::Progress;
use crate::old::Opened;
use crate::sound::Sound;
use oxideav_ac3::{container::parse_sync_frame, decoder, DrcMode, DrcSettings};
use oxideav_core::{CodecId, CodecParameters, Decoder, Error, Frame, Packet, TimeBase};
use std::sync::atomic::Ordering::Relaxed;

pub struct Ac3 { d: Box<dyn Decoder>, pub rate: u32, pub damaged: usize }

impl Ac3 {
    /// By the first bytes of the sound.
    pub fn new(b: &[u8]) -> Option<Ac3> {
        let f = parse_sync_frame(b)?;
        // As it was made: without the quieter loud places meant for small loudspeakers.
        let drc = DrcSettings::default().with_mode(DrcMode::Custom { cut: 0.0, boost: 0.0 });
        let kind = CodecParameters::audio(CodecId::new(if f.eac3 { "eac3" } else { "ac3" }));
        Some(Ac3 { d: decoder::make_decoder_with_drc(&kind, drc).ok()?, rate: f.sample_rate, damaged: 0 })
    }
    pub fn give(&mut self, b: &[u8], ch: &mut Vec<Vec<f32>>) {
        let sent = self.d.send_packet(&Packet::new(0, TimeBase::new(1, self.rate as i64), b.to_vec()));
        self.damaged += sent.is_err() as usize;
        self.take(ch);
    }
    /// What was still held back.
    pub fn end(&mut self, ch: &mut Vec<Vec<f32>>) {
        let _ = self.d.flush();
        self.take(ch);
    }
    fn take(&mut self, ch: &mut Vec<Vec<f32>>) {
        // Every round brings sound or uses up a damaged piece; the limit is only there so that it ends for certain.
        for _ in 0..10_000 {
            match self.d.receive_frame() {
                Ok(Frame::Audio(a)) => {
                    let Some(data) = a.data.first() else { continue };
                    let n = data.len() / 2 / a.samples.max(1) as usize;
                    if ch.is_empty() {
                        *ch = vec![vec![]; n];
                    }
                    if n == 0 || n != ch.len() {
                        self.damaged += 1;
                        continue;
                    }
                    for f in data.chunks_exact(n * 2) {
                        ch.iter_mut().zip(f.as_chunks::<2>().0).for_each(|(c, v)| c.push(i16::from_le_bytes(*v) as f32 / 32768.0));
                    }
                }
                Ok(_) => {}
                Err(Error::NeedMore | Error::Eof) => return,
                Err(_) => self.damaged += 1,
            }
        }
    }
}

pub fn is(head: &[u8]) -> bool {
    head.starts_with(&[0x0B, 0x77]) && parse_sync_frame(head).is_some()
}

/// A file with nothing but this sound.
pub fn open(b: &[u8], p: &Progress) -> Opened {
    let mut d = Ac3::new(b).ok_or("This AC3 file cannot be read; it may be damaged.")?;
    let mut ch = vec![];
    for (i, part) in b.chunks(1 << 16).enumerate() {
        if p.cancel.load(Relaxed) {
            return Err(String::new());
        }
        p.done.store(((i << 16) as f64 / b.len() as f64 * 999.0) as u32, Relaxed);
        d.give(part, &mut ch);
    }
    d.end(&mut ch);
    if ch.first().is_none_or(Vec::is_empty) {
        return Err("No sound could be read from this file. It may be damaged.".into());
    }
    Ok((Sound::new(d.rate, ch), (d.damaged > 0).then(|| format!("{} damaged pieces were left out.", d.damaged))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_tone_comes_back_and_damage_does_no_harm() {
        let mut want = CodecParameters::audio(CodecId::new("ac3"));
        (want.sample_rate, want.channels, want.bit_rate) = (Some(48000), Some(2), Some(192_000));
        want.sample_format = Some(oxideav_core::SampleFormat::S16);
        let mut e = oxideav_ac3::encoder::make_encoder(&want).unwrap();
        let tone = |i: usize, c: usize| (i as f32 * [0.05, 0.02][c]).sin() * 0.5;
        let data = (0..48000).flat_map(|i| [tone(i, 0), tone(i, 1)]).flat_map(|v| ((v * 32767.0) as i16).to_le_bytes()).collect();
        e.send_frame(&Frame::Audio(oxideav_core::AudioFrame { samples: 48000, pts: Some(0), data: vec![data] })).unwrap();
        e.flush().unwrap();
        let mut b = vec![];
        while let Ok(k) = e.receive_packet() {
            b.extend_from_slice(&k.data);
        }
        assert!(is(&b));
        let (s, note) = open(&b, &Progress::default()).unwrap();
        assert!(note.is_none() && s.rate == 48000 && s.ch.len() == 2);
        // The sound comes 256 frames late, as in every such file.
        for c in 0..2 {
            let off = (2000..40000).map(|i| (s.ch[c].data[i + 256] - tone(i, c)).abs()).fold(0.0, f32::max);
            assert!(off < 0.03, "{off}");
        }
        let mut r = 7u32;
        for turn in 0..60 {
            let mut d = b[..b.len() - turn * 77].to_vec();
            for _ in 0..turn + 1 {
                r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let i = 8 + (r >> 8) as usize % (d.len() - 8);
                d[i] = r as u8;
            }
            let _ = open(&d, &Progress::default());
        }
    }
}
