//! The sounds of the demo song: made by sums, so they belong to nobody else.

use super::song::{Env, Instrument, Loop, Sample};
use std::f32::consts::TAU;
use std::sync::Arc;

const RATE: f32 = 33488.0;

fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
}

/// A sound that ends by itself.
fn hit(name: &str, secs: f32, vol: f32, mut f: impl FnMut(f32) -> f32) -> Sample {
    let n = (secs * RATE) as usize;
    let mut data: Vec<f32> = (0..n).map(|i| f(i as f32 / RATE) * ((n - i) as f32 / 300.0).min(1.0)).collect();
    let top = data.iter().fold(0.01f32, |m, v| m.max(v.abs()));
    data.iter_mut().for_each(|v| *v *= 0.9 / top);
    sample(name, data, vol, Loop::default())
}

/// A sound that can last: `turns` waves of 64 steps that fit into the loop exactly. Overtones: number, strength, turns off.
fn tone(name: &str, turns: usize, vol: f32, over: &[(f32, f32, f32)]) -> Sample {
    let n = turns * 64;
    let mut data: Vec<f32> = (0..n).map(|i| over.iter().enumerate().map(|(k, (h, a, off))| a * (TAU * ((h * turns as f32 + off) * i as f32 / n as f32 + k as f32 * 0.37)).sin()).sum()).collect();
    let top = data.iter().fold(0.01f32, |m, v| m.max(v.abs()));
    data.iter_mut().for_each(|v| *v *= 0.9 / top);
    sample(name, data, vol, Loop { on: true, ping: false, from: 0, to: n })
}

fn sample(name: &str, data: Vec<f32>, vol: f32, looped: Loop) -> Sample {
    Sample { name: name.into(), left: Arc::new(data), right: None, rate: RATE as f64, fine: 0, looped, held: Loop::default(), vol, gvol: 64.0, pan: None, vib: [0; 4] }
}

pub fn demo_sounds() -> (Vec<Arc<Sample>>, Vec<Arc<Instrument>>) {
    let (mut a, mut b, mut c) = (1u32, 77u32, 4242u32);
    let (mut low, mut last) = (0.0f32, 0.0f32);
    let saw = |top: usize, soft: f32| (1..=top).map(|h| (h as f32, 1.0 / (h as f32).powf(soft), 0.0)).collect::<Vec<_>>();
    // Strings: three players, each a little out of tune.
    let strings: Vec<_> = (1..=14).flat_map(|h| [-1.0, 0.0, 1.0].map(|d| (h as f32, 1.0 / (h as f32).powf(1.5), d * h as f32))).collect();
    let samples = vec![
        // The pitch falls while it fades.
        hit("Deep kick", 0.34, 64.0, |t| ((TAU * (48.0 * t - 190.0 / 32.0 * (-32.0 * t).exp())).sin() * 1.5 * (-t * 9.0).exp()).tanh()),
        hit("Tight snare", 0.24, 52.0, |t| { let n = noise(&mut a); low += (n - low) * 0.55; (TAU * 190.0 * t).sin() * 0.7 * (-t * 26.0).exp() + low * 0.9 * (-t * 19.0).exp() }),
        hit("Closed hat", 0.09, 34.0, |t| { let n = noise(&mut b); let h = n - last; last = n; h * (-t * 55.0).exp() }),
        hit("Clap", 0.26, 46.0, |t| noise(&mut c) * if t < 0.03 { (-(t % 0.01) * 320.0).exp() } else { (-(t - 0.03) * 24.0).exp() }),
        tone("Round bass", 4, 60.0, &saw(9, 1.6)),
        tone("Warm strings", 256, 30.0, &strings),
        tone("Glass lead", 16, 40.0, &[(1.0, 1.0, 0.0), (2.0, 0.35, 0.0), (3.0, 0.28, 1.0), (5.0, 0.12, 0.0), (7.0, 0.05, 1.0)]),
        tone("Star bell", 16, 34.0, &[(1.0, 1.0, 0.0), (2.75, 0.35, 0.0), (5.4, 0.16, 0.4)].map(|(h, a, _)| ((h * 16.0f32).round() / 16.0, a, 0.0))),
    ];
    let env = |p: &[(u16, f32)], held: Option<usize>| Env { on: !p.is_empty(), points: p.to_vec(), held: held.map(|h| (h, h)), ..Env::default() };
    let envs = [env(&[], None), env(&[], None), env(&[], None), env(&[], None),
        env(&[(0, 1.0), (4, 0.8), (26, 0.5), (34, 0.0)], Some(2)),
        env(&[(0, 0.0), (10, 0.8), (44, 0.75), (80, 0.0)], Some(2)),
        env(&[(0, 1.0), (6, 0.6), (40, 0.25), (70, 0.0)], None),
        env(&[(0, 1.0), (8, 0.4), (36, 0.0)], None)];
    let layers = [0, 0, 0, 0, 1, 2, 3, 4];
    let instruments = samples.iter().zip(envs).enumerate().map(|(i, (s, vol))| Arc::new(Instrument { vol, fade: 0.02, ..Instrument::plain(s.name.clone(), layers[i], i as u16 + 1) })).collect();
    (samples.into_iter().map(Arc::new).collect(), instruments)
}
