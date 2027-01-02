//! The two optional AI tools. Their models are downloaded only when the user wants it, kept in the program's own folder,
//! and run here, on the processor. No sound ever leaves this computer.
//!
//! Voice: DeepFilterNet 3 by Hendrik Schröter and others (MIT or Apache 2.0, model included).
//! Singer and music: Hybrid Transformer Demucs by Meta (MIT), as ONNX file by StemSplitio (MIT).

use crate::big::Maker;
use crate::files::Progress;
use crate::sound::{Channel, Sound};
use rten::{Model, NodeId, Value};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, NdTensorView};
use rustfft::{num_complex::Complex32, FftPlanner};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

pub struct Package {
    pub name: &'static str,
    pub file: &'static str,
    pub bytes: u64,
    sha: &'static str,
    /// Always the same version: the address names it.
    pub url: &'static str,
    /// For people.
    pub from: &'static str,
    pub licence: &'static str,
}

pub const VOICE: Package = Package {
    name: "DeepFilterNet 3", file: "deepfilternet3.tar.gz", bytes: 7_983_136, sha: "c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616",
    url: "https://raw.githubusercontent.com/Rikorose/DeepFilterNet/84d57ec2c08fe08e68a13fb32a58cd7092060a0f/models/DeepFilterNet3_onnx.tar.gz",
    from: "github.com/Rikorose/DeepFilterNet (its makers)", licence: "MIT or Apache 2.0",
};
pub const PARTS: Package = Package {
    name: "HTDemucs", file: "htdemucs.onnx", bytes: 165_612_636, sha: "d05c269d0178d2a72ad484b10b11dd370193fc923201c3b27a99f848745db70a",
    url: "https://huggingface.co/StemSplitio/htdemucs-onnx/resolve/d54ed9eb60e258ea82131c6ee14578628816456a/htdemucs_fp16weights.onnx",
    from: "huggingface.co/StemSplitio/htdemucs-onnx (made by Meta, turned into this form by StemSplitio)", licence: "MIT, as the makers publish their work; nothing separate is said about the model file",
};

impl Package {
    pub fn path(&self) -> Option<PathBuf> {
        Some(crate::settings::folder()?.join("ai").join(self.file))
    }
    pub fn here(&self) -> bool {
        self.path().and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.len() == self.bytes)
    }
    pub fn size(&self) -> String {
        format!("{:.0} MB", self.bytes as f64 / 1e6)
    }
    pub fn remove(&self) -> Result<(), String> {
        self.path().map_or(Ok(()), |p| std::fs::remove_file(p).map_err(|e| e.to_string()))
    }
    /// Only after the user has pressed the button.
    pub fn download(&self, p: &Progress) -> Result<(), String> {
        let to = self.path().ok_or("The program folder was not found.")?;
        std::fs::create_dir_all(to.parent().unwrap()).map_err(crate::files::plain)?;
        let part = to.with_extension("part");
        let r = self.fetch(&part, p).and_then(|()| std::fs::rename(&part, &to).map_err(crate::files::plain));
        if r.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        r
    }
    fn fetch(&self, to: &std::path::Path, p: &Progress) -> Result<(), String> {
        p.done.store(1, Relaxed);
        let provider = if cfg!(target_os = "linux") { ureq::tls::TlsProvider::Rustls } else { ureq::tls::TlsProvider::NativeTls };
        let tls = ureq::tls::TlsConfig::builder().provider(provider).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let sec = std::time::Duration::from_secs;
        let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).https_only(true).user_agent("SonusMedicus")
            .timeout_connect(Some(sec(20))).timeout_recv_response(Some(sec(30))).build().into();
        let mut r = agent.get(self.url).call().map_err(|e| format!("The download did not start: {e}"))?;
        let mut from = r.body_mut().with_config().limit(u64::MAX).reader();
        let mut f = std::fs::File::create(to).map_err(crate::files::plain)?;
        let (mut sum, mut have, mut b) = (Sha256::new(), 0u64, vec![0; 1 << 17]);
        loop {
            if p.cancel.load(Relaxed) {
                return Err(String::new());
            }
            let n = from.read(&mut b).map_err(|e| format!("The download broke off: {e}"))?;
            if n == 0 {
                break;
            }
            have += n as u64;
            if have > self.bytes {
                break;
            }
            sum.update(&b[..n]);
            f.write_all(&b[..n]).map_err(crate::files::plain)?;
            p.done.store((have * 1000 / self.bytes).clamp(1, 1000) as u32, Relaxed);
        }
        f.sync_all().map_err(crate::files::plain)?;
        let sum: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if have != self.bytes || sum != self.sha {
            return Err("What arrived is not the expected file, so it was thrown away. Try again later.".into());
        }
        Ok(())
    }
    fn read(&self) -> Result<Vec<u8>, String> {
        let b = self.path().and_then(|p| std::fs::read(p).ok()).ok_or("The AI model is not here yet: download it first.")?;
        let sum: String = Sha256::digest(&b).iter().map(|b| format!("{b:02x}")).collect();
        if sum != self.sha { Err("The file of the AI model is damaged. Remove it in the settings and download it again.".into()) } else { Ok(b) }
    }
}

fn odd(e: impl std::fmt::Display) -> String {
    format!("The AI model could not work: {e}")
}

fn run(m: &Model, inputs: Vec<(&str, Value)>, outputs: &[&str]) -> Result<Vec<Value>, String> {
    let id = |n: &str| m.node_id(n).map_err(odd);
    let i: Vec<(NodeId, _)> = inputs.into_iter().map(|(n, v)| Ok::<_, String>((id(n)?, v.into()))).collect::<Result<_, _>>()?;
    let o: Vec<NodeId> = outputs.iter().map(|n| id(n)).collect::<Result<_, _>>()?;
    m.run(i, &o, None).map_err(odd)
}

fn floats(v: Value) -> Result<(Vec<usize>, Vec<f32>), String> {
    let t: rten_tensor::Tensor<f32> = v.try_into().map_err(|_| "The AI model gave something unexpected.")?;
    Ok((t.shape().to_vec(), t.to_vec()))
}

// ------------------------------------------------------------ voice

const HOP: usize = 480;
const BINS: usize = HOP + 1;
const BANDS: usize = 32;
const FINE: usize = 96;

/// How many frequencies each of the 32 bands has: the steps of hearing (ERB), at least two.
fn bands() -> Vec<usize> {
    let erb = |f: f32| 9.265 * (f / (24.7 * 9.265)).ln_1p();
    let hz = |e: f32| 24.7 * 9.265 * ((e / 9.265).exp() - 1.0);
    let step = erb(24000.0) / BANDS as f32;
    let (mut before, mut over) = (0i32, 0i32);
    let mut out: Vec<usize> = (1..=BANDS).map(|i| {
        let to = (hz(i as f32 * step) / 50.0).round() as i32;
        let n = to - before - over;
        before = to;
        over = (2 - n).max(0);
        n.max(2) as usize
    }).collect();
    let most = BINS - out[..BANDS - 1].iter().sum::<usize>();
    out[BANDS - 1] = most;
    out
}

pub struct Voice {
    enc: Model,
    gains: Model,
    fine: Model,
}

impl Voice {
    pub fn load() -> Result<Voice, String> {
        let mut tar = vec![];
        flate2::read::GzDecoder::new(&VOICE.read()?[..]).read_to_end(&mut tar).map_err(odd)?;
        let file = |name: &str| -> Result<Model, String> {
            let mut at = 0;
            while let Some(h) = tar.get(at..at + 512).filter(|h| h[0] != 0) {
                let text = |r: std::ops::Range<usize>| String::from_utf8_lossy(&h[r]).trim_matches(['\0', ' ']).to_string();
                let size = usize::from_str_radix(&text(124..136), 8).map_err(odd)?;
                if text(0..100).ends_with(name) {
                    return Model::load(tar.get(at + 512..at + 512 + size).ok_or("The AI model is damaged.")?.to_vec()).map_err(odd);
                }
                at += 512 + size.div_ceil(512) * 512;
            }
            Err(format!("The AI model lacks {name}."))
        };
        Ok(Voice { enc: file("/enc.onnx")?, gains: file("/erb_dec.onnx")?, fine: file("/df_dec.onnx")? })
    }

    /// One channel at 48000 Hz. `rest`: how much of the noise stays, 0 to 1. `step` is told how far it is and may end it.
    pub fn clean(&self, x: &[f32], rest: f32, step: &dyn Fn(f32) -> Result<(), String>) -> Result<Vec<f32>, String> {
        let window: Vec<f32> = (0..2 * HOP).map(|i| {
            let s = (std::f64::consts::FRAC_PI_2 * (i as f64 + 0.5) / HOP as f64).sin();
            (std::f64::consts::FRAC_PI_2 * s * s).sin() as f32
        }).collect();
        let mut plan = FftPlanner::new();
        let (there, back) = (plan.plan_fft_forward(2 * HOP), plan.plan_fft_inverse(2 * HOP));
        let frames = x.len().div_ceil(HOP) + 1;
        // Frame t lies over the samples from (t-1) to (t+1) hops.
        let sample = |t: usize, i: usize| (t * HOP + i).checked_sub(HOP).and_then(|k| x.get(k)).copied().unwrap_or(0.0);
        let spec: Vec<Complex32> = (0..frames).flat_map(|t| {
            let mut b: Vec<Complex32> = (0..2 * HOP).map(|i| Complex32::new(sample(t, i) * window[i], 0.0)).collect();
            there.process(&mut b);
            b.truncate(BINS);
            b.into_iter().map(|v| v / (2 * HOP) as f32)
        }).collect();

        // What the model looks at: loudness of the bands and the lowest frequencies, both against their own slow average.
        let bands = bands();
        let line = |a: f32, b: f32, n: usize| (0..n).map(|i| a + (b - a) * i as f32 / (n - 1) as f32).collect::<Vec<f32>>();
        let (mut mean, mut unit) = (line(-60.0, -90.0, BANDS), line(0.001, 0.0001, FINE));
        const SLOW: f32 = 0.99;
        let (mut loud, mut low) = (vec![0f32; frames * BANDS], vec![Complex32::default(); frames * FINE]);
        for t in 0..frames {
            let f = &spec[t * BINS..(t + 1) * BINS];
            let mut at = 0;
            for (b, n) in bands.iter().enumerate() {
                let e = 10.0 * (f[at..at + n].iter().map(|v| v.norm_sqr()).sum::<f32>() / *n as f32 + 1e-10).log10();
                at += n;
                mean[b] = e * (1.0 - SLOW) + mean[b] * SLOW;
                loud[t * BANDS + b] = (e - mean[b]) / 40.0;
            }
            for k in 0..FINE {
                unit[k] = f[k].norm() * (1.0 - SLOW) + unit[k] * SLOW;
                low[t * FINE + k] = f[k] / unit[k].sqrt();
            }
        }

        // Long sounds in pieces of 20 s; each hears three seconds before it first, so that no border is heard.
        const PIECE: usize = 2000;
        const LEAD: usize = 300;
        let mut out = vec![Complex32::default(); frames * BINS];
        let mut from = 0;
        while from < frames {
            step(from as f32 / frames as f32)?;
            let to = (from + PIECE).min(frames);
            let first = from.saturating_sub(LEAD);
            // The model answers two frames late.
            let n = to - first + 2;
            let at = |t: usize| (first + t < frames).then_some(first + t);
            let erb = NdTensor::<f32, 4>::from_fn([1, 1, n, BANDS], |[_, _, t, b]| at(t).map_or(0.0, |t| loud[t * BANDS + b]));
            let cplx = NdTensor::<f32, 4>::from_fn([1, 2, n, FINE], |[_, c, t, k]| at(t).map_or(0.0, |t| { let v = low[t * FINE + k]; if c == 0 { v.re } else { v.im } }));
            let mut e = run(&self.enc, vec![("feat_erb", erb.into()), ("feat_spec", cplx.into())], &["e0", "e1", "e2", "e3", "emb", "c0"])?;
            let (c0, emb) = (e.pop().unwrap(), e.pop().unwrap());
            let (e3, e2, e1, e0) = (e.pop().unwrap(), e.pop().unwrap(), e.pop().unwrap(), e.pop().unwrap());
            let (gs, g) = floats(run(&self.gains, vec![("emb", emb.clone()), ("e3", e3), ("e2", e2), ("e1", e1), ("e0", e0)], &["m"])?.remove(0))?;
            let (cs, c) = floats(run(&self.fine, vec![("emb", emb), ("c0", c0)], &["coefs"])?.remove(0))?;
            if gs != [1, 1, n, BANDS] || cs != [1, n, FINE, 10] {
                return Err(format!("The AI model gave something unexpected ({gs:?}, {cs:?})."));
            }
            for t in from..to {
                let i = t - first + 2;
                let o = &mut out[t * BINS..(t + 1) * BINS];
                let mut k = 0;
                for (b, n) in bands.iter().enumerate() {
                    for _ in 0..*n {
                        o[k] = spec[t * BINS + k] * g[i * BANDS + b];
                        k += 1;
                    }
                }
                // The lowest 4800 Hz are put together anew from five frames.
                for (k, v) in o.iter_mut().enumerate().take(FINE) {
                    *v = (0..5).filter_map(|j| {
                        let t = (t + j).checked_sub(2).filter(|t| *t < frames)?;
                        let q = (i * FINE + k) * 10 + j * 2;
                        Some(spec[t * BINS + k] * Complex32::new(c[q], c[q + 1]))
                    }).sum();
                }
                for (v, s) in o.iter_mut().zip(&spec[t * BINS..]) {
                    *v = *v * (1.0 - rest) + s * rest;
                }
            }
            from = to;
        }

        let mut y = vec![0f32; x.len()];
        for t in 0..frames {
            let mut b: Vec<Complex32> = out[t * BINS..(t + 1) * BINS].to_vec();
            (b[0].im, b[BINS - 1].im) = (0.0, 0.0);
            b.extend((1..HOP).rev().map(|k| out[t * BINS + k].conj()));
            back.process(&mut b);
            for i in 0..2 * HOP {
                if let Some(v) = (t * HOP + i).checked_sub(HOP).and_then(|k| y.get_mut(k)) {
                    *v += b[i].re * window[i];
                }
            }
        }
        Ok(y)
    }
}

/// Every channel at any rate. `strong`: 0 to 100.
pub fn rescue(x: &mut [Vec<f32>], rate: u32, strong: f32, step: &dyn Fn(f32) -> Result<(), String>) -> Result<(), String> {
    let v = Voice::load()?;
    // 100: everything that is no voice goes; below, a rest stays, which sounds more natural.
    let rest = if strong >= 99.5 { 0.0 } else { crate::sound::from_db(-strong * 0.5) };
    let n = x.len() as f32;
    for (i, c) in x.iter_mut().enumerate() {
        let s = Sound::new(rate, vec![std::mem::take(c)]);
        let len = s.len();
        let y = v.clean(&s.at_rate(48000).ch[0].data, rest, &|k| step((i as f32 + k) / n))?;
        *c = Sound::new(48000, vec![y]).at_rate(rate).ch[0].data.to_vec();
        c.resize(len, 0.0);
    }
    Ok(())
}

// ------------------------------------------------------------ singer and music

/// 7.8 seconds at 44100 Hz: the piece the model was made for.
const PIECE: usize = 343_980;
/// Drums, bass, the rest, singer.
const NAMES: [&str; 4] = ["Drums", "Bass", "Other instruments", "Singer"];

#[derive(Clone, Copy, PartialEq)]
pub enum Split { SingerAndMusic, All, Music, Singer }

/// Lays the pieces of the model over each other: each one runs softly into the next one for a quarter of its length. `model`
/// gets where a piece begins and how much is done after it, and gives four parts with two channels, or nothing for silence.
fn lay(len: usize, n: usize, wanted: &[usize], mut model: impl FnMut(usize, f32) -> Result<Option<Vec<f32>>, String>) -> Result<Vec<Vec<Channel>>, String> {
    let mut to: Vec<Vec<Maker>> = wanted.iter().map(|_| (0..n).map(|_| Maker::new(len)).collect()).collect();
    // Only what the next piece still adds to stays here.
    let mut out = vec![vec![vec![0f32; PIECE]; n]; wanted.len()];
    let mut sum = vec![0f32; PIECE];
    let over = PIECE / 4;
    let hop = PIECE - over;
    let count = len.saturating_sub(over).div_ceil(hop).max(1);
    for i in 0..count {
        let from = i * hop;
        let y = model(from, (i + 1) as f32 / count as f32)?;
        for k in 0..PIECE.min(len - from) {
            let w = ((k.min(PIECE - 1 - k) + 1) as f32 / over as f32).min(1.0);
            sum[k] += w;
            if let Some(y) = &y {
                let v = NdTensorView::from_data([4, 2, PIECE], &y[..]);
                for (to, part) in out.iter_mut().zip(wanted) {
                    if n == 1 { to[0][k] += w * (v[[*part, 0, k]] + v[[*part, 1, k]]) / 2.0 } else { (0..2).for_each(|c| to[c][k] += w * v[[*part, c, k]]) }
                }
            }
        }
        let ready = if i + 1 < count { hop } else { len - from };
        for (o, m) in out.iter_mut().flatten().zip(to.iter_mut().flatten()) {
            m.add_each(o[..ready].iter().zip(&sum).map(|(v, w)| v / w));
            o.copy_within(ready.., 0);
            o[PIECE - ready..].fill(0.0);
        }
        sum.copy_within(ready.., 0);
        sum[PIECE - ready..].fill(0.0);
    }
    Ok(to.into_iter().map(|c| c.into_iter().map(Maker::done).collect()).collect())
}

pub fn split(s: &Sound, what: Split, p: &Progress) -> Result<Vec<(String, Sound)>, String> {
    let tell = |k: f32| {
        p.done.store((k * 999.0) as u32 + 1, Relaxed);
        if p.cancel.load(Relaxed) { Err(String::new()) } else { Ok(()) }
    };
    tell(0.0)?;
    let m = Model::load(PARTS.read()?).map_err(odd)?;
    tell(0.01)?;
    // One or two channels; more are mixed into two.
    let n = s.ch.len().min(2);
    let s = s.in_channels(n);
    let x = s.in_channels(2).at_rate(44100);
    let len = x.len();
    let wanted: &[usize] = if what == Split::All { &[0, 1, 2, 3] } else { &[3] };
    let parts = lay(len, n, wanted, |from, k| {
        let piece = NdTensor::<f32, 3>::from_fn([1, 2, PIECE], |[_, c, k]| x.ch[c].data.get(from + k).copied().unwrap_or(0.0));
        let silent = piece.iter().all(|v| v.abs() < 1e-5);
        let y = if silent { None } else { Some(floats(run(&m, vec![("mix", piece.into())], &["stems"])?.remove(0))?) };
        if y.as_ref().is_some_and(|y| y.0 != [1, 4, 2, PIECE]) {
            return Err("The AI model gave something unexpected.".into());
        }
        tell(0.01 + 0.95 * k)?;
        Ok(y.map(|y| y.1))
    })?;
    let mut parts: Vec<Sound> = parts.into_iter().map(|ch| {
        let back = Sound { ch, ..Sound::new(44100, vec![]) }.at_rate(s.rate);
        let ch = back.ch.iter().map(|c| { let m = s.len().min(c.data.len()); Channel::joined(&[&c.data[..m], &vec![0.0; s.len() - m]]) }).collect();
        Sound { marks: s.marks.clone(), ch, ..Sound::new(s.rate, vec![]) }
    }).collect();
    tell(0.98)?;
    if what == Split::All {
        return Ok(NAMES.iter().map(|n| n.to_string()).zip(parts).collect());
    }
    let singer = parts.remove(0);
    // The music is what is left: both together are exactly the old sound.
    let music = || Sound { marks: s.marks.clone(), ch: s.ch.iter().zip(&singer.ch).map(|(a, b)| { let mut m = Maker::new(s.len()); m.add_each(a.data.iter().zip(b.data.iter()).map(|(a, b)| a - b)); m.done() }).collect(), ..Sound::new(s.rate, vec![]) };
    Ok(match what {
        Split::Music => vec![("Music".into(), music())],
        Split::Singer => vec![("Singer".into(), singer)],
        _ => { let m = music(); vec![("Singer".into(), singer), ("Music".into(), m)] }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bands_are_those_of_the_model() {
        let b = bands();
        assert_eq!(b.iter().sum::<usize>(), BINS);
        // From the makers' own list for 48000 Hz.
        assert_eq!(b[..12], [2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2]);
        assert!(b.windows(2).skip(12).all(|w| w[1] + 1 >= w[0]));
    }
    #[test]
    fn pieces_of_a_song_fit_together() {
        for (len, n) in [(1000, 1), (PIECE, 2), (PIECE * 3 + 777, 2), (PIECE * 2, 1)] {
            let v = |i: usize| ((i % 1000) as f32 - 500.0) / 700.0;
            let l = lay(len, n, &[0, 3], |from, _| Ok(Some((0..8).flat_map(|c| (0..PIECE).map(move |k| if from + k < len { v(from + k) * (c / 2 + 1) as f32 } else { 0.0 })).collect()))).unwrap();
            assert_eq!((l.len(), l[0].len(), l[1][0].data.len()), (2, n, len));
            assert!((0..len).all(|i| (l[0][0].data[i] - v(i)).abs() < 1e-5 && (l[1][n - 1].data[i] - v(i) * 4.0).abs() < 1e-5));
        }
    }
    #[test]
    fn without_the_file_it_says_so() {
        if !VOICE.here() {
            assert!(rescue(&mut [vec![0.0; 100]], 48000, 90.0, &|_| Ok(())).unwrap_err().contains("download it first"));
        }
        assert!(VOICE.url.contains("/84d57ec2c08fe08e68a13fb32a58cd7092060a0f/") && PARTS.url.contains("/d54ed9eb60e258ea82131c6ee14578628816456a/"));
    }
}
