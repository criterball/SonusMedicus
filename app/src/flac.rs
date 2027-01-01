//! Writes FLAC (RFC 9639): full quality, small. Tries simple and fitted predictions and both ways of storing stereo, and keeps the smallest.

use md5::{Digest, Md5};
use std::io::{Seek, SeekFrom, Write};

const BLOCK: usize = 4096;

#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    hold: u64,
    n: u32,
}
impl Bits {
    fn put(&mut self, v: u64, n: u32) {
        debug_assert!(n <= 32);
        self.hold = self.hold << n | (v & ((1u64 << n) - 1));
        self.n += n;
        while self.n >= 8 {
            self.n -= 8;
            self.out.push((self.hold >> self.n) as u8);
        }
    }
    fn unary(&mut self, mut zeros: u64) {
        while zeros >= 32 {
            self.put(0, 32);
            zeros -= 32;
        }
        self.put(1, zeros as u32 + 1);
    }
    fn fill(&mut self) {
        if self.n > 0 {
            self.put(0, 8 - self.n);
        }
    }
}

fn crc(data: &[u8], poly: u32, bits: u32) -> u32 {
    let (top, mask) = (1u32 << (bits - 1), ((1u64 << bits) - 1) as u32);
    data.iter().fold(0, |c, b| {
        (0..8).fold(c ^ (*b as u32) << (bits - 8), |c, _| if c & top != 0 { (c << 1 ^ poly) & mask } else { c << 1 & mask })
    })
}

enum Kind {
    Constant,
    Verbatim,
    Fixed(usize),
    /// Numbers of the prediction and how far its result is shifted.
    Fitted(Vec<i32>, u32),
}

/// One channel of one block, ready to be written.
struct Part {
    kind: Kind,
    x: Vec<i64>,
    wasted: u32,
    bits: u32,
    rest: Vec<i64>,
    /// Order of the split into pieces, and the Rice number of each piece.
    split: u32,
    rice: Vec<u32>,
    cost: u64,
}

fn zigzag(v: i64) -> u64 {
    (v << 1 ^ v >> 63) as u64
}

/// The best split and Rice numbers for these left-overs: (split, numbers, bits).
fn rice(rest: &[i64], order: usize) -> (u32, Vec<u32>, u64) {
    let n = rest.len() + order;
    let mut best = (0, vec![], u64::MAX);
    for split in 0..=6u32 {
        let size = n >> split;
        if n % (1 << split) != 0 || size <= order {
            break;
        }
        let (mut ks, mut cost) = (vec![], 0u64);
        for i in 0..1usize << split {
            let part = &rest[(i * size).saturating_sub(order)..(i + 1) * size - order];
            let sum: u64 = part.iter().map(|v| zigzag(*v)).sum();
            let k = (sum / part.len().max(1) as u64).max(1).ilog2();
            let (k, c) = (k.saturating_sub(1)..=k + 1).filter(|k| *k < 31)
                .map(|k| (k, part.iter().map(|v| (zigzag(*v) >> k) + 1 + k as u64).sum::<u64>())).min_by_key(|v| v.1).unwrap_or((30, u64::MAX / 256));
            ks.push(k);
            cost += c + 5;
        }
        if cost < best.2 {
            best = (split, ks, cost);
        }
    }
    best
}

/// Fitted predictions of several lengths (Levinson and Durbin's method).
fn fit(x: &[i64]) -> Vec<(Vec<i32>, u32)> {
    let n = x.len() as f64;
    let w: Vec<f64> = x.iter().enumerate().map(|(i, v)| {
        let edge = (i as f64 + 0.5).min(n - i as f64 - 0.5) / (n * 0.1);
        *v as f64 * if edge < 1.0 { 0.5 - 0.5 * (std::f64::consts::PI * edge).cos() } else { 1.0 }
    }).collect();
    let r: Vec<f64> = (0..=12).map(|k| w[k..].iter().zip(&w).map(|(a, b)| a * b).sum()).collect();
    let (mut a, mut err, mut out) = (vec![0.0f64; 0], r[0] * (1.0 + 1e-9), vec![]);
    for m in 0..12 {
        if err <= 0.0 {
            break;
        }
        let k = (r[m + 1] - a.iter().enumerate().map(|(j, c)| c * r[m - j]).sum::<f64>()) / err;
        let old = a.clone();
        for j in 0..m {
            a[j] -= k * old[m - 1 - j];
        }
        a.push(k);
        err *= 1.0 - k * k;
        if [4, 8, 12].contains(&(m + 1)) {
            // 15-bit numbers with the largest shift that fits.
            let top = a.iter().fold(0.0f64, |t, v| t.max(v.abs()));
            let Some(shift) = (0..=15u32).rev().find(|s| top * f64::from(1u32 << s) < 16383.0) else { continue };
            let mut left = 0.0;
            out.push((a.iter().map(|v| {
                let v = v * f64::from(1u32 << shift) + left;
                left = v - v.round();
                (v.round() as i32).clamp(-16384, 16383)
            }).collect(), shift));
        }
    }
    out
}

fn part(mut x: Vec<i64>, bits: u32, hard: bool) -> Part {
    let or = x.iter().fold(0, |a, v| a | v);
    let wasted = if or == 0 { 0 } else { or.trailing_zeros() };
    x.iter_mut().for_each(|v| *v >>= wasted);
    let bits = bits - wasted;
    let head = 8 + wasted as u64;
    if x.iter().all(|v| *v == x[0]) {
        return Part { kind: Kind::Constant, x, wasted, bits, rest: vec![], split: 0, rice: vec![], cost: head + bits as u64 };
    }
    let mut best = Part { kind: Kind::Verbatim, cost: head + bits as u64 * x.len() as u64, x, wasted, bits, rest: vec![], split: 0, rice: vec![] };
    let mut attempt = |kind: Kind, order: usize, rest: Vec<i64>, extra: u64| {
        if rest.iter().any(|v| v.abs() >= 1 << 30) {
            return;
        }
        let (split, ks, c) = rice(&rest, order);
        let cost = c.saturating_add(head + 6 + bits as u64 * order as u64 + extra);
        if cost < best.cost {
            (best.kind, best.rest, best.split, best.rice, best.cost) = (kind, rest, split, ks, cost);
        }
    };
    let x = best.x.clone();
    let mut d = x.clone();
    for order in 0..=4.min(x.len() - 1) {
        attempt(Kind::Fixed(order), order, d.clone(), 0);
        d = d.windows(2).map(|w| w[1] - w[0]).collect();
    }
    if hard && x.len() > 64 {
        for (c, shift) in fit(&x) {
            let o = c.len();
            let rest = (o..x.len()).map(|i| x[i] - (c.iter().enumerate().map(|(j, c)| *c as i64 * x[i - 1 - j]).sum::<i64>() >> shift)).collect();
            attempt(Kind::Fitted(c, shift), o, rest, 9 + 15 * o as u64);
        }
    }
    best
}

impl Part {
    fn write(&self, b: &mut Bits) {
        let kind = match &self.kind { Kind::Constant => 0, Kind::Verbatim => 1, Kind::Fixed(o) => 8 + *o, Kind::Fitted(c, _) => 31 + c.len() };
        b.put((kind as u64) << 1 | (self.wasted > 0) as u64, 8);
        if self.wasted > 0 {
            b.unary(self.wasted as u64 - 1);
        }
        let order = match &self.kind { Kind::Constant => 1, Kind::Verbatim => self.x.len(), Kind::Fixed(o) => *o, Kind::Fitted(c, _) => c.len() };
        for v in &self.x[..order] {
            b.put(*v as u64, self.bits);
        }
        if matches!(self.kind, Kind::Constant | Kind::Verbatim) {
            return;
        }
        if let Kind::Fitted(c, shift) = &self.kind {
            b.put(14, 4);
            b.put(*shift as u64, 5);
            for v in c {
                b.put(*v as u64, 15);
            }
        }
        b.put(1, 2);
        b.put(self.split as u64, 4);
        let size = self.x.len() >> self.split;
        for (i, k) in self.rice.iter().enumerate() {
            b.put(*k as u64, 5);
            for v in &self.rest[(i * size).saturating_sub(order)..(i + 1) * size - order] {
                let z = zigzag(*v);
                b.unary(z >> k);
                b.put(z, *k);
            }
        }
    }
}

fn frame(ch: &[Vec<i64>], rate: u32, number: u32, bits: u32, hard: bool) -> Vec<u8> {
    let n = ch[0].len();
    let mut parts: Vec<Part> = ch.iter().map(|c| part(c.clone(), bits, hard)).collect();
    let mut way = ch.len() as u64 - 1;
    if ch.len() == 2 {
        let side = part(ch[0].iter().zip(&ch[1]).map(|(l, r)| l - r).collect(), bits + 1, hard);
        let mid = part(ch[0].iter().zip(&ch[1]).map(|(l, r)| (l + r) >> 1).collect(), bits, hard);
        let (l, r) = (parts[0].cost, parts[1].cost);
        let costs = [(l + r, 1), (l + side.cost, 8), (side.cost + r, 9), (mid.cost + side.cost, 10)];
        way = costs.iter().min().unwrap().1;
        match way {
            8 => parts[1] = side,
            9 => parts[0] = side,
            10 => parts = vec![mid, side],
            _ => {}
        }
    }
    let mut b = Bits::default();
    b.put(0xFFF8, 16);
    b.put(if n == BLOCK { 12 } else { 7 }, 4);
    b.put(match rate { 88200 => 1, 176400 => 2, 192000 => 3, 8000 => 4, 16000 => 5, 22050 => 6, 24000 => 7, 32000 => 8, 44100 => 9, 48000 => 10, 96000 => 11, _ => 0 }, 4);
    b.put(way, 4);
    b.put(if bits == 16 { 4 << 1 } else { 6 << 1 }, 4);
    // The number of the block, written like a letter in UTF-8.
    if number < 0x80 {
        b.put(number as u64, 8);
    } else {
        let more = (1..6).find(|m| number < 1 << (6 * m + 6 - m)).unwrap_or(5);
        b.put((0xFF00u64 >> (more + 1) & 0xFF) | (number as u64 >> (6 * more)), 8);
        for i in (0..more).rev() {
            b.put(0x80 | (number as u64 >> (6 * i) & 0x3F), 8);
        }
    }
    if n != BLOCK {
        b.put(n as u64 - 1, 16);
    }
    let c = crc(&b.out, 0x07, 8);
    b.put(c as u64, 8);
    for p in &parts {
        p.write(&mut b);
    }
    b.fill();
    let c = crc(&b.out, 0x8005, 16);
    b.put(c as u64, 16);
    b.out
}

/// `more`: blocks for title and picture, ready made. `get(channel, sample)` gives whole numbers of 16 or 24 `bits`; `hard`: takes more time for a smaller file; `step` hears how far it is and may stop it.
#[allow(clippy::too_many_arguments)]
pub fn write(w: &mut (impl Write + Seek), channels: usize, len: usize, rate: u32, bits: u32, hard: bool, more: &[u8], get: impl Fn(usize, usize) -> i32 + Sync, mut step: impl FnMut(usize) -> Result<(), String>) -> Result<(), String> {
    let bad = |e: std::io::Error| e.to_string();
    if !(1..=8).contains(&channels) || rate >= 1 << 20 {
        return Err("FLAC cannot hold this kind of sound (8 channels at most).".into());
    }
    let start = w.stream_position().map_err(bad)?;
    w.write_all(&[0; 42]).map_err(bad)?;
    w.write_all(more).map_err(bad)?;
    let mut sum = Md5::new();
    let (mut small, mut large) = (usize::MAX, 0);
    let total = len.div_ceil(BLOCK);
    let group = std::thread::available_parallelism().map_or(2, |n| n.get().min(8)) * 4;
    for first in (0..total).step_by(group) {
        step(first * BLOCK)?;
        let blocks: Vec<usize> = (first..(first + group).min(total)).collect();
        let done: Vec<Vec<Vec<u8>>> = std::thread::scope(|s| {
            let get = &get;
            let work: Vec<_> = blocks.chunks(4).map(|c| s.spawn(move || c.iter().map(|b| {
                let ch: Vec<Vec<i64>> = (0..channels).map(|c| (b * BLOCK..((b + 1) * BLOCK).min(len)).map(|i| get(c, i) as i64).collect()).collect();
                frame(&ch, rate, *b as u32, bits, hard)
            }).collect())).collect();
            work.into_iter().map(|t| t.join().expect("FLAC block")).collect()
        });
        for f in done.iter().flatten() {
            small = small.min(f.len());
            large = large.max(f.len());
            w.write_all(f).map_err(bad)?;
        }
        let raw: Vec<u8> = (first * BLOCK..((first + group) * BLOCK).min(len)).flat_map(|i| (0..channels).flat_map(move |c| [c; 1]).map(move |c| (i, c))).flat_map(|(i, c)| { get(c, i).to_le_bytes().into_iter().take(bits as usize / 8) }).collect();
        sum.update(&raw);
    }
    let mut b = Bits::default();
    b.out.extend(if more.is_empty() { b"fLaC\x80\0\0\x22" } else { b"fLaC\0\0\0\x22" });
    b.put(BLOCK as u64, 16);
    b.put(BLOCK as u64, 16);
    b.put(small as u64, 24);
    b.put(large as u64, 24);
    b.put(rate as u64, 20);
    b.put(channels as u64 - 1, 3);
    b.put(bits as u64 - 1, 5);
    b.put(len as u64 >> 32, 4);
    b.put(len as u64, 32);
    b.out.extend(sum.finalize());
    let end = w.stream_position().map_err(bad)?;
    w.seek(SeekFrom::Start(start)).map_err(bad)?;
    w.write_all(&b.out).map_err(bad)?;
    w.seek(SeekFrom::Start(end)).map_err(bad)?;
    Ok(())
}
