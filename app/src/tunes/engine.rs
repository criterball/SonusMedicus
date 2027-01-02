//! Plays a song: row by row, tick by tick, as the four old programs did. Written anew; how they behave was learned
//! from the descriptions and test tunes of the OpenMPT project (wiki.openmpt.org, "Test Cases").
//!
//! Heights are "periods": smaller is higher. With `linear` a half tone is 64 steps; else it is the Amiga's period times four.

use super::song::*;
use std::sync::Arc;

/// How the steps of a sample are joined.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Join { Crisp, Line, Clean }

#[derive(Clone, Copy, Default)]
struct EnvAt {
    tick: i32,
    on: bool,
    done: bool,
    begun: bool,
    /// Stands still at this value.
    still: bool,
    value: f32,
    // XM only: the next point, and the climb of each tick until then.
    point: usize,
    slope: f32,
}

#[derive(Clone, Default)]
struct Voice {
    on: bool,
    sample: Option<Arc<Sample>>,
    /// Amiga: what comes when this one has been played to its end.
    next: Option<Arc<Sample>>,
    ins: Option<Arc<Instrument>>,
    /// From 1, as in the pattern.
    ins_no: u8,
    smp_no: u16,
    ch: usize,
    note: u8,
    /// The note as the pattern has it.
    key: u8,
    pos: f64,
    back: bool,
    period: f64,
    /// Steps a second at C-5, with the tuning of this note (XM).
    rate: f64,
    vol: f32,
    /// XM: what is heard, after everything that trembles. It stays until something changes it.
    out_vol: f32,
    out_period: f64,
    struck_vol: f32,
    pan: f32,
    surround: bool,
    cvol: f32,
    env: [EnvAt; 3],
    off: bool,
    was_off: bool,
    fading: bool,
    fade: f32,
    ins_fade: f32,
    vib_pos: u8,
    vib_depth: f32,
    cutoff: u8,
    reso: u8,
    /// It played to its end, nobody stopped it.
    gone: bool,
    /// A new note since the last tick.
    struck: bool,
    swing: (f32, f32),
    // For this tick only.
    bend: f64,
    semis: f64,
    shake: f32,
    pan_shake: f32,
    silent: bool,
    step_round: bool,
    // What the mixer uses.
    step: f64,
    gain: [f32; 2],
    want: [f32; 2],
    coef: Option<[f32; 3]>,
    mem: [[f32; 2]; 2],
    last: [f32; 2],
    fresh: bool,
    /// Ticks until a note struck on the keyboard is let go.
    hold: i32,
}

impl Voice {
    /// The filter begins fully open.
    fn new(ch: usize) -> Voice { Voice { ch, cutoff: 127, ..Default::default() } }
}

/// What a channel remembers from row to row.
#[derive(Clone, Default)]
struct Chan {
    cell: Cell2,
    last_note: u8,
    ins: u8,
    /// The last thing was the end of a note: an instrument number alone wakes nothing up.
    ended: bool,
    target: f64,
    glide: f64,
    /// XM: 0 stands, 1 falls, 2 rises.
    way: u8,
    mem: Mem,
    /// Where the next note begins in its sample.
    start: usize,
    sample: Option<Arc<Sample>>,
    late: Option<f64>,
    old_vol: f32,
    old_pan: f32,
    /// Effect of the row before.
    before: (u8, u8),
    arp: f64,
    cvol: f32,
    pan: f32,
    surround: bool,
    vib: Wave,
    trem: Wave,
    panb: Wave,
    gliss: bool,
    retrig: u8,
    tremor: (u8, bool),
    loop_row: usize,
    loops: u8,
    macro_no: u8,
    nna: Option<Nna>,
    offset_high: u8,
    fine: Option<i32>,
}
#[derive(Clone)]
struct Mem([u8; 40]);
impl Default for Mem { fn default() -> Self { Mem([0; 40]) } }
impl std::ops::Index<usize> for Mem { type Output = u8; fn index(&self, i: usize) -> &u8 { &self.0[i] } }
impl std::ops::IndexMut<usize> for Mem { fn index_mut(&mut self, i: usize) -> &mut u8 { &mut self.0[i] } }
/// A cell, with the default that an empty one is really empty.
#[derive(Clone, Copy)]
struct Cell2(Cell);
impl Default for Cell2 { fn default() -> Self { Cell2(EMPTY) } }

#[derive(Clone, Copy, Default)]
struct Wave { kind: u8, pos: u8, speed: u8, depth: u8, hold: u8 }

/// -1 to 1, by kind: sine, falling, square, chance. `it`: Impulse Tracker draws two of them differently.
fn wave(kind: u8, pos: u8, it: bool, dice: &mut u32) -> f32 {
    match kind & 3 {
        0 => (pos as f32 / 256.0 * std::f32::consts::TAU).sin(),
        1 => if it { 1.0 - pos as f32 / 128.0 } else if pos < 128 { -(pos as f32) / 128.0 } else { 2.0 - pos as f32 / 128.0 },
        2 => if pos < 128 { 1.0 } else if it { 0.0 } else { -1.0 },
        _ => chance(dice) * 2.0 - 1.0,
    }
}
fn chance(d: &mut u32) -> f32 {
    *d ^= *d << 13; *d ^= *d >> 17; *d ^= *d << 5;
    (*d >> 8) as f32 / (1u32 << 24) as f32
}

/// The second half of the repeat command: louder or quieter each time.
fn louder(v: f32, how: u8) -> f32 {
    match how { 1..=5 => v - (1 << (how - 1)) as f32, 6 => v * 2.0 / 3.0, 7 => v / 2.0, 9..=13 => v + (1 << (how - 9)) as f32, 14 => v * 1.5, 15 => v * 2.0, _ => v }.clamp(0.0, 64.0)
}

/// What the window shows of a channel.
#[derive(Clone)]
pub struct Seen { pub level: f32, pub note: u8, pub ins: u8, pub wave: [f32; 96] }
impl Default for Seen { fn default() -> Self { Seen { level: 0.0, note: 0, ins: 0, wave: [0.0; 96] } } }

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Place { pub ord: usize, pub row: usize }

pub struct Engine {
    pub song: Arc<Song>,
    rate: f64,
    pub join: Join,
    pub playing: bool,
    /// Plays one place of the order again and again.
    pub one: bool,
    pub at: Place,
    tick: u32,
    speed: u32,
    tempo: f32,
    gvol: f32,
    /// Rows still to be repeated, and ticks added to the row.
    delay: u32,
    again: bool,
    more: u32,
    /// Leave this pattern: to the next one, or to this place.
    jump: Option<Option<usize>>,
    brk: bool,
    brk_row: usize,
    del1: u32,
    del2: u32,
    delayed: bool,
    tempo_next: Option<f32>,
    back: Option<usize>,
    ch: Vec<Chan>,
    v: Vec<Voice>,
    /// Notes that go on behind newer ones, and notes struck by hand.
    behind: Vec<Voice>,
    left: f64,
    pop: [f32; 2],
    dice: u32,
    /// Only when the length is wanted: where it has been.
    watch: bool,
    /// Time steps cut to whole samples, as OpenMPT does it. Only for comparing.
    pub whole_ticks: bool,
    been: std::collections::HashSet<(usize, usize, u64)>,
    /// The song came back to a place where it has been.
    pub over: bool,
    pub seen: Vec<Seen>,
    /// Steps of the small waves that are filled.
    pub filled: usize,
}

const MOST_BEHIND: usize = 160;

/// Steps a second of the middle C on an Amiga in Europe: its clock through 428.
const AMIGA: f64 = 3546895.0 / 428.0;
/// The three octaves of the Amiga trackers, as numbers for its sound chip.
const NOTES: [[f64; 12]; 3] = [
    [856.0, 808.0, 762.0, 720.0, 678.0, 640.0, 604.0, 570.0, 538.0, 508.0, 480.0, 453.0],
    [428.0, 404.0, 381.0, 360.0, 339.0, 320.0, 302.0, 285.0, 269.0, 254.0, 240.0, 226.0],
    [214.0, 202.0, 190.0, 180.0, 170.0, 160.0, 151.0, 143.0, 135.0, 127.0, 120.0, 113.0],
];
/// The Amiga's finely tuned notes: sixteen tunings of an octave, at twice the numbers of the lowest one.
#[rustfmt::skip]
const TUNED: [u16; 192] = [
    1712, 1616, 1524, 1440, 1356, 1280, 1208, 1140, 1076, 1016, 960, 907,
    1700, 1604, 1514, 1430, 1348, 1274, 1202, 1134, 1070, 1010, 954, 900,
    1688, 1592, 1504, 1418, 1340, 1264, 1194, 1126, 1064, 1004, 948, 894,
    1676, 1582, 1492, 1408, 1330, 1256, 1184, 1118, 1056, 996, 940, 888,
    1664, 1570, 1482, 1398, 1320, 1246, 1176, 1110, 1048, 990, 934, 882,
    1652, 1558, 1472, 1388, 1310, 1238, 1168, 1102, 1040, 982, 926, 874,
    1640, 1548, 1460, 1378, 1302, 1228, 1160, 1094, 1032, 974, 920, 868,
    1628, 1536, 1450, 1368, 1292, 1220, 1150, 1086, 1026, 968, 914, 862,
    1814, 1712, 1616, 1524, 1440, 1356, 1280, 1208, 1140, 1076, 1016, 960,
    1800, 1700, 1604, 1514, 1430, 1350, 1272, 1202, 1134, 1070, 1010, 954,
    1788, 1688, 1592, 1504, 1418, 1340, 1264, 1194, 1126, 1064, 1004, 948,
    1774, 1676, 1582, 1492, 1408, 1330, 1256, 1184, 1118, 1056, 996, 940,
    1762, 1664, 1570, 1482, 1398, 1320, 1246, 1176, 1110, 1048, 988, 934,
    1750, 1652, 1558, 1472, 1388, 1310, 1238, 1168, 1102, 1040, 982, 926,
    1736, 1640, 1548, 1460, 1378, 1302, 1228, 1160, 1094, 1032, 974, 920,
    1724, 1628, 1536, 1450, 1368, 1292, 1220, 1150, 1086, 1026, 968, 914,
];
/// FastTracker 2 without even steps: eight places for each half tone.
#[rustfmt::skip]
const FAST: [u16; 104] = [
    907, 900, 894, 887, 881, 875, 868, 862, 856, 850, 844, 838, 832, 826, 820, 814,
    808, 802, 796, 791, 785, 779, 774, 768, 762, 757, 752, 746, 741, 736, 730, 725,
    720, 715, 709, 704, 699, 694, 689, 684, 678, 675, 670, 665, 660, 655, 651, 646,
    640, 636, 632, 628, 623, 619, 614, 610, 604, 601, 597, 592, 588, 584, 580, 575,
    570, 567, 563, 559, 555, 551, 547, 543, 538, 535, 532, 528, 524, 520, 516, 513,
    508, 505, 502, 498, 494, 491, 487, 484, 480, 477, 474, 470, 467, 463, 460, 457,
    453, 450, 447, 443, 440, 437, 434, 431,
];
/// The same for Scream Tracker: one octave, the others are halves and doubles.
const SCREAM: [f64; 12] = [1712.0, 1616.0, 1524.0, 1440.0, 1356.0, 1280.0, 1208.0, 1140.0, 1076.0, 1016.0, 960.0, 907.0];

impl Engine {
    pub fn new(song: Arc<Song>, rate: u32) -> Engine {
        let mut e = Engine { song, rate: rate as f64, join: Join::Clean, playing: false, one: false, at: Place::default(), tick: 0, speed: 6, tempo: 125.0, gvol: 1.0, delay: 0, again: false, more: 0,
            jump: None, brk: false, brk_row: 0, del1: 0, del2: 0, delayed: false, tempo_next: None, back: None, ch: vec![], v: vec![], behind: Vec::with_capacity(MOST_BEHIND + 8), left: 0.0, pop: [0.0; 2], dice: 0x2545F491, watch: false, whole_ticks: false, been: Default::default(), over: false, seen: vec![Seen::default(); 64], filled: 0 };
        e.start(0, 0);
        e.playing = false;
        e
    }

    /// From this place on, with everything forgotten.
    pub fn start(&mut self, ord: usize, row: usize) {
        self.hush();
        let s = &self.song;
        self.ch = s.channels.iter().map(|c| Chan { cvol: c.base.0 * 64.0, pan: 128.0 + if s.kind == Kind::Xm { 0.0 } else { c.base.1 * 128.0 }, surround: c.surround, last_note: if s.kind == Kind::It { 1 } else { 0 }, panb: Wave { hold: 128, ..Default::default() }, old_pan: 128.0, ..Default::default() }).collect();
        self.v = (0..s.channels.len()).map(|ch| Voice { pan: 128.0, rate: 8363.0, ..Voice::new(ch) }).collect();
        (self.speed, self.tempo, self.gvol) = (s.speed, s.bpm, s.gvol);
        self.at = Place { ord, row };
        (self.tick, self.delay, self.more, self.again, self.left, self.over) = (0, 0, 0, false, 0.0, false);
        (self.jump, self.brk, self.back, self.brk_row, self.del1, self.del2, self.tempo_next) = (None, false, None, 0, 0, 0, None);
        self.been.clear();
        self.playing = true;
    }
    /// Silence, without a click.
    pub fn hush(&mut self) {
        for v in self.v.iter_mut().chain(&mut self.behind) { if v.on { self.pop[0] += v.last[0]; self.pop[1] += v.last[1]; v.last = [0.0; 2]; v.on = false } }
        self.behind.clear();
        self.playing = false;
    }
    /// A changed song, while the old one plays. Gives the old one back, so that it is not cleaned up in here.
    pub fn swap(&mut self, song: Arc<Song>) -> Arc<Song> {
        let old = std::mem::replace(&mut self.song, song);
        if (old.bpm, old.speed) != (self.song.bpm, self.song.speed) { (self.tempo, self.speed) = (self.song.bpm, self.song.speed) }
        let n = self.song.channels.len();
        // Other channels than before: nothing of the old song may go on.
        if n < self.ch.len() {
            self.hush();
            self.ch.truncate(n);
            self.v.truncate(n);
        }
        for ch in self.ch.len()..n {
            self.ch.push(Chan { cvol: 64.0, pan: 128.0, ..Default::default() });
            self.v.push(Voice { pan: 128.0, ..Voice::new(ch) });
        }
        old
    }
    /// A note by hand: the key, the fader and the sides of this channel, but the song goes on.
    pub fn touch(&mut self, ch: usize, ins: u8, note: u8) {
        if self.behind.len() >= MOST_BEHIND { return }
        let mut v = Voice { ch, hold: (self.tempo * 0.4 * 0.35) as i32, ..Voice::new(ch) };
        for b in self.behind.iter_mut().filter(|b| b.hold != 0 && b.ch == ch) { b.hold = 1 }
        let pan = self.ch.get(ch).map_or(128.0, |c| c.pan);
        v.cvol = 64.0;
        if self.strike(&mut v, ins, note, pan, false) { v.struck_vol = v.vol; self.behind.push(v) }
    }
    pub fn pos(&self) -> f32 {
        self.at.row as f32 + (self.tick.saturating_sub(1) as f32 / self.speed.max(1) as f32).min(0.99)
    }

    // ------------------------------------------------------------ heights

    fn period(&self, note: f64, rate: f64) -> f64 {
        let kind = self.song.kind;
        let tune = (rate.max(1.0) / if kind == Kind::Mod { AMIGA } else { 8363.0 }).log2();
        if self.song.linear {
            let even = 4608.0 - ((note - MIDDLE as f64) * 64.0 + tune * 768.0);
            if !self.song.old_plug { return even }
            let key = (note.round() as i32 - 1).rem_euclid(12) as usize;
            return even + 768.0 * (SCREAM[key] / 1712.0 * 2f64.powf(key as f64 / 12.0)).log2()
        }
        let whole = note.round();
        if (note - whole).abs() > 1e-9 { return 1712.0 * 2f64.powf(-(note - MIDDLE as f64) / 12.0 - tune) }
        // Whole notes come from the tables of the old machines, which are a hair out of tune. That is part of their sound.
        let (key, octave) = ((whole as i32 - 1).rem_euclid(12) as usize, (whole as i32 - 1).div_euclid(12) - 5);
        match kind {
            Kind::Mod => {
                let fine = (tune * 96.0).round() as i32;
                if fine != 0 && (-8..8).contains(&fine) && (-1..=1).contains(&octave) && (tune * 96.0 - fine as f64).abs() < 0.01 {
                    return (TUNED[(fine & 15) as usize * 12 + key] as f64 / 2f64.powi(octave + 2)) * 4.0;
                }
                let p = match octave { -1 => NOTES[0][key], 0 => NOTES[1][key], 1 => NOTES[2][key], o if o > 1 => NOTES[2][key] / 2f64.powi(o - 1), o => NOTES[0][key] * 2f64.powi(-1 - o) };
                let p = p * 2f64.powf(-tune);
                // In whole steps within the reach of the Amiga, finer where only other trackers went.
                if (-1..=1).contains(&octave) { p.round() * 4.0 } else { p * 4.0 }
            }
            Kind::Xm => {
                // Between two places of the table it is a straight line, in sixteenths.
                let at = ((whole - 1.0) * 128.0 + tune * 1536.0).round() as i32;
                let (oct, rest) = (at.div_euclid(1536), at.rem_euclid(1536));
                let (i, part) = ((rest / 16) as usize + 8, rest % 16);
                let p = FAST[i] as i32 * (16 - part) + FAST[(i + 1).min(103)] as i32 * part;
                (p as f64 * 2.0 / 2f64.powi(oct - 1)).floor()
            }
            Kind::S3m => (8363.0 * SCREAM[key] / 2f64.powi(octave) / rate.max(1.0) + 1e-6).floor(),
            _ => 1712.0 * 2f64.powf(-(note - MIDDLE as f64) / 12.0 - tune),
        }
    }
    fn steps(&self, period: f64) -> f64 {
        if self.song.linear { 8363.0 * 2f64.powf((4608.0 - period) / 768.0) } else { (if self.song.kind == Kind::Mod { AMIGA } else { 8363.0 }) * 1712.0 / period.max(1.0) }
    }
    fn semis(&self, period: f64, by: f64) -> f64 {
        if self.song.linear { period - by * 64.0 } else { period * 2f64.powf(-by / 12.0) }
    }
    // ------------------------------------------------------------ rows

    fn has_row(&self, p: Place) -> bool {
        self.song.order.get(p.ord).is_some_and(|pat| p.row < self.song.rows(*pat))
    }

    fn new_row(&mut self) {
        if !self.has_row(self.at) { self.at = Place { ord: self.at.ord.min(self.song.order.len().saturating_sub(1)), row: 0 } }
        if self.watch {
            // The same place with the same counters: from here on everything comes again.
            let mut h = 0xcbf29ce484222325u64;
            for c in &self.ch { h = (h ^ (c.loops as u64 | (c.loop_row as u64) << 8)).wrapping_mul(0x100000001b3) }
            if !self.been.insert((self.at.ord, self.at.row, h)) { self.over = true }
        }
        let pat = self.song.order.get(self.at.ord).copied().unwrap_or(0);
        for c in 0..self.ch.len() {
            let mut cell = self.song.cell(pat, self.at.row, c);
            // Impulse Tracker: a note for which the instrument has no sample makes the whole cell count for nothing.
            if self.song.kind == Kind::It && !self.song.plain && (cell.sounds() || cell.ins > 0) {
                let no = if cell.ins > 0 { cell.ins } else { self.ch[c].ins };
                let note = if cell.sounds() { cell.note } else { self.ch[c].last_note };
                if let Some(i) = (no as usize).checked_sub(1).and_then(|i| self.song.instruments.get(i)) && i.map.get((note as usize).wrapping_sub(1)).is_some_and(|m| m.1 == 0 || m.1 as usize > self.song.samples.len()) { self.ch[c].ins = no; cell = EMPTY }
            }
            self.ch[c].cell = Cell2(cell);
        }
        (self.more, self.delay, self.delayed) = (0, 0, false);
        for c in 0..self.ch.len() { self.flow(c) }
    }

    /// The commands that steer the song; they count before any note.
    fn flow(&mut self, c: usize) {
        let Cell { fx, par, .. } = self.ch[c].cell.0;
        let kind = self.song.kind;
        let (x, y) = (par >> 4, par & 15);
        let bcd = (x * 10).wrapping_add(y) as usize;
        let row = self.at.row;
        if kind.digits() {
            match fx {
                0xB => { self.jump = Some(Some(par as usize)); self.brk_row = 0 }
                0xD => { self.jump = Some(self.jump.flatten()); self.brk_row = if bcd < 64 { bcd } else { 0 } }
                0xE if x == 6 => {
                    let m = &mut self.ch[c];
                    if y == 0 { m.loop_row = row } else {
                        m.loops = if m.loops == 0 { y } else { m.loops - 1 };
                        if m.loops > 0 { (self.brk, self.brk_row) = (true, m.loop_row) }
                    }
                }
                0xE if x == 0xE => if self.del2 == 0 { self.del1 = if y > 0 || kind == Kind::Xm { y as u32 + 1 } else { 0 } },
                0xF if par > 0 => if par < 32 { self.speed = par as u32 } else if self.song.amiga { self.tempo_next = Some(par as f32) } else { self.tempo = par as f32 },
                _ => {}
            }
            return;
        }
        let it = kind == Kind::It;
        match fx {
            1 if par > 0 => self.speed = par as u32,
            2 => { self.jump = Some(Some(par as usize)); if it { self.back = None } }
            3 => { self.brk_row = if it { par as usize } else if bcd < 64 { bcd } else { 0 }; self.brk = true }
            19 => {
                let m = &mut self.ch[c];
                let p = if par != 0 { m.mem[19] = par; if !it { m.mem[39] = par } par } else if it { m.mem[19] } else { m.mem[39] };
                let y = p & 15;
                match p >> 4 {
                    0xB if y == 0 => m.loop_row = row,
                    0xB => {
                        m.loops = if m.loops == 0 { y } else { m.loops - 1 };
                        if m.loops > 0 { self.back = Some(m.loop_row); if it { self.jump = None } } else { m.loop_row = row + 1 }
                    }
                    // Only the first one counts, even if it says "no delay".
                    0xE if !self.delayed => (self.delay, self.delayed) = (y as u32, true),
                    6 => self.more += y as u32,
                    _ => {}
                }
            }
            20 => {
                let m = &mut self.ch[c];
                let p = if par == 0 && it { m.mem[20] } else { m.mem[20] = par; par };
                if p >= 32 { self.tempo = p as f32 }
            }
            _ => {}
        }
    }
    /// After the last place of the song.
    fn wrap(&mut self, p: Place) -> Place {
        let n = self.song.order.len().max(1);
        if self.one && p.ord != self.at.ord { return Place { ord: self.at.ord, row: 0 } }
        if p.ord >= n { self.over = true; return Place { ord: self.song.restart.min(n - 1), row: p.row } }
        p
    }

    /// The next row of MOD and XM. The order of these steps makes the odd things both trackers do with breaks inside loops and delays.
    fn digit_next(&mut self) {
        let (ord, mut row) = (self.at.ord, self.at.row + 1);
        if self.del1 > 0 { self.del2 = std::mem::take(&mut self.del1) }
        if self.del2 > 0 {
            self.del2 -= 1;
            if self.del2 > 0 { row -= 1 }
        }
        if std::mem::take(&mut self.brk) {
            row = self.brk_row;
            if self.song.kind == Kind::Mod { self.brk_row = 0 }
        }
        let jump = self.jump.take();
        self.at = if jump.is_some() || !self.has_row(Place { ord, row }) {
            let row = std::mem::take(&mut self.brk_row);
            self.wrap(Place { ord: jump.flatten().unwrap_or(ord + 1), row })
        } else { Place { ord, row } };
    }
    /// The next row of S3M and IT.
    fn letter_next(&mut self) {
        let here = self.at;
        let (back, jump, brk) = (self.back.take(), self.jump.take().flatten(), std::mem::take(&mut self.brk).then_some(self.brk_row));
        let mut next = if let Some(row) = back { Place { ord: here.ord, row } }
            else if jump.is_some() || brk.is_some() { Place { ord: jump.unwrap_or(here.ord + 1), row: brk.unwrap_or(0) } }
            else { Place { ord: here.ord, row: here.row + 1 } };
        if !self.has_row(next) && jump.is_none() && (brk.is_none() || back.is_some()) { next = Place { ord: here.ord + 1, row: 0 } }
        if next.ord != here.ord && self.song.kind == Kind::S3m { for c in &mut self.ch { c.loop_row = 0 } }
        self.at = self.wrap(next);
    }

    // ------------------------------------------------------------ notes

    fn find(&self, ins_no: u8, note: u8) -> Option<(Arc<Instrument>, u8, Option<(u16, Arc<Sample>)>)> {
        let ins = (ins_no as usize).checked_sub(1).and_then(|i| self.song.instruments.get(i))?;
        let &(real, no) = ins.map.get((note as usize).checked_sub(1)?)?;
        let s = (no as usize).checked_sub(1).and_then(|i| self.song.samples.get(i)).filter(|s| !s.left.is_empty()).map(|s| (no, s.clone()));
        Some((ins.clone(), real, s))
    }
    fn hush_voice(&mut self, v: &mut Voice) {
        self.pop[0] += v.last[0];
        self.pop[1] += v.last[1];
        v.last = [0.0; 2];
    }
    fn cut(&mut self, v: &mut Voice) {
        if v.on { self.hush_voice(v); v.on = false }
        v.gone = false;
    }
    /// A new note in this voice (IT, S3M, and by hand). False: there is nothing to play.
    fn strike(&mut self, v: &mut Voice, ins_no: u8, note: u8, pan: f32, surround: bool) -> bool {
        let Some((ins, real, Some((no, s)))) = self.find(ins_no, note) else { return false };
        if v.on { self.hush_voice(v) }
        let carry = v.on.then_some(v.env);
        v.period = self.period(real as f64, s.rate);
        v.vol = s.vol;
        let own = s.pan.or(ins.own_pan);
        (v.pan, v.surround) = (own.unwrap_or(pan), surround && own.is_none());
        (v.ins_no, v.smp_no, v.note, v.key) = (ins_no, no, real, note);
        (v.pos, v.back, v.fresh, v.on, v.struck, v.gone) = (0.0, false, true, true, true, false);
        self.reset(v, &ins, carry);
        if ins.pps != 0 { v.pan = (v.pan + (note as f32 - 1.0 - ins.ppc as f32) * ins.pps as f32 / 2.0).clamp(0.0, 256.0) }
        v.swing = ((chance(&mut self.dice) * 2.0 - 1.0) * ins.rand_vol as f32 / 100.0, (chance(&mut self.dice) * 2.0 - 1.0) * ins.rand_pan as f32 * 4.0);
        if let Some(c) = ins.cutoff { v.cutoff = c }
        if let Some(r) = ins.reso { v.reso = r }
        v.sample = Some(s);
        v.ins = Some(ins);
        v.ins_fade = if self.song.kind == Kind::Xm { v.ins.as_ref().map_or(0.0, |i| i.fade) } else { 0.0 };
        (v.out_vol, v.out_period) = (v.vol, v.period);
        true
    }
    /// Curves, fading and the trembling of the sample begin anew.
    fn reset(&self, v: &mut Voice, ins: &Instrument, carry: Option<[EnvAt; 3]>) {
        for (i, e) in [&ins.vol, &ins.pan, &ins.pitch].into_iter().enumerate() {
            v.env[i] = match carry { Some(c) if e.carry => c[i], _ => EnvAt { on: e.on, value: if i == 0 { 1.0 } else { 0.5 }, ..Default::default() } };
        }
        (v.off, v.was_off, v.fading, v.fade) = (false, false, false, 1.0);
        (v.vib_pos, v.vib_depth) = (0, 0.0);
    }
    fn key_off(&self, v: &mut Voice) {
        v.off = true;
        let Some(ins) = &v.ins else { return };
        if self.song.kind == Kind::Xm {
            if v.env[0].on {
                let e = &mut v.env[0];
                if let Some(p) = ins.vol.points.get(e.point) { e.tick = e.tick.min(p.0 as i32 - 1) }
            } else { (v.vol, v.out_vol) = (0.0, 0.0) }
        } else {
            if !v.env[0].on || ins.vol.looped.is_some() { v.fading = true }
            if let Some(s) = &v.sample && s.held.on && !s.looped.ping { v.back = false }
        }
    }

    /// What becomes of the old note when a new one comes in the same channel.
    fn pass_on(&mut self, c: usize, note: u8, ins_no: u8) {
        if self.song.kind != Kind::It || self.song.plain { return }
        let smp = self.find(ins_no, note).and_then(|f| f.2).map_or(0, |s| s.0);
        for i in 0..self.behind.len() + 1 {
            let back = i < self.behind.len();
            let mut v = std::mem::take(if back { &mut self.behind[i] } else { &mut self.v[c] });
            if v.ch == c && v.on && v.hold == 0 && v.ins_no == ins_no && let Some(o) = v.ins.clone() {
                let twin = match o.dct { 1 => v.key == note, 2 => v.smp_no == smp, 3 => true, _ => false };
                if twin { match o.dca { 0 => self.cut(&mut v), 1 => self.key_off(&mut v), _ => v.fading = true } }
            }
            if back { self.behind[i] = v } else { self.v[c] = v }
        }
        let Some(nna) = self.v[c].ins.as_ref().filter(|_| self.v[c].on).map(|i| self.ch[c].nna.unwrap_or(i.nna)) else { return };
        if nna == Nna::Cut || self.v[c].fade <= 0.0 || self.behind.len() >= MOST_BEHIND { return }
        let mut old = self.v[c].clone();
        match nna { Nna::Off => self.key_off(&mut old), Nna::Fade => old.fading = true, _ => {} }
        (old.bend, old.semis, old.shake, old.pan_shake) = (0.0, 0.0, 0.0, 0.0);
        self.behind.push(old);
        // It sounds on there: here it must not leave a pop.
        self.v[c].last = [0.0; 2];
    }

    fn glides(&self, c: &Cell) -> bool {
        matches!(c.fx, 7 | 12) || (193..=202).contains(&c.vol)
    }

    /// Note, instrument and volume of a cell in S3M and IT.
    fn letter_note(&mut self, c: usize) {
        let mut cell = self.ch[c].cell.0;
        let it = self.song.kind == Kind::It;
        let (plain, old, compat) = (self.song.plain, self.song.old_effects, self.song.own_glide);
        let mut glide = self.glides(&cell);
        let mut v = std::mem::take(&mut self.v[c]);
        if cell.ins > 0 { self.ch[c].ins = cell.ins; self.ch[c].start = 0 }
        let ins_no = self.ch[c].ins;
        let again = if old { compat || !glide } else { compat && glide };
        if cell.ins > 0 && cell.note == NONE {
            let last = self.ch[c].last_note;
            let f = self.find(ins_no, last);
            if !it {
                if let Some((_, _, Some((_, s)))) = f { v.vol = s.vol }
            } else if self.ch[c].ended {
                if let Some((_, _, Some((_, s)))) = f { v.vol = s.vol }
            } else if let Some((i, _, Some((no, s)))) = f {
                if !v.on || if plain { v.smp_no != no } else { v.ins_no != ins_no } {
                    cell.note = last;
                    glide &= v.on;
                } else {
                    v.vol = s.vol;
                    if again { self.reset(&mut v, &i, None) }
                }
            } else if plain { self.cut(&mut v) }
        }
        match cell.note {
            NONE => {}
            OFF => {
                let f = if cell.ins > 0 { self.find(ins_no, self.ch[c].last_note) } else { None };
                if let Some((i, _, Some((_, s)))) = f {
                    v.vol = s.vol;
                    if old { self.reset(&mut v, &i, None); v.ins = Some(i) }
                    self.key_off(&mut v);
                    if old { v.fading = false }
                } else { self.key_off(&mut v) }
                self.ch[c].ended = true;
            }
            CUT => {
                if it && cell.ins > 0 && let Some((_, _, Some((_, s)))) = self.find(ins_no, self.ch[c].last_note) { v.vol = s.vol }
                self.cut(&mut v);
                self.ch[c].ended = true;
            }
            FADE => { if !plain { v.fading = true } self.ch[c].ended = true }
            note => {
                let f = self.find(ins_no, note);
                (self.ch[c].last_note, self.ch[c].ended) = (note, false);
                match f {
                    Some((i, real, Some((no, s)))) if glide && v.on && v.fade > 0.0 => {
                        // Without an instrument number the old sound goes on.
                        let other = v.smp_no != no && cell.ins > 0;
                        if it && !compat && other {
                            // The new sound takes over at once, at the height of the old one.
                            self.hush_voice(&mut v);
                            (v.pos, v.back, v.fresh) = (0.0, false, true);
                            (v.sample, v.smp_no) = (Some(s.clone()), no);
                            if plain { v.struck = true }
                        }
                        if it && v.ins_no != ins_no && !compat { (v.ins, v.ins_no) = (Some(i.clone()), ins_no); self.ch[c].nna = None; if !again { for (k, e) in [&i.vol, &i.pan, &i.pitch].into_iter().enumerate() { v.env[k].on = e.on } } }
                        if cell.ins > 0 {
                            v.vol = s.vol;
                            if it && again { let (off, fading) = (v.off, v.fading); let i = v.ins.clone().unwrap(); self.reset(&mut v, &i, None); if !compat { (v.off, v.fading) = (off, fading) } }
                        }
                        if compat && it { (v.off, v.fading) = (false, false) }
                        let rate = v.sample.as_ref().map_or(8363.0, |s| s.rate);
                        self.ch[c].target = self.period(real as f64, rate);
                        v.key = note;
                    }
                    Some((_, _, Some(_))) => {
                        let vol = v.vol;
                        self.v[c] = v;
                        self.pass_on(c, note, ins_no);
                        v = std::mem::take(&mut self.v[c]);
                        let (pan, sur) = (self.ch[c].pan, self.ch[c].surround);
                        self.strike(&mut v, ins_no, note, pan, sur);
                        let m = &mut self.ch[c];
                        if cell.ins == 0 { v.vol = vol; if !it { v.pos = m.start as f64 } }
                        (m.target, m.nna, m.panb.hold) = (0.0, None, 128);
                        for w in [&mut m.vib, &mut m.trem] { if w.kind < 4 { w.pos = 0 } }
                        if !it { m.retrig = 0 }
                    }
                    // Scream Tracker: a glide to a sound that is missing goes on with the old one.
                    _ if !it && glide && v.on => { let rate = v.sample.as_ref().map_or(8363.0, |s| s.rate); self.ch[c].target = self.period(note as f64, rate); v.key = note }
                    _ => if plain || !it { self.cut(&mut v) },
                }
            }
        }
        v.ch = c;
        self.v[c] = v;
        self.letter_column(c, 0);
    }

    fn slide_by(&mut self, c: usize, up: f64) {
        let linear = self.song.linear;
        let s3m = self.song.kind == Kind::S3m;
        let v = &mut self.v[c];
        if !v.on { return }
        v.period -= up;
        if s3m { if v.period <= 0.0 { v.on = false; self.pop[0] += v.last[0]; self.pop[1] += v.last[1]; v.last = [0.0; 2] } v.period = v.period.min(131068.0) } else if !linear && v.period < 1.0 { v.on = false }
    }
    fn add_vol(&mut self, c: usize, by: f32) {
        self.v[c].vol = (self.v[c].vol + by).clamp(0.0, 64.0);
    }

    // ------------------------------------------------------------ S3M and IT: the volume column

    fn letter_column(&mut self, c: usize, t: u32) {
        let vol = self.ch[c].cell.0.vol;
        if vol == NO_VOL { return }
        let first = t == 0;
        if vol <= 64 { if first { self.v[c].vol = vol as f32 } return }
        let y = (vol - 65) % 10;
        match vol {
            128..=192 => if first { self.set_pan(c, (vol - 128) as f32 * 4.0) },
            65..=104 => {
                let m = &mut self.ch[c].mem[30];
                if first && y > 0 { *m = y as u8 }
                let d = *m as f32;
                match (vol - 65) / 10 { 0 if first => self.add_vol(c, d), 1 if first => self.add_vol(c, -d), 2 if !first => self.add_vol(c, d), 3 if !first => self.add_vol(c, -d), _ => {} }
            }
            105..=124 => if !first { let p = self.ch[c].mem[5] as f64; self.slide_by(c, if vol >= 115 { p * 4.0 } else { -p * 4.0 }) },
            193..=202 => if !first { self.glide(c) },
            203..=212 => { if first && y as u8 != (203 - 65) % 10 { self.ch[c].vib.depth = (vol - 203) as u8 } self.vibrato(c, first, 1.0) }
            _ => {}
        }
    }

    // ------------------------------------------------------------ effects

    /// The last value of this command, if the row gives none.
    fn mem(&mut self, c: usize, slot: usize, par: u8) -> u8 {
        let slot = if self.song.kind == Kind::S3m { 39 } else { slot };
        let m = &mut self.ch[c];
        if par != 0 { m.mem[slot] = par }
        m.mem[slot]
    }
    /// What the row says about slides, in the order of Impulse Tracker: both columns may speak at once, and share their memory.
    fn slides_of_row(&mut self, c: usize) {
        let Cell { vol, fx, par, .. } = self.ch[c].cell.0;
        let it = self.song.kind == Kind::It;
        let shared = it && !self.song.own_glide;
        let m = &mut self.ch[c];
        let glide = |m: &mut Chan, p: u8| if p > 0 { m.glide = p as f64 * 4.0; if shared { m.mem[5] = p } };
        if fx == 7 { glide(m, par) }
        if (193..=202).contains(&vol) { glide(m, [0, 1, 4, 8, 16, 32, 64, 96, 128, 255][(vol - 193) as usize]) }
        let slide = |m: &mut Chan, p: u8| if p > 0 { m.mem[5] = p; if shared { m.glide = p as f64 * 4.0 } };
        if (105..=124).contains(&vol) { slide(m, ((vol - 65) % 10) as u8 * 4) }
        if it && matches!(fx, 5 | 6) { slide(m, par) }
    }
    fn glide(&mut self, c: usize) {
        let (to, by) = (self.ch[c].target, self.ch[c].glide);
        let v = &mut self.v[c];
        if to == 0.0 || !v.on { return }
        v.period = if v.period < to { (v.period + by).min(to) } else { (v.period - by).max(to) };
        v.step_round = self.ch[c].gliss;
        if v.period == to { self.ch[c].target = 0.0 }
    }
    fn vibrato(&mut self, c: usize, first: bool, part: f32) {
        let s = &self.song;
        let it = s.kind == Kind::It;
        let m = &mut self.ch[c];
        let go = !first || (it && !s.old_effects);
        if it && go { m.vib.pos = m.vib.pos.wrapping_add(m.vib.speed) }
        let mut w = wave(m.vib.kind, m.vib.pos, it, &mut self.dice) * m.vib.depth as f32 * part;
        // Impulse Tracker bends half as far, and the other way round; with "old effects" like the others.
        if it && !s.old_effects { w *= -0.5 }
        self.v[c].bend += w as f64 * 8.0;
        if !it && go { m.vib.pos = m.vib.pos.wrapping_add(m.vib.speed) }
    }
    fn tremolo(&mut self, c: usize, first: bool) {
        let s = &self.song;
        let it = s.kind == Kind::It;
        let m = &mut self.ch[c];
        self.v[c].shake = wave(m.trem.kind, m.trem.pos, it, &mut self.dice) * m.trem.depth as f32 * if s.kind.digits() { 4.0 } else { 2.0 };
        if !first || (it && !s.old_effects) { m.trem.pos = m.trem.pos.wrapping_add(m.trem.speed) }
    }
    fn set_pan(&mut self, c: usize, pan: f32) {
        (self.ch[c].pan, self.ch[c].surround, self.ch[c].panb.hold) = (pan, false, 128);
        (self.v[c].pan, self.v[c].surround, self.v[c].swing.1) = (pan, false, 0.0);
    }
    /// D of S3M and IT: how much to add on this tick.
    fn slide(&self, p: u8, first: bool) -> f32 {
        let (x, y) = ((p >> 4) as f32, (p & 15) as f32);
        let it = self.song.kind == Kind::It;
        if y == 15.0 && x > 0.0 { if first { x } else { 0.0 } }
        else if x == 15.0 && y > 0.0 { if first { -y } else { 0.0 } }
        else if first && !self.song.fast_slides && y != 15.0 && x != 15.0 { 0.0 }
        else if y > 0.0 { if it && x > 0.0 { 0.0 } else { -y } }
        else { x }
    }
    fn letter_retrig(&mut self, c: usize, p: u8, t: u32) {
        let every = (p & 15).max(1);
        let note = self.ch[c].cell.0.sounds();
        let n = &mut self.ch[c].retrig;
        let hit = if self.song.kind == Kind::It {
            if t == 0 && note { *n = every; false } else if *n <= 1 { *n = every; true } else { *n -= 1; false }
        } else {
            let hit = *n > 0 && *n % every == 0;
            *n = n.wrapping_add(1);
            hit
        };
        if !hit || !(self.v[c].on || self.v[c].gone && self.song.kind == Kind::S3m) { return }
        if !self.v[c].on { self.v[c].last = [0.0; 2]; self.v[c].on = true }
        self.v[c].vol = louder(self.v[c].vol, p >> 4);
        let mut v = std::mem::take(&mut self.v[c]);
        self.hush_voice(&mut v);
        (v.pos, v.back, v.fresh) = (if self.song.kind == Kind::S3m { self.ch[c].start as f64 } else { 0.0 }, false, true);
        self.v[c] = v;
    }
    fn letter_offset(&mut self, c: usize, to: usize) {
        let (it, old) = (self.song.kind == Kind::It, self.song.old_effects);
        let v = &mut self.v[c];
        let Some(s) = v.sample.as_ref().filter(|_| v.on) else { return };
        let end = if s.looped.on { s.looped.to } else { s.left.len() };
        if to < end { v.pos = to as f64 }
        else if it { if old { v.pos = end as f64 - 1.0 } }
        else if s.looped.on { v.pos = (s.looped.from + (to - s.looped.from) % (s.looped.to - s.looped.from)) as f64 }
        else { v.on = false }
    }
    fn letter_tremor(&mut self, c: usize, p: u8) {
        let m = &mut self.ch[c].tremor;
        let old = self.song.kind != Kind::It || self.song.old_effects;
        let (on, off) = if old { ((p >> 4) + 1, (p & 15) + 1) } else { ((p >> 4).max(1), (p & 15).max(1)) };
        if m.0 <= 1 { m.1 = !m.1; m.0 = if m.1 { on } else { off } } else { m.0 -= 1 }
        self.v[c].silent = !m.1;
    }

    fn letter_effect(&mut self, c: usize, t: u32) {
        let Cell { fx, par, .. } = self.ch[c].cell.0;
        let first = t == 0;
        let it = self.song.kind == Kind::It;
        if !it && first && par != 0 { self.ch[c].mem[39] = par }
        let new = if first { par } else { 0 };
        // Scream Tracker leaves out the first tick of the two combined slides.
        let both = !(first && self.song.st3);
        match fx {
            4 => { let p = self.mem(c, 4, new); let d = self.slide(p, first); self.add_vol(c, d) }
            5 | 6 => {
                let p = if it { self.ch[c].mem[5] } else { self.ch[c].mem[39] };
                let up = if fx == 6 { 1.0 } else { -1.0 };
                match p { 0xF0.. => if first { self.slide_by(c, up * (p & 15) as f64 * 4.0) }, 0xE0..=0xEF => if first { self.slide_by(c, up * (p & 15) as f64) }, _ => if !first { self.slide_by(c, up * p as f64 * 4.0) } }
            }
            7 => if !first { self.glide(c) },
            12 => { if !first { self.glide(c) } let p = self.mem(c, 4, new); if both { let d = self.slide(p, first); self.add_vol(c, d) } }
            8 | 21 => {
                if first {
                    let col = (204..=212).contains(&self.ch[c].cell.0.vol);
                    let w = &mut self.ch[c].vib;
                    if par >> 4 > 0 { w.speed = (par >> 4) * 4 }
                    if par & 15 > 0 && !col { w.depth = par & 15 }
                }
                self.vibrato(c, first, if fx == 21 { 0.25 } else { 1.0 })
            }
            11 => { self.vibrato(c, first, 1.0); let p = self.mem(c, 4, new); if both { let d = self.slide(p, first); self.add_vol(c, d) } }
            9 => { let p = self.mem(c, 9, new); self.letter_tremor(c, p) }
            10 => { let p = self.mem(c, 10, new); let s = match t % 3 { 0 => 0.0, 1 => (p >> 4) as f64, _ => (p & 15) as f64 };
                // Scream Tracker flickers around the note as it was written, not around where it has slid to.
                let v = &self.v[c];
                let s = match &v.sample { Some(x) if self.song.kind == Kind::S3m && v.period > 0.0 => s + 12.0 * (v.period / self.period(v.note as f64, x.rate)).log2(), _ => s };
                self.v[c].semis = s; self.ch[c].arp = s }
            13 if first && par <= 64 => self.ch[c].cvol = par as f32,
            14 => { let p = self.mem(c, 14, new); let d = self.slide(p, first); self.ch[c].cvol = (self.ch[c].cvol + d).clamp(0.0, 64.0) }
            15 if first => {
                if par > 0 { self.ch[c].mem[15] = par }
                let (p, high) = (self.ch[c].mem[15] as usize, self.ch[c].offset_high as usize);
                self.ch[c].start = p * 256;
                let cell = self.ch[c].cell.0;
                if cell.sounds() || (it && cell.ins > 0 && cell.note == NONE && !self.ch[c].ended) { self.letter_offset(c, p * 256 + high * 65536) }
            }
            16 => { let p = self.mem(c, 16, new); let d = self.slide(p, first); if d != 0.0 { let n = (self.v[c].pan - d * 4.0).clamp(0.0, 256.0); self.set_pan(c, n) } }
            17 => { let p = self.mem(c, 17, new); self.letter_retrig(c, p, t) }
            18 => { if first { let w = &mut self.ch[c].trem; if par >> 4 > 0 { w.speed = (par >> 4) * 4 } if par & 15 > 0 { w.depth = par & 15 } } self.tremolo(c, first) }
            19 => { let p = self.mem(c, 19, new); self.special(c, p, t, first) }
            20 if it => { let p = if par > 0 { par } else { self.ch[c].mem[20] }; if !first && p < 32 { self.tempo = (self.tempo + if p < 16 { -(p as f32) } else { p as f32 - 16.0 }).clamp(32.0, 255.0) } }
            22 if first => { let most = if it { 128 } else { 64 }; if par <= most { self.gvol = par as f32 / most as f32 } }
            23 => { let p = self.mem(c, 23, new); let d = self.slide(p, first); self.gvol = (self.gvol + d / if it { 128.0 } else { 64.0 }).clamp(0.0, 1.0) }
            24 if first => if it { self.set_pan(c, par as f32 * 256.0 / 255.0) } else if par <= 128 { self.set_pan(c, par as f32 * 2.0) } else if par == 0xA4 { self.v[c].surround = true; self.ch[c].surround = true },
            25 => {
                let w = &mut self.ch[c].panb;
                if first { if par >> 4 > 0 { w.speed = par >> 4 } if par & 15 > 0 { w.depth = par & 15 } }
                if w.kind & 3 == 3 {
                    // Chance: each value is kept for "speed" ticks.
                    if w.pos == 0 || w.pos >= w.speed { w.pos = 0; w.hold = ((chance(&mut self.dice) * 2.0 - 1.0) * w.depth as f32 * 8.0 + 128.0) as u8 }
                    w.pos += 1;
                } else {
                    w.hold = (wave(w.kind, w.pos, true, &mut self.dice) * w.depth as f32 * 8.0 + 128.0).clamp(0.0, 255.0) as u8;
                    w.pos = w.pos.wrapping_add(w.speed);
                }
            }
            _ => {}
        }
    }
    /// Z: a macro is a row of hexadecimal digits and letters that stand for values. Only the messages to the filter mean something here.
    fn filter_macro(&mut self, c: usize) {
        let Cell { fx, par, .. } = self.ch[c].cell.0;
        if fx != 26 || self.song.kind != Kind::It { return }
        let song = self.song.clone();
        let text = if par < 128 { song.macros.0.get(self.ch[c].macro_no as usize) } else { song.macros.1.get(par as usize - 128) };
        let Some(text) = text else { return };
        let (v, m) = (&self.v[c], &self.ch[c]);
        let loud = v.vol / 64.0 * v.sample.as_ref().map_or(1.0, |s| s.gvol / 64.0) * v.ins.as_ref().map_or(1.0, |i| i.gvol) * 128.0;
        let (mut bytes, mut half) = (vec![], None);
        for l in text.chars() {
            let whole = match l {
                'z' => par, 'c' => c as u8 & 15, 'h' => c as u8 & 127, 'n' => m.last_note.saturating_sub(1),
                'v' => loud.clamp(1.0, 127.0) as u8, 'u' => (loud * m.cvol / 64.0 * self.gvol).clamp(1.0, 127.0) as u8,
                'x' | 'y' => (v.pan / 2.0).min(127.0) as u8, 'o' => m.mem[15], 'm' => v.back as u8, 'a' | 'b' | 'p' => 0,
                l => { if let Some(d) = l.to_digit(16) { match half.take() { Some(h) => bytes.push(h << 4 | d as u8), None => half = Some(d as u8) } } continue }
            };
            if let Some(h) = half.take() { bytes.push(h) }
            bytes.push(whole);
        }
        if let Some(h) = half { bytes.push(h) }
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i..] {
                [0xF0, 0xF0, w @ (0 | 1), x, ..] => { if x < 128 { if w == 0 { self.v[c].cutoff = x } else { self.v[c].reso = x } } i += 4 }
                [0xFA | 0xFC | 0xFF, ..] => { for v in &mut self.v { (v.cutoff, v.reso) = (127, 0) } i += 1 }
                _ => i += 1,
            }
        }
    }
    fn special(&mut self, c: usize, p: u8, t: u32, first: bool) {
        let y = p & 15;
        let it = self.song.kind == Kind::It;
        match p >> 4 {
            1 if first => self.ch[c].gliss = y > 0,
            3 if first && (y < 4 || !it) => self.ch[c].vib.kind = y,
            4 if first && (y < 4 || !it) => self.ch[c].trem.kind = y,
            5 if first && it && y < 4 => { self.ch[c].panb.kind = y; self.ch[c].panb.pos = 0 }
            7 if first && it => match y {
                0..=2 => for i in 0..self.behind.len() {
                    if self.behind[i].ch == c && self.behind[i].hold == 0 { let mut v = std::mem::take(&mut self.behind[i]); match y { 0 => self.cut(&mut v), 1 => self.key_off(&mut v), _ => v.fading = true } self.behind[i] = v }
                },
                3..=6 => self.ch[c].nna = Some([Nna::Cut, Nna::Continue, Nna::Off, Nna::Fade][y as usize - 3]),
                // The curve stands still, or goes on.
                7..=12 => self.v[c].env[(y as usize - 7) / 2].still = y % 2 == 1,
                _ => {}
            },
            8 if first => self.set_pan(c, y as f32 * 256.0 / 15.0),
            9 if first && y < 2 => { self.ch[c].surround = y == 1; self.v[c].surround = y == 1 }
            0xA if first && it => self.ch[c].offset_high = y,
            0xC if t == y.max(1) as u32 && (it || y > 0) => {
                let cell = self.ch[c].cell.0;
                if !(it && cell.sounds() && self.glides(&cell) && !self.again) { let mut v = std::mem::take(&mut self.v[c]); self.cut(&mut v); self.v[c] = v }
            }
            0xF if first && it => self.ch[c].macro_no = y,
            _ => {}
        }
    }
    /// The tick on which a note comes late, if it does.
    fn delay_of(&self, c: usize) -> Option<u32> {
        let Cell { fx, par, .. } = self.ch[c].cell.0;
        let it = self.song.kind == Kind::It;
        let p = if fx != 19 { 0 } else if par > 0 { par } else if it { self.ch[c].mem[19] } else { self.ch[c].mem[39] };
        (p >> 4 == 0xD).then_some(if it { (p as u32 & 15).max(1) } else { p as u32 & 15 }).filter(|d| *d > 0)
    }

    fn letter_tick(&mut self) {
        for v in &mut self.v { (v.bend, v.semis, v.shake, v.silent, v.step_round) = (0.0, 0.0, 0.0, false, false) }
        let len = (self.speed + self.more).max(1);
        if self.tick >= len {
            if self.delay > 0 { self.delay -= 1; self.again = true } else { self.letter_next(); self.again = false }
            self.tick = 0;
        }
        if self.tick == 0 && !self.again { self.new_row() }
        let (t, len) = (self.tick, (self.speed + self.more).max(1));
        for c in 0..self.ch.len() {
            let (fx, sounds) = (self.ch[c].cell.0.fx, self.ch[c].cell.0.sounds());
            if t == 0 {
                // Right after a chord flicker, Scream Tracker slides on from the note that sounded last.
                let arp = std::mem::take(&mut self.ch[c].arp);
                if self.song.kind == Kind::S3m && arp != 0.0 && !sounds && matches!(fx, 5 | 6) { self.v[c].period = self.semis(self.v[c].period, arp) }
            }
            if t == 0 && !self.again { self.slides_of_row(c) }
            match self.delay_of(c) {
                Some(d) => {
                    if t == 0 && self.ch[c].cell.0.ins > 0 { self.ch[c].ins = self.ch[c].cell.0.ins; self.ch[c].start = 0 }
                    if t == d && d < len { self.letter_note(c) } else if t > d { self.letter_column(c, t) }
                }
                None => {
                    if t == 0 && !self.again { self.letter_note(c); self.filter_macro(c) } else if t > 0 { self.letter_column(c, t) }
                    self.letter_effect(c, t);
                }
            }
        }
        self.tick += 1;
    }

    // ------------------------------------------------------------ MOD, as ProTracker and the chip of the Amiga do it

    /// The height of a note with the fine tuning this channel has now.
    fn mod_period(&self, c: usize, note: u8) -> f64 {
        let s = self.ch[c].sample.as_ref().or(self.v[c].sample.as_ref());
        let rate = s.map_or(8287.14, |s| s.rate);
        let fine = s.map_or(0, |s| s.fine);
        self.period(note as f64, rate * 2f64.powf((self.ch[c].fine.unwrap_or(fine) - fine) as f64 / 1536.0))
    }
    fn mod_strike(&mut self, c: usize) {
        let Some(s) = self.ch[c].sample.clone() else { return };
        let mut v = std::mem::take(&mut self.v[c]);
        if v.on { self.hush_voice(&mut v) }
        v.on = !s.left.is_empty();
        (v.pos, v.fresh, v.back, v.next) = (self.ch[c].start.min(s.left.len()) as f64, true, false, None);
        (v.ins_no, v.smp_no) = (self.ch[c].ins, self.ch[c].ins as u16);
        v.ins = self.song.instruments.get(self.ch[c].ins as usize - 1).cloned();
        (v.fade, v.pan, v.note) = (1.0, self.ch[c].pan, self.ch[c].last_note);
        v.sample = Some(s);
        self.v[c] = v;
    }
    fn mod_row(&mut self, c: usize) {
        let cell = self.ch[c].cell.0;
        let Cell { fx, par, .. } = cell;
        let (x, y) = (par >> 4, par & 15);
        let amiga = self.song.amiga;
        let late = self.ch[c].late.take();
        if let Some(p) = late && !cell.sounds() { self.v[c].period = p }
        let other = cell.ins > 0 && cell.ins != self.ch[c].ins;
        if cell.ins > 0 && let Some(s) = self.song.samples.get(cell.ins as usize - 1).cloned() {
            self.v[c].vol = s.vol;
            let m = &mut self.ch[c];
            (m.ins, m.start, m.fine) = (cell.ins, 0, None);
            m.sample = Some(s.clone());
            // Without a new note the chip goes over to the new sound when it has played the old one to its end.
            let v = &mut self.v[c];
            if amiga { if v.sample.is_some() { if v.on { v.next = Some(s) } else if s.looped.on { (v.pos, v.on, v.fresh, v.sample) = (s.looped.from as f64, true, true, Some(s)) } } }
            else if other && v.on && !cell.sounds() && !s.left.is_empty() { if v.pos >= s.left.len() as f64 { v.pos = 0.0 } v.sample = Some(s) }
        }
        if fx == 0xE && x == 5 { self.ch[c].fine = Some(((y << 4) as i8) as i32) }
        if fx == 9 && par > 0 { self.ch[c].mem[9] = par }
        let off = self.ch[c].mem[9] as usize * 256;
        if cell.sounds() {
            let p = self.mod_period(c, cell.note);
            if matches!(fx, 3 | 5) {
                self.ch[c].target = if p == self.v[c].period { 0.0 } else { p };
                self.ch[c].last_note = cell.note;
            } else {
                self.ch[c].last_note = cell.note;
                for w in { let m = &mut self.ch[c]; [&mut m.vib, &mut m.trem] } { if w.kind < 4 { w.pos = 0 } }
                if fx == 0xE && x == 0xD && y > 0 { self.ch[c].late = Some(p) } else {
                    self.v[c].period = p;
                    if !amiga { self.ch[c].start = 0 }
                    if fx == 9 { self.ch[c].start += off }
                    self.mod_strike(c);
                    if !amiga && self.ch[c].start >= self.ch[c].sample.as_ref().map_or(0, |s| s.left.len()) && fx == 9 { self.v[c].on = self.v[c].sample.as_ref().is_some_and(|s| s.looped.on) }
                }
            }
        }
        if cell.vol <= 64 { self.v[c].vol = cell.vol as f32 }
        if fx == 9 && amiga { self.ch[c].start += off }
        match fx {
            3 => if par > 0 { self.ch[c].glide = par as f64 * 4.0 },
            4 => { let w = &mut self.ch[c].vib; if x > 0 { w.speed = x * 4 } if y > 0 { w.depth = y } }
            7 => { let w = &mut self.ch[c].trem; if x > 0 { w.speed = x * 4 } if y > 0 { w.depth = y } }
            8 if !amiga => self.set_pan(c, par as f32),
            0xC => self.v[c].vol = par.min(64) as f32,
            0xE => self.mod_extra(c, x, y, 0),
            _ => {}
        }
    }
    fn mod_slide(&mut self, c: usize, up: f64) {
        let p = self.v[c].period - up;
        let s = self.ch[c].sample.as_ref().map_or(8287.14, |s| s.rate);
        self.v[c].period = if self.song.amiga { p.clamp(self.period(84.0, s), self.period(49.0, s)) } else { p.clamp(1.0, 60000.0) };
    }
    fn mod_extra(&mut self, c: usize, x: u8, y: u8, t: u32) {
        let first = t == 0;
        match x {
            1 if first => self.mod_slide(c, y as f64 * 4.0),
            2 if first => self.mod_slide(c, -(y as f64) * 4.0),
            3 if first => self.ch[c].gliss = y > 0,
            4 if first => self.ch[c].vib.kind = y,
            7 if first => self.ch[c].trem.kind = y,
            8 if first && !self.song.amiga => self.set_pan(c, y as f32 * 17.0),
            9 if y > 0 && t.is_multiple_of(y as u32) && !(first && self.ch[c].cell.0.sounds()) => self.mod_strike(c),
            0xA if first => self.add_vol(c, y as f32),
            0xB if first => self.add_vol(c, -(y as f32)),
            0xC if t == y as u32 => self.v[c].vol = 0.0,
            0xD if t == y as u32 && y > 0 && self.ch[c].cell.0.sounds() => {
                self.v[c].period = self.mod_period(c, self.ch[c].cell.0.note);
                self.ch[c].late = None;
                if !self.song.amiga { self.ch[c].start = 0 }
                self.mod_strike(c);
            }
            _ => {}
        }
    }
    /// Ticks between the rows; also the first tick when a row is repeated.
    fn mod_on(&mut self, c: usize, t: u32) {
        let Cell { fx, par, .. } = self.ch[c].cell.0;
        let slide = if par >> 4 > 0 { (par >> 4) as f32 } else { -((par & 15) as f32) };
        match fx {
            0 if par > 0 => {
                let n = match t % 3 { 0 => 0, 1 => par >> 4, _ => par & 15 } as f64;
                self.v[c].semis = n;
                if self.song.amiga && n > 0.0 {
                    // The table of the Amiga has 36 notes; behind it comes silence, and then the first one again.
                    let low = self.mod_period(c, 49);
                    let i = ((low / self.v[c].period).log2() * 12.0).round() + n;
                    if i == 36.0 { self.v[c].silent = true } else if i > 36.0 { self.v[c].semis = n - 37.0 }
                    else if i > 0.0 { let to = self.mod_period(c, 49 + i as u8); self.v[c].semis = 12.0 * (self.v[c].period / to).log2() }
                }
            }
            1 => self.mod_slide(c, par as f64 * 4.0),
            2 => self.mod_slide(c, -(par as f64) * 4.0),
            3 => self.glide(c),
            4 => self.vibrato(c, false, 1.0),
            5 => { self.glide(c); self.add_vol(c, slide) }
            6 => { self.vibrato(c, false, 1.0); self.add_vol(c, slide) }
            7 => self.tremolo(c, false),
            0xA => self.add_vol(c, slide),
            0xE => self.mod_extra(c, par >> 4, par & 15, t),
            _ => {}
        }
    }
    fn mod_tick(&mut self) {
        if let Some(t) = self.tempo_next.take() { self.tempo = t }
        for v in &mut self.v { (v.bend, v.semis, v.shake, v.silent, v.step_round) = (0.0, 0.0, 0.0, false, false) }
        if self.tick >= self.speed { self.digit_next(); self.tick = 0 }
        if self.tick == 0 && self.del2 == 0 {
            self.new_row();
            for c in 0..self.ch.len() { self.mod_row(c) }
        } else {
            for c in 0..self.ch.len() { self.mod_on(c, self.tick) }
        }
        self.tick += 1;
    }

    // ------------------------------------------------------------ XM, as FastTracker 2 does it

    /// The nearest half tone to a height, by the tuning of this voice, and some half tones above it.
    fn round_to_note(&self, v: &Voice, period: f64, up: f64) -> f64 {
        let base = self.period(MIDDLE as f64, v.rate);
        let n = if self.song.linear { (base - period) / 64.0 } else { (base / period.max(1.0)).log2() * 12.0 };
        // The highest note of all is B-7 without fine tuning.
        self.semis(base, (n + 1e-6).round() + up).max(self.period(108.0, 8363.0))
    }
    fn xm_strike(&mut self, c: usize, note: u8, fx: u8, par: u8) {
        let mut v = std::mem::take(&mut self.v[c]);
        self.xm_strike_voice(c, &mut v, note, fx, par);
        self.v[c] = v;
    }
    fn xm_strike_voice(&mut self, c: usize, v: &mut Voice, mut note: u8, fx: u8, par: u8) {
        if note > TOP { self.key_off(v); return }
        if note == NONE { note = self.ch[c].last_note }
        if note == NONE { return }
        self.ch[c].last_note = note;
        let Some((ins, _, s)) = self.find(self.ch[c].ins, note) else { self.cut(v); return };
        v.ins = Some(ins);
        let Some((no, s)) = s else { self.cut(v); return };
        let steady = s.fine & !7;
        let rel = (12.0 * (s.rate / 8363.0).log2() - steady as f64 / 128.0).round() as i32;
        if !(0..120).contains(&(note as i32 - 13 + rel)) { return }
        if v.on { self.hush_voice(v) }
        let m = &mut self.ch[c];
        (m.old_vol, m.old_pan) = (s.vol, s.pan.unwrap_or(128.0));
        v.rate = if fx == 0xE && par >> 4 == 5 { s.rate * 2f64.powf(((par & 15) as i32 * 16 - 128 - steady) as f64 / 1536.0) } else { s.rate };
        v.pos = 0.0;
        if fx == 9 { if par > 0 { m.mem[9] = par } v.pos = m.mem[9] as f64 * 256.0 }
        let end = if s.looped.on { s.looped.to } else { s.left.len() };
        (v.on, v.back, v.fresh) = (v.pos < end as f64, false, true);
        v.period = self.period(note as f64, v.rate);
        v.out_period = v.period;
        (v.note, v.ins_no, v.smp_no) = (note, self.ch[c].ins, no);
        v.sample = Some(s);
    }
    /// Curves and everything that trembles begin anew: what an instrument number does.
    fn xm_fresh(&mut self, c: usize) {
        let m = &mut self.ch[c];
        for w in [&mut m.vib, &mut m.trem] { if w.kind < 4 { w.pos = 0 } }
        (m.retrig, m.tremor) = (0, (0, false));
        let mut v = std::mem::take(&mut self.v[c]);
        if let Some(i) = v.ins.clone() {
            self.reset(&mut v, &i, None);
            v.ins_fade = i.fade;
        }
        self.v[c] = v;
    }
    fn xm_loud(&mut self, c: usize) {
        let m = &self.ch[c];
        let v = &mut self.v[c];
        (v.vol, v.out_vol, v.pan) = (m.old_vol, m.old_vol, m.old_pan);
    }
    fn xm_vol(&mut self, c: usize, to: f32) {
        let v = &mut self.v[c];
        v.vol = to.clamp(0.0, 64.0);
        v.out_vol = v.vol;
    }
    fn xm_off(&mut self, c: usize) {
        let mut v = std::mem::take(&mut self.v[c]);
        self.key_off(&mut v);
        self.v[c] = v;
    }
    fn xm_row(&mut self, c: usize) {
        let cell = self.ch[c].cell.0;
        let Cell { note, ins, fx, par, .. } = cell;
        let column = if cell.vol <= 64 { cell.vol as u8 + 16 } else if cell.vol < 256 { cell.vol as u8 } else { 0 };
        let (pf, pp) = std::mem::replace(&mut self.ch[c].before, (fx, par));
        if (pf == 0 && pp > 0) || (matches!(pf, 4 | 6) && !matches!(fx, 4 | 6)) { self.v[c].out_period = self.v[c].period }
        if ins > 0 { self.ch[c].ins = ins }
        // A late note: nothing at all happens now.
        if fx == 0xE && par > 0xD0 && par < 0xE0 { return }
        let off = note > TOP;
        if !(fx == 0xE && par == 0x90) {
            if column >= 0xF0 || matches!(fx, 3 | 5) {
                if column >= 0xF0 { if column > 0xF0 { self.ch[c].glide = (column & 15) as f64 * 64.0 } } else if fx == 3 && par > 0 { self.ch[c].glide = par as f64 * 4.0 }
                if off { self.xm_off(c) } else if note != NONE {
                    let (to, now) = (self.period(note as f64, self.v[c].rate.max(1.0)), self.v[c].period);
                    (self.ch[c].target, self.ch[c].way) = (to, if to == now { 0 } else if to > now { 1 } else { 2 });
                }
                if ins > 0 { self.xm_loud(c); if !off { self.xm_fresh(c) } }
                self.xm_zero(c, column);
                return;
            }
            if fx == 20 && par == 0 { self.xm_off(c); if ins > 0 { self.xm_loud(c) } self.xm_zero(c, column); return }
            if note == NONE { if ins > 0 { self.xm_loud(c); self.xm_fresh(c) } self.xm_zero(c, column); return }
        }
        self.xm_strike(c, note, fx, par);
        if ins > 0 { self.xm_loud(c); if !off { self.xm_fresh(c) } }
        self.xm_zero(c, column);
    }
    /// The effects of the first tick.
    fn xm_zero(&mut self, c: usize, column: u8) {
        let Cell { fx, par, .. } = self.ch[c].cell.0;
        let (x, y) = (par >> 4, par & 15);
        let cy = (column & 15) as f32;
        match column >> 4 {
            1..=5 => self.xm_vol(c, column.min(0x50) as f32 - 16.0),
            8 => self.xm_vol(c, self.v[c].vol - cy),
            9 => self.xm_vol(c, self.v[c].vol + cy),
            0xA => if cy > 0.0 { self.ch[c].vib.speed = (column & 15) * 4 },
            0xC => self.v[c].pan = cy * 16.0,
            _ => {}
        }
        let keep = |m: &mut Chan, slot: usize, p: u8| { if p > 0 { m.mem[slot] = p } m.mem[slot] as f64 };
        match fx {
            8 => self.v[c].pan = par as f32,
            0xC => self.xm_vol(c, par as f32),
            0xE => match x {
                1 => { let p = keep(&mut self.ch[c], 17, y); self.xm_slide(c, p * 4.0) }
                2 => { let p = keep(&mut self.ch[c], 18, y); self.xm_slide(c, -p * 4.0) }
                3 => self.ch[c].gliss = y > 0,
                4 => self.ch[c].vib.kind = y,
                7 => self.ch[c].trem.kind = y,
                8 => self.v[c].pan = y as f32 * 17.0,
                0xA => { let p = keep(&mut self.ch[c], 26, y); self.xm_vol(c, self.v[c].vol + p as f32) }
                0xB => { let p = keep(&mut self.ch[c], 27, y); self.xm_vol(c, self.v[c].vol - p as f32) }
                0xC if y == 0 => self.xm_vol(c, 0.0),
                _ => {}
            },
            16 => self.gvol = par.min(64) as f32 / 64.0,
            21 => if let Some(i) = self.v[c].ins.clone() {
                let set = |e: &Env, at: &mut EnvAt| {
                    at.tick = par as i32 - 1;
                    at.begun = true;
                    at.point = e.points.iter().position(|p| p.0 as i32 > at.tick).unwrap_or(e.points.len().saturating_sub(1));
                    if at.point > 0 {
                        let (a, b) = (e.points[at.point - 1], e.points[at.point]);
                        at.slope = (b.1 - a.1) / (b.0 - a.0).max(1) as f32;
                        at.value = a.1 + at.slope * (at.tick - a.0 as i32).clamp(0, b.0 as i32 - a.0 as i32) as f32;
                        if at.tick >= b.0 as i32 { at.slope = 0.0 }
                    }
                };
                if i.vol.on { set(&i.vol, &mut self.v[c].env[0]) }
                // The curve of the sides follows only if the one of the loudness waits somewhere. So did the original.
                if i.vol.held.is_some() && i.pan.on { set(&i.pan, &mut self.v[c].env[1]) }
            },
            27 => {
                let m = &mut self.ch[c].mem[28];
                if y > 0 { *m = *m & 0xF0 | y }
                if x > 0 { *m = *m & 15 | x << 4 }
                if column == 0 { self.xm_retrig(c, column) }
            }
            33 => match x { 1 => { let p = keep(&mut self.ch[c], 33, y); self.xm_slide(c, p) } 2 => { let p = keep(&mut self.ch[c], 34, y); self.xm_slide(c, -p) } _ => {} },
            _ => {}
        }
    }
    fn xm_slide(&mut self, c: usize, up: f64) {
        let v = &mut self.v[c];
        v.period = (v.period - up).clamp(1.0, 31999.0);
        v.out_period = v.period;
    }
    fn xm_retrig(&mut self, c: usize, column: u8) {
        let p = self.ch[c].mem[28];
        self.ch[c].retrig += 1;
        if self.ch[c].retrig < p & 15 { return }
        self.ch[c].retrig = 0;
        let vol = louder(self.v[c].vol, p >> 4);
        self.xm_vol(c, if (0x10..=0x50).contains(&column) { column as f32 - 16.0 } else { vol });
        if column >> 4 == 0xC { self.v[c].pan = (column & 15) as f32 * 16.0 }
        self.xm_strike(c, NONE, 0, 0);
    }
    fn xm_glide(&mut self, c: usize) {
        let (to, by, way) = (self.ch[c].target, self.ch[c].glide, self.ch[c].way);
        let mut v = std::mem::take(&mut self.v[c]);
        if way != 0 {
            v.period += if way == 2 { -by } else { by };
            if if way == 2 { v.period <= to } else { v.period >= to } { v.period = to; self.ch[c].way = 1 }
            v.out_period = if self.ch[c].gliss { self.round_to_note(&v, v.period, 0.0) } else { v.period };
        }
        self.v[c] = v;
    }
    fn xm_vibrato(&mut self, c: usize) {
        let m = &mut self.ch[c].vib;
        let w = wave(m.kind, m.pos, false, &mut 1) * if m.kind & 3 == 1 { -1.0 } else { 1.0 };
        // Chance does not exist there: the fourth kind is the third.
        let w = if m.kind & 3 == 3 { if m.pos < 128 { 1.0 } else { -1.0 } } else { w };
        self.v[c].out_period = self.v[c].period + (w * m.depth as f32 * 8.0) as f64;
        m.pos = m.pos.wrapping_add(m.speed);
    }
    fn xm_fade(&mut self, c: usize, par: u8) {
        if par > 0 { self.ch[c].mem[10] = par }
        let p = self.ch[c].mem[10];
        self.xm_vol(c, self.v[c].vol + if p >> 4 > 0 { (p >> 4) as f32 } else { -((p & 15) as f32) });
    }
    /// All ticks but the first of a row; `t` counts from it.
    fn xm_on(&mut self, c: usize, t: u32) {
        let cell = self.ch[c].cell.0;
        let Cell { note, ins, fx, par, .. } = cell;
        let column = if cell.vol <= 64 { cell.vol as u8 + 16 } else if cell.vol < 256 { cell.vol as u8 } else { 0 };
        let (x, y) = (par >> 4, par & 15);
        let cy = (column & 15) as f32;
        match column >> 4 {
            6 => self.xm_vol(c, self.v[c].vol - cy),
            7 => self.xm_vol(c, self.v[c].vol + cy),
            0xB => { if cy > 0.0 { self.ch[c].vib.depth = column & 15 } self.xm_vibrato(c) }
            0xD => self.v[c].pan = if cy == 0.0 { 0.0 } else { (self.v[c].pan - cy).max(0.0) },
            0xE => self.v[c].pan = (self.v[c].pan + cy).min(255.0),
            0xF => self.xm_glide(c),
            _ => {}
        }
        let keep = |m: &mut Chan, slot: usize| { if par > 0 { m.mem[slot] = par } m.mem[slot] };
        match fx {
            0 if par > 0 => {
                let left = self.speed.saturating_sub(t);
                let k = if left >= 16 { if left == 16 { 0 } else { 2 } } else { left % 3 };
                let v = &self.v[c];
                self.v[c].out_period = match k { 0 => v.period, k => self.round_to_note(v, v.period, if k == 1 { x } else { y } as f64) };
            }
            1 => { let p = keep(&mut self.ch[c], 1); self.xm_slide(c, p as f64 * 4.0) }
            2 => { let p = keep(&mut self.ch[c], 2); self.xm_slide(c, -(p as f64) * 4.0) }
            3 => self.xm_glide(c),
            4 => { let w = &mut self.ch[c].vib; if x > 0 { w.speed = x * 4 } if y > 0 { w.depth = y } self.xm_vibrato(c) }
            5 => { self.xm_glide(c); self.xm_fade(c, par) }
            6 => { self.xm_vibrato(c); self.xm_fade(c, par) }
            7 => {
                let m = &mut self.ch[c];
                if x > 0 { m.trem.speed = x * 4 }
                if y > 0 { m.trem.depth = y }
                let pos = m.trem.pos;
                let half = (pos & 127) as f32 / 128.0;
                let up = match m.trem.kind & 3 {
                    0 => (half * std::f32::consts::PI).sin(),
                    // A slip of the original: this shape looks at the place of the vibrato.
                    1 => if m.vib.pos >= 128 { 1.0 - half } else { half },
                    _ => 1.0,
                } * m.trem.depth as f32 * 4.0;
                m.trem.pos = pos.wrapping_add(m.trem.speed);
                self.v[c].out_vol = (self.v[c].vol + if pos >= 128 { -up } else { up }).clamp(0.0, 64.0);
            }
            0xA => self.xm_fade(c, par),
            0xE => match x {
                9 if y > 0 && t.is_multiple_of(y as u32) => { self.xm_strike(c, NONE, 0, 0); self.xm_fresh(c) }
                0xC if t == y as u32 => self.xm_vol(c, 0.0),
                0xD if t == y as u32 && y > 0 => {
                    self.xm_strike(c, note, 0, 0);
                    if ins > 0 { self.xm_loud(c) }
                    self.xm_fresh(c);
                    if (0x10..=0x50).contains(&column) { self.xm_vol(c, column as f32 - 16.0) } else if column >> 4 == 0xC && note <= TOP { self.v[c].pan = cy * 16.0 }
                }
                _ => {}
            },
            17 => { let p = keep(&mut self.ch[c], 29); self.gvol = (self.gvol + if p >> 4 > 0 { (p >> 4) as f32 } else { -((p & 15) as f32) } / 64.0).clamp(0.0, 1.0) }
            20 if t == par as u32 => self.xm_off(c),
            25 => { let p = keep(&mut self.ch[c], 25); self.v[c].pan = (self.v[c].pan + if p >> 4 > 0 { (p >> 4) as f32 } else { -((p & 15) as f32) }).clamp(0.0, 255.0) }
            27 => self.xm_retrig(c, column),
            29 => {
                let p = keep(&mut self.ch[c], 31);
                let m = &mut self.ch[c].tremor;
                if m.0 == 0 { m.1 = !m.1; m.0 = if m.1 { p >> 4 } else { p & 15 } } else { m.0 -= 1 }
                self.v[c].out_vol = if m.1 { self.v[c].vol } else { 0.0 };
            }
            _ => {}
        }
    }
    fn xm_tick(&mut self) {
        if self.tick >= self.speed { self.digit_next(); self.tick = 0 }
        if self.tick == 0 && self.del2 == 0 {
            self.new_row();
            for c in 0..self.ch.len() { self.xm_row(c) }
        } else {
            for c in 0..self.ch.len() { self.xm_on(c, self.tick) }
        }
        self.tick += 1;
    }

    // ------------------------------------------------------------ every tick

    fn step(&mut self) {
        if self.playing { match self.song.kind { Kind::Xm => self.xm_tick(), Kind::Mod => self.mod_tick(), _ => self.letter_tick() } }
        for i in 0..self.v.len() {
            let mut v = std::mem::take(&mut self.v[i]);
            (v.ch, v.cvol) = (i, self.ch[i].cvol);
            v.pan_shake = if self.ch[i].panb.depth == 0 { 0.0 } else { self.ch[i].panb.hold as f32 - 128.0 };
            self.settle(&mut v);
            self.v[i] = v;
        }
        for i in 0..self.behind.len() {
            let mut v = std::mem::take(&mut self.behind[i]);
            if v.hold > 0 {
                v.hold -= 1;
                if v.hold == 0 {
                    // The key is let go. Sounds that would not end by themselves fade.
                    v.hold = -1;
                    self.key_off(&mut v);
                    (v.fading, v.vol, v.out_vol) = (true, v.struck_vol, v.struck_vol);
                    if v.ins.as_ref().is_none_or(|i| i.fade < 0.02) { v.ins_fade = 0.15 }
                }
            }
            self.settle(&mut v);
            self.behind[i] = v;
        }
        self.behind.retain(|v| v.on);
    }

    /// The value of a curve of IT now. It moves on before it is read; a key that is let go is noticed one tick later.
    fn curve(&self, e: &Env, at: &mut EnvAt, off: bool) -> f32 {
        let p = &e.points;
        let Some(last) = p.last() else { return 1.0 };
        if at.still { return at.value }
        if at.begun {
            at.tick += 1;
            let part = match (e.held, e.looped) { (Some(h), _) if !off => Some(h), (_, l) => l };
            if let Some((a, b)) = part && at.tick > p[b.min(p.len() - 1)].0 as i32 { at.tick = p[a.min(p.len() - 1)].0 as i32 }
            at.done = part.is_none() && at.tick >= last.0 as i32;
        }
        at.begun = true;
        at.tick = at.tick.min(65535);
        let t = at.tick.max(0) as u16;
        at.value = match p.iter().position(|x| x.0 > t) {
            Some(0) => p[0].1,
            Some(i) => { let (a, b) = (p[i - 1], p[i]); a.1 + (b.1 - a.1) * (t - a.0) as f32 / (b.0 - a.0).max(1) as f32 }
            None => last.1,
        };
        at.value
    }
    /// The same for XM, point by point.
    fn xm_curve(&self, e: &Env, at: &mut EnvAt, held: bool) -> f32 {
        let p = &e.points;
        if !at.begun { (at.begun, at.tick, at.point) = (true, -1, 0) }
        at.tick = (at.tick + 1).min(65535);
        let mut i = at.point;
        let mut on = false;
        if p.get(i).is_some_and(|x| x.0 as i32 == at.tick) {
            at.value = p[i].1;
            if let Some((a, b)) = e.looped && i == b && (held || e.held.is_none_or(|h| h.0 != b)) { i = a; at.tick = p[a].0 as i32; at.value = p[a].1 }
            at.slope = 0.0;
            // It waits here as long as the key is held.
            if i + 1 < p.len() && !(held && e.held.is_some_and(|h| h.0 == i)) {
                at.point = i + 1;
                let (a, b) = (p[i], p[i + 1]);
                if b.0 > a.0 { at.slope = (b.1 - a.1) / (b.0 - a.0) as f32; on = true }
            }
        }
        if !on { at.value = (at.value + at.slope).clamp(0.0, 1.0) }
        at.value
    }

    /// Loudness, sides, height and filter of a voice for this tick.
    fn settle(&mut self, v: &mut Voice) {
        let (Some(s), Some(ins)) = (v.sample.clone(), v.ins.clone()) else { return };
        let song = self.song.clone();
        let (it, xm) = (song.kind == Kind::It, song.kind == Kind::Xm);
        // FastTracker 2 lets the curves run on even when the sound is over.
        if !v.on && !xm { return }
        if xm && v.off && v.hold >= 0 { v.fade = (v.fade - v.ins_fade).max(0.0) }
        let mut env = 1.0;
        if v.env[0].on {
            env = if xm { self.xm_curve(&ins.vol, &mut v.env[0], !v.off) } else { self.curve(&ins.vol, &mut v.env[0], v.was_off) };
            if it && v.env[0].done {
                if env == 0.0 { self.cut(v); return }
                v.fading = true;
            }
        }
        let mut pan = v.pan + v.pan_shake + v.swing.1;
        if v.env[1].on {
            let e = if xm { self.xm_curve(&ins.pan, &mut v.env[1], !v.off) } else { self.curve(&ins.pan, &mut v.env[1], v.was_off) } * 2.0 - 1.0;
            pan += e * (128.0 - (v.pan - 128.0).abs()).max(0.0);
        }
        let mut period = if xm { v.out_period } else { v.period };
        if v.step_round {
            // To the nearest half tone, by the tuning of this sound.
            let base = self.period(MIDDLE as f64, s.rate);
            let n = if song.linear { (base - period) / 64.0 } else { (base / period.max(1.0)).log2() * 12.0 };
            period = self.semis(base, (n + 1e-6).round());
        }
        if v.semis != 0.0 { period = self.semis(period, v.semis) }
        period += v.bend;
        let mut bright = 1.0;
        if v.env[2].on {
            let e = self.curve(&ins.pitch, &mut v.env[2], v.was_off) * 2.0 - 1.0;
            if ins.filter { bright = (e + 1.0) / 2.0 } else { period = self.semis(period, e as f64 * 16.0) }
        }
        let [kind, sweep, depth, rate] = s.vib;
        if depth > 0 && rate > 0 {
            v.vib_pos = v.vib_pos.wrapping_add(rate);
            if it {
                v.vib_depth = (v.vib_depth + sweep as f32 / 256.0).min(depth as f32);
                period -= (wave(kind, v.vib_pos, true, &mut self.dice) * v.vib_depth) as f64;
            } else {
                let most = depth as f32;
                let mut now = v.vib_depth;
                if sweep == 0 { now = most } else if now < most { let by = most / sweep as f32; if v.off { now = by } else { v.vib_depth = (now + by).min(most); now = v.vib_depth } }
                let w = match kind { 1 => if v.vib_pos > 127 { 1.0 } else { -1.0 }, 2 => ((v.vib_pos >> 1).wrapping_add(64) & 127) as f32 / 64.0 - 1.0, 3 => ((v.vib_pos >> 1).wrapping_neg().wrapping_add(64) & 127) as f32 / 64.0 - 1.0, _ => -(v.vib_pos as f32 / 256.0 * std::f32::consts::TAU).sin() };
                period += (w * now) as f64;
            }
        }
        if song.kind == Kind::S3m { period = period.max(64.0) }
        let steps = self.steps(period);
        v.step = (steps / self.rate).clamp(0.0, 4096.0);
        let Some(ch) = song.channels.get(v.ch) else { v.on = false; return };
        let fader = if ch.base.0 > 0.0 { ch.vol / ch.base.0 } else { ch.vol };
        let own = if xm { v.out_vol } else { (v.vol + v.shake).clamp(0.0, 64.0) };
        let mut vol = own / 64.0 * env * v.fade * s.gvol / 64.0 * ins.gvol * (1.0 + v.swing.0) * v.cvol / 64.0 * fader * self.gvol * song.mix * 0.35;
        if v.silent || !song.heard(v.ch) { vol = 0.0 }
        let pan = (pan + (ch.pan - ch.base.1) * 128.0).clamp(0.0, 256.0);
        v.want = if v.surround { [vol * 0.5, -vol * 0.5] } else if xm { [vol * ((256.0 - pan) / 256.0).sqrt() * 0.7071, vol * (pan / 256.0).sqrt() * 0.7071] } else { [vol * (256.0 - pan) / 256.0, vol * pan / 256.0] };
        if it {
            let cut = v.cutoff as f32 * bright;
            // Fully open and without resonance: a new note switches the filter off; until then it stays as it was.
            let open = cut >= 127.0 && v.reso == 0;
            if open && v.struck { v.coef = None }
            if !open {
                let hz = (110.0 * 2f32.powf(0.25 + cut * 2.0 / 48.0)).clamp(120.0, 20000.0).min(self.rate as f32 * 0.5);
                let r = self.rate as f32 / (hz * std::f32::consts::TAU);
                let damp = 10f32.powf(-(v.reso as f32) * 24.0 / 128.0 / 20.0);
                let (d, e) = (damp * r + damp - 1.0, r * r);
                let g = 1.0 / (1.0 + d + e);
                v.coef = Some([g, (d + 2.0 * e) * g, -e * g]);
            }
            v.struck = false;
        }
        if v.fading && (!xm || v.hold != 0) {
            v.fade -= if v.ins_fade > 0.0 && v.hold != 0 { v.ins_fade } else { ins.fade };
            if v.fade <= 0.0 { v.fade = 0.0; if it || v.hold != 0 { if v.want == [0.0; 2] { v.on = false } } }
        }
        v.was_off = v.off;
    }

    // ------------------------------------------------------------ sound

    /// Fills `out`: left and right, about -1 to 1, not yet limited.
    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        out.fill([0.0; 2]);
        self.filled = 0;
        for s in &mut self.seen { (s.level, s.note) = (0.0, 0); s.wave.fill(0.0) }
        let mut at = 0;
        while at < out.len() {
            if self.left < 1.0 {
                self.step();
                self.left += self.rate * 2.5 / self.tempo.max(1.0) as f64;
                if self.whole_ticks { self.left = (self.left + 1e-9).floor() }
            }
            let n = (self.left as usize).min(out.len() - at);
            let part = &mut out[at..at + n];
            let (join, seen, kind) = (self.join, &mut self.seen, self.song.kind);
            for v in self.v.iter_mut().chain(&mut self.behind) { mix(v, part, at, join, seen, kind) }
            for o in part.iter_mut() {
                o[0] += self.pop[0];
                o[1] += self.pop[1];
                self.pop[0] *= 0.985;
                self.pop[1] *= 0.985;
            }
            for p in &mut self.pop { if p.abs() < 1e-6 { *p = 0.0 } }
            self.left -= n as f64;
            at += n;
        }
        self.filled = (out.len() / 4).clamp(1, 96);
        // Chords and echoes of one channel together.
        for s in &mut self.seen { s.level = (s.level / 0.35).min(1.0) }
    }
}

/// Adds one voice to the sound.
fn mix(v: &mut Voice, out: &mut [[f32; 2]], base: usize, join: Join, seen: &mut [Seen], kind: Kind) {
    let mut at = 0;
    while at < out.len() && v.on { at += run(v, &mut out[at..], base + at, join, seen, kind) }
}
/// The same until the end, or until the voice goes over to another sample. Gives back how far it came.
fn run(v: &mut Voice, out: &mut [[f32; 2]], base: usize, join: Join, seen: &mut [Seen], kind: Kind) -> usize {
    let Some(s) = v.sample.clone() else { v.on = false; return 0 };
    let (l, r) = (&s.left[..], s.right.as_ref().map(|r| &r[..]));
    let lp = if s.held.on && !v.off { s.held } else { s.looped };
    let (from, to) = if lp.on { (lp.from as f64, lp.to.min(l.len()) as f64) } else { (0.0, l.len() as f64) };
    if to <= from { v.on = false; return 0 }
    // There and back: the last step is heard twice, in Impulse Tracker once.
    let twice = if kind == Kind::It { 2.0 } else { 1.0 };
    let (a, b) = (from as isize, to as isize);
    // A step of a sample by number, as it goes on through the loop.
    let read = |d: &[f32], i: isize| -> f32 {
        let i = if lp.on && i >= b {
            if lp.ping { (2 * b - twice as isize - i).max(a) } else { a + (i - b) % (b - a) }
        } else if i < a && v.back { a } else { i };
        if i < 0 { 0.0 } else { d.get(i as usize).copied().unwrap_or(0.0) }
    };
    // Loudness changes within about two thousandths of a second, without clicks.
    let soft = 0.012;
    if v.fresh { v.gain = v.want; v.fresh = false; v.mem = [[0.0; 2]; 2] }
    let (mut pos, mut back) = (v.pos, v.back);
    let mut peak = 0.0f32;
    let mut done = None;
    let mut wave = seen.get_mut(v.ch);
    for (k, o) in out.iter_mut().enumerate() {
        if back { if pos <= from - 1.0 { pos = (from + (from - 1.0 - pos)).min(to - 1e-6); back = false } }
        if !back && pos >= to {
            // The Amiga's chip goes over to the next sound here.
            if v.next.is_some() || !lp.on { done = Some(k); break }
            if lp.ping { pos = (2.0 * to - twice - pos).max(from - 1.0 + 1e-6); back = true } else { pos = from + (pos - from) % (to - from) }
        }
        let i = pos.floor() as isize;
        let f = (pos - i as f64) as f32;
        let inner = i > a && (i as f64) + 2.0 < to;
        let get = |d: &[f32]| -> f32 {
            match join {
                Join::Crisp => read(d, i),
                Join::Line => { let x = read(d, i); x + (read(d, i + 1) - x) * f }
                Join::Clean => {
                    let (x, y, z, w) = if inner { let w = &d[i as usize - 1..i as usize + 3]; (w[0], w[1], w[2], w[3]) } else { (read(d, i - 1), read(d, i), read(d, i + 1), read(d, i + 2)) };
                    y + 0.5 * f * (z - x + f * (2.0 * x - 5.0 * y + 4.0 * z - w + f * (3.0 * (y - z) + w - x)))
                }
            }
        };
        let mut x = [get(l), 0.0];
        x[1] = if let Some(r) = r { get(r) } else { x[0] };
        if let Some([g, b0, b1]) = v.coef {
            for (x, m) in x.iter_mut().zip(&mut v.mem) { let y = *x * g + m[0] * b0 + m[1] * b1; m[1] = m[0]; m[0] = y.clamp(-2.0, 2.0); *x = y }
        }
        for c in 0..2 {
            v.gain[c] += (v.want[c] - v.gain[c]) * soft;
            v.last[c] = x[c] * v.gain[c];
            o[c] += v.last[c];
        }
        peak = peak.max((v.last[0] + v.last[1]).abs());
        if let Some(s) = &mut wave && (base + k).is_multiple_of(4) && let Some(w) = s.wave.get_mut((base + k) / 4) { *w += x[0] * (v.gain[0].abs() + v.gain[1].abs()) * 2.8 }
        pos += if back { -v.step } else { v.step };
    }
    if let Some(s) = wave && peak > 0.001 { if peak >= s.level { (s.note, s.ins) = (v.note, v.ins_no) } s.level = s.level.max(peak) }
    (v.pos, v.back) = (pos, back);
    let Some(k) = done else { return out.len() };
    match v.next.take() {
        Some(n) if n.looped.on => { (v.pos, v.back, v.sample) = (n.looped.from as f64, false, Some(n)) }
        _ => (v.on, v.gone) = (false, true),
    }
    k
}

/// How long the song lasts, in seconds: played through without making sound. At most three hours.
pub fn length(song: &Arc<Song>) -> f32 {
    let mut e = Engine::new(song.clone(), 48000);
    e.start(0, 0);
    e.watch = true;
    let mut secs = 0.0;
    while secs < 10800.0 {
        e.step();
        if e.over { break }
        secs += 2.5 / e.tempo.max(1.0) as f64;
    }
    secs as f32
}

/// The last step before the loudspeaker: loud places are rounded off instead of cut.
pub fn limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.7 { x } else { x.signum() * (0.7 + 0.3 * ((a - 0.7) / 0.3).tanh()) }
}
