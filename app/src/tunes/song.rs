//! One song, as every view sees it. Grid, pattern and blocks all change the same cells, so they can never disagree.
//! Patterns, samples and instruments lie behind `Arc`: a copy for undo or for the sound engine costs almost nothing.

use std::sync::Arc;

/// Notes: 1 = C-0, 61 = C-5 (where a sample sounds as it was recorded), then the three ways to end a note.
pub const NONE: u8 = 0;
pub const MIDDLE: u8 = 61;
pub const TOP: u8 = 120;
pub const OFF: u8 = 121;
pub const CUT: u8 = 122;
pub const FADE: u8 = 123;
pub const NO_VOL: u16 = 0xFFFF;
/// Rows of a new pattern.
pub const ROWS: usize = 64;

/// The family decides how effects are written and how they behave.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Mod, S3m, Xm, It }

impl Kind {
    /// Effects as digits (MOD, XM) or as letters (S3M, IT).
    pub fn digits(self) -> bool {
        matches!(self, Kind::Mod | Kind::Xm)
    }
    pub fn name(self) -> &'static str {
        match self { Kind::Mod => "MOD", Kind::S3m => "S3M", Kind::Xm => "XM", Kind::It => "IT" }
    }
}

/// One step of one channel. `vol` as the file has it: 0 to 64, above that the small effects of the volume column
/// (XM: 0x60 and up, IT and S3M: 65 and up). `fx`: 0 to 35 for MOD and XM, 1 to 26 (A to Z) for S3M and IT.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    pub note: u8,
    pub ins: u8,
    pub vol: u16,
    pub fx: u8,
    pub par: u8,
}
pub const EMPTY: Cell = Cell { note: NONE, ins: 0, vol: NO_VOL, fx: 0, par: 0 };

impl Cell {
    pub fn sounds(&self) -> bool {
        (1..=TOP).contains(&self.note)
    }
    pub fn has_fx(&self) -> bool {
        self.fx != 0 || self.par != 0
    }
}

#[derive(Clone, PartialEq)]
pub struct Channel {
    pub name: String,
    pub layer: usize,
    /// The fader of the mixer, and -1 left to 1 right. `base`: where the file had put them.
    pub vol: f32,
    pub pan: f32,
    pub base: (f32, f32),
    pub surround: bool,
    pub mute: bool,
    pub solo: bool,
}
impl Channel {
    pub fn new(name: String, layer: usize, vol: f32, pan: f32) -> Channel {
        Channel { name, layer, vol, pan, base: (vol, pan), surround: false, mute: false, solo: false }
    }
}

#[derive(Clone)]
pub struct Pattern {
    pub name: String,
    pub color: usize,
    pub rows: usize,
    /// rows * channels
    pub cells: Vec<Cell>,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Loop {
    pub on: bool,
    /// There and back again.
    pub ping: bool,
    pub from: usize,
    pub to: usize,
}

#[derive(Clone)]
pub struct Sample {
    pub name: String,
    pub left: Arc<Vec<f32>>,
    pub right: Option<Arc<Vec<f32>>>,
    /// Steps a second at C-5, fine tuning included.
    pub rate: f64,
    /// Fine tuning in 1/128 of a half tone, as MOD and XM keep it.
    pub fine: i32,
    pub looped: Loop,
    /// Only while the key is held.
    pub held: Loop,
    /// 0 to 64 each.
    pub vol: f32,
    pub gvol: f32,
    /// 0 to 256.
    pub pan: Option<f32>,
    /// Trembles by itself: wave, sweep, depth, rate.
    pub vib: [u8; 4],
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Env {
    pub on: bool,
    /// Tick and value 0 to 1.
    pub points: Vec<(u16, f32)>,
    /// First and last point of the part that repeats; of the part that repeats while the key is held.
    pub looped: Option<(usize, usize)>,
    pub held: Option<(usize, usize)>,
    /// Goes on where the last note was.
    pub carry: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Nna { Cut, Continue, Off, Fade }

#[derive(Clone)]
pub struct Instrument {
    pub name: String,
    pub layer: usize,
    /// For each note: what is played instead, and with which sample (from 1; 0 is none).
    pub map: Vec<(u8, u16)>,
    pub vol: Env,
    pub pan: Env,
    pub pitch: Env,
    /// The third envelope moves the filter, not the pitch.
    pub filter: bool,
    /// Part of the loudness lost in every tick after the key is let go.
    pub fade: f32,
    pub nna: Nna,
    pub dct: u8,
    pub dca: u8,
    pub gvol: f32,
    pub own_pan: Option<f32>,
    pub pps: i8,
    pub ppc: u8,
    pub rand_vol: u8,
    pub rand_pan: u8,
    pub cutoff: Option<u8>,
    pub reso: Option<u8>,
}
impl Instrument {
    pub fn plain(name: String, layer: usize, sample: u16) -> Instrument {
        Instrument { name, layer, map: (1..=TOP).map(|n| (n, sample)).collect(), vol: Env::default(), pan: Env::default(), pitch: Env::default(), filter: false, fade: 0.0, nna: Nna::Cut, dct: 0, dca: 0,
            gvol: 1.0, own_pan: None, pps: 0, ppc: 0, rand_vol: 0, rand_pan: 0, cutoff: None, reso: None }
    }
    /// The sample most notes use.
    pub fn main_sample(&self) -> Option<usize> {
        self.map.get(MIDDLE as usize - 1).filter(|m| m.1 > 0).or_else(|| self.map.iter().find(|m| m.1 > 0)).map(|m| m.1 as usize - 1)
    }
}

/// What the grid calls one sound: one or several channels together.
#[derive(Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    pub drums: bool,
    /// First channel, how many, lowest note of the grid.
    pub first: usize,
    pub count: usize,
    pub base: u8,
}

/// Steps of the scales, from their first note.
pub const SCALES: [(&str, &[u8]); 5] = [("Minor", &[0, 2, 3, 5, 7, 8, 10]), ("Major", &[0, 2, 4, 5, 7, 9, 11]), ("Five notes", &[0, 3, 5, 7, 10]), ("Blues", &[0, 3, 5, 6, 7, 10]), ("All notes", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11])];
pub const ROOTS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
/// Note rows of the grid.
pub const GRID: usize = 12;

#[derive(Clone)]
pub struct Song {
    pub kind: Kind,
    pub name: String,
    /// Ticks a row, and beats a minute (four rows are a beat at six ticks).
    pub speed: u32,
    pub bpm: f32,
    pub root: usize,
    pub scale: usize,
    pub channels: Vec<Channel>,
    pub patterns: Vec<Arc<Pattern>>,
    pub order: Vec<usize>,
    /// Where the song goes on after its end.
    pub restart: usize,
    pub samples: Vec<Arc<Sample>>,
    pub instruments: Vec<Arc<Instrument>>,
    pub layers: Vec<Layer>,
    /// 0 to 1 each.
    pub gvol: f32,
    pub mix: f32,
    /// Slides in equal musical steps, not in steps of the Amiga's sound chip.
    pub linear: bool,
    pub old_effects: bool,
    /// Gliding to a note remembers its speed on its own.
    pub own_glide: bool,
    /// Scream Tracker 3.00: volume slides act on the first tick too.
    pub fast_slides: bool,
    /// Made for the Amiga: four channels, three octaves.
    pub amiga: bool,
    /// Every instrument is just a sample: the new-note and curve rules of IT do not count.
    pub plain: bool,
    /// Saved by Scream Tracker 3 itself.
    pub st3: bool,
    /// Made with the old ModPlug Tracker: it takes its notes from the Scream Tracker table even when slides are even.
    pub old_plug: bool,
    /// The filter macros as text: SF0 to SFF, and Z80 to ZFF.
    pub macros: Arc<(Vec<String>, Vec<String>)>,
}

pub fn note_name(n: u8) -> String {
    match n {
        NONE => "...".into(),
        OFF => "===".into(),
        CUT => "^^^".into(),
        FADE => "~~~".into(),
        n => {
            let n = n as usize - 1;
            format!("{}{}", ["C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-"][n % 12], n / 12)
        }
    }
}

/// Ready-made drums for the grid and the wizard: name, what it is, then kick, snare, hat, clap over sixteen steps.
pub const BEATS: [(&str, &str, [&str; 4]); 4] = [
    ("Steady", "Four on the floor: dance, house", ["x...x...x...x...", "....x.......x...", "..x...x...x...x.", "............x..."]),
    ("Laid back", "Slow and heavy: hip hop", ["x.....x...x.....", "....x.......x...", "x.x.x.x.x.x.x.xx", "...............x"]),
    ("Broken", "Quick and jumpy: breakbeat", ["x.x.......x..x..", "....x..x.x..x...", "x.x.x.x.x.x.x.x.", "................"]),
    ("Rock", "Straight ahead", ["x.......x.x.....", "....x.......x...", "x.x.x.x.x.x.x.x.", "................"]),
];

impl Song {
    pub fn rows(&self, pat: usize) -> usize {
        self.patterns.get(pat).map_or(ROWS, |p| p.rows)
    }
    pub fn cell(&self, pat: usize, row: usize, ch: usize) -> Cell {
        self.patterns.get(pat).and_then(|p| p.cells.get(row * self.channels.len() + ch)).copied().unwrap_or(EMPTY)
    }
    pub fn cell_mut(&mut self, pat: usize, row: usize, ch: usize) -> &mut Cell {
        let n = self.channels.len();
        &mut Arc::make_mut(&mut self.patterns[pat]).cells[row * n + ch]
    }
    /// Nothing the engine would notice is different.
    pub fn same(&self, o: &Song) -> bool {
        fn all<T>(a: &[Arc<T>], b: &[Arc<T>]) -> bool {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
        }
        self.bpm == o.bpm && self.speed == o.speed && self.order == o.order && self.channels == o.channels && all(&self.patterns, &o.patterns) && all(&self.samples, &o.samples) && all(&self.instruments, &o.instruments)
    }
    /// Is it heard, after "mute" and "only this one"?
    pub fn heard(&self, ch: usize) -> bool {
        let Some(c) = self.channels.get(ch) else { return true };
        if self.channels.iter().any(|c| c.solo) { c.solo } else { !c.mute }
    }
    /// The grid's note rows from low to high: only notes that fit together.
    pub fn ladder(&self, layer: usize) -> Vec<u8> {
        let steps = SCALES[self.scale].1;
        // The first note of the scale at or above the layer's lowest one.
        let base = (self.layers[layer].base as usize).clamp(1, 84);
        let first = (base..base + 12).find(|n| (n - 1) % 12 == self.root).unwrap();
        (0..GRID).map(|i| (first + i / steps.len() * 12 + steps[i % steps.len()] as usize) as u8).collect()
    }
    /// The instrument a channel uses, as far as its notes tell.
    pub fn instrument_of(&self, ch: usize) -> u8 {
        let n = self.channels.len();
        self.patterns.iter().flat_map(|p| p.cells.iter().skip(ch).step_by(n)).find(|c| c.ins > 0).map_or((ch.min(self.instruments.len().saturating_sub(1))) as u8 + 1, |c| c.ins)
    }
    /// A tap on a drum of the grid.
    pub fn tap_drum(&mut self, pat: usize, row: usize, ch: usize) -> bool {
        let ins = self.instrument_of(ch);
        let c = self.cell_mut(pat, row, ch);
        let on = !c.sounds();
        // Effects stay as they are: the grid does not show them, so it must not throw them away.
        *c = if on { Cell { note: MIDDLE, ins, ..*c } } else { Cell { note: NONE, ins: 0, vol: NO_VOL, ..*c } };
        on
    }
    /// A tap on a note of the grid. One channel plays one note at a time; chords have several channels.
    pub fn tap_note(&mut self, pat: usize, row: usize, layer: usize, note: u8) -> bool {
        let all = self.chans(layer);
        if let Some(ch) = all.clone().find(|&ch| self.cell(pat, row, ch).note == note) {
            let c = self.cell_mut(pat, row, ch);
            *c = Cell { note: NONE, ins: 0, vol: NO_VOL, ..*c };
            return false;
        }
        let ch = all.clone().find(|&ch| !self.cell(pat, row, ch).sounds()).unwrap_or(all.start);
        let ins = self.instrument_of(ch);
        let c = self.cell_mut(pat, row, ch);
        *c = Cell { note, ins, ..*c };
        true
    }
    /// The channels of a layer.
    pub fn chans(&self, layer: usize) -> std::ops::Range<usize> {
        let l = &self.layers[layer.min(self.layers.len() - 1)];
        l.first..l.first + l.count
    }
    /// Only the songs with the ready-made drum channels.
    pub fn has_drums(&self) -> bool {
        self.layers.first().is_some_and(|l| l.drums && l.count == 4)
    }
    pub fn beat(&mut self, pat: usize, which: usize) {
        for row in 0..self.rows(pat) {
            for ch in 0..4 {
                let on = BEATS[which].2[ch].as_bytes()[row % 16] == b'x';
                let ins = ch as u8 + 1;
                *self.cell_mut(pat, row, ch) = if on { Cell { note: MIDDLE, ins, ..EMPTY } } else { EMPTY };
            }
        }
    }
    /// A song from a file: every channel becomes a layer, and the notes tell which scale fits best.
    pub fn settle(&mut self) {
        let n = self.channels.len();
        let mut count = [0usize; 12];
        self.layers = (0..n).map(|ch| {
            let mut notes: Vec<u8> = self.patterns.iter().flat_map(|p| p.cells.iter().skip(ch).step_by(n)).filter(|c| c.sounds()).map(|c| c.note).collect();
            notes.iter().for_each(|n| count[(*n as usize - 1) % 12] += 1);
            notes.sort_unstable();
            let mid = notes.get(notes.len() / 2).copied().unwrap_or(MIDDLE);
            Layer { name: self.channels[ch].name.clone(), drums: false, first: ch, count: 1, base: mid.saturating_sub(13).clamp(1, 84) }
        }).collect();
        let total: usize = count.iter().sum();
        let fits = |root: usize, scale: usize| -> usize { SCALES[scale].1.iter().map(|s| count[(root + *s as usize) % 12]).sum() };
        // Among equal ones the scale whose first note is heard most.
        let best = (0..12).flat_map(|r| [(r, 0), (r, 1)]).max_by_key(|&(r, s)| (fits(r, s), count[r])).unwrap();
        (self.root, self.scale) = if total > 0 && fits(best.0, best.1) * 100 >= total * 90 { best } else { (0, 4) };
        for ch in 0..n { self.channels[ch].layer = ch % 6; }
    }

    /// A made-up song, our own, to show the window with something in it. Its sounds are made by sums, not recorded.
    pub fn demo(channels: usize) -> Song {
        let names = ["Kick", "Snare", "Hi-hat", "Clap", "Bass", "Chord 1", "Chord 2", "Chord 3", "Melody", "Sparkle"];
        let layers = [0, 0, 0, 0, 1, 2, 2, 2, 3, 4];
        let n = channels.clamp(10, 64);
        let chan = |i: usize| Channel { base: (1.0, 0.0), ..Channel::new(names.get(i).map_or(format!("Channel {}", i + 1), |n| n.to_string()), layers.get(i).copied().unwrap_or(5),
            [0.95, 0.85, 0.55, 0.6, 0.9, 0.5, 0.5, 0.5, 0.8, 0.5][i.min(9)], [0.0, 0.0, 0.3, -0.25, 0.0, -0.5, 0.0, 0.5, 0.1, -0.35][i.min(9)]) };
        let layer = |name: &str, drums, first, count, base| Layer { name: name.into(), drums, first, count, base };
        let (samples, instruments) = super::synth::demo_sounds();
        let pattern = |(name, color): (&str, usize)| Pattern { name: name.into(), color, rows: ROWS, cells: vec![EMPTY; ROWS * n] };
        let mut s = Song {
            kind: Kind::Xm, name: "Lantern walk".into(), speed: 6, bpm: 118.0, root: 9, scale: 0,
            channels: (0..n).map(chan).collect(),
            patterns: [("Start", 3), ("Verse", 4), ("Chorus", 1), ("Break", 2)].map(|p| Arc::new(pattern(p))).to_vec(),
            order: vec![0, 1, 1, 2, 3, 1, 2, 2], restart: 0, samples, instruments,
            layers: vec![layer("Drums", true, 0, 4, 1), layer("Bass", false, 4, 1, 34), layer("Chords", false, 5, 3, 46), layer("Melody", false, 8, 1, 58), layer("Sparkle", false, 9, 1, 70)],
            gvol: 1.0, mix: 1.0, linear: true, old_effects: false, own_glide: true, fast_slides: false, amiga: false, plain: false, st3: false, old_plug: false, macros: Default::default(),
        };
        // A minor, F, C, G: one bar each.
        let bass = [34u8, 42, 37, 44];
        let chords = [[46u8, 49, 53], [49, 54, 58], [49, 53, 56], [51, 56, 60]];
        let tune: [&[(usize, u8)]; 4] = [&[(0, 65), (3, 61), (6, 63), (8, 65), (12, 68)], &[(0, 66), (4, 65), (8, 61), (14, 63)], &[(0, 65), (3, 68), (6, 70), (10, 68)], &[(0, 63), (4, 65), (8, 63), (11, 60), (14, 58)]];
        for pat in 0..4 {
            if pat != 3 {
                s.beat(pat, 0);
            }
            for bar in 0..4 {
                let at = bar * 16;
                let b = |fx, par, note, ins, vol| Cell { note, ins, vol, fx, par };
                if pat == 0 {
                    for ch in [1, 3] { for r in 0..16 { *s.cell_mut(pat, at + r, ch) = EMPTY } }
                }
                if pat != 3 {
                    for (i, r) in [0, 3, 6, 10, 12].into_iter().enumerate() {
                        *s.cell_mut(pat, at + r, 4) = b(0, 0, bass[bar] + if i == 3 { 12 } else { 0 }, 5, if i == 0 { NO_VOL } else { 48 });
                    }
                    *s.cell_mut(pat, at + 15, 4) = b(0, 0, OFF, 0, NO_VOL);
                }
                if pat != 1 {
                    for (i, n) in chords[bar].iter().enumerate() {
                        *s.cell_mut(pat, at, 5 + i) = b(0, 0, *n, 6, 40);
                        *s.cell_mut(pat, at + 8, 5 + i) = b(0xA, 0x02, NONE, 0, NO_VOL);
                    }
                }
                if pat == 1 || pat == 2 {
                    for &(r, n) in tune[bar] {
                        *s.cell_mut(pat, at + r, 8) = b(0, 0, n, 7, if r == 0 { NO_VOL } else { 52 });
                    }
                    *s.cell_mut(pat, at + 13, 8) = Cell { fx: 4, par: 0x46, ..s.cell(pat, at + 13, 8) };
                }
                if pat >= 2 {
                    for r in [2usize, 6, 10, 14] {
                        *s.cell_mut(pat, at + r, 9) = b(0, 0, chords[bar][(r / 4) % 3] + 24, 8, 36);
                    }
                }
            }
        }
        // More channels than the song needs: only to see how fast the window is.
        for ch in 10..n {
            for pat in 0..4 {
                for r in (ch % 4..ROWS).step_by(3 + ch % 3) {
                    *s.cell_mut(pat, r, ch) = Cell { note: 37 + ((r * 7 + ch * 5) % 36) as u8, ins: 1 + (ch % 8) as u8, vol: 48, fx: 0xA, par: 2 };
                }
            }
        }
        s
    }
}

/// An effect in plain words: name, what it does.
pub const EFFECTS: [(u8, &str, &str); 14] = [
    (0x0, "Chord flicker", "jumps quickly between three notes, like old computer games"),
    (0x1, "Slide up", "the note rises"),
    (0x2, "Slide down", "the note falls"),
    (0x3, "Glide to note", "slides from the last note to this one"),
    (0x4, "Tremble", "the pitch trembles (vibrato)"),
    (0x7, "Flutter", "the volume trembles (tremolo)"),
    (0x8, "Left or right", "puts the note to one side"),
    (0x9, "Start later", "begins further inside the sample"),
    (0xA, "Louder or quieter", "the volume climbs or falls"),
    (0xB, "Jump", "goes on at another place in the song"),
    (0xC, "Volume", "sets the volume at once"),
    (0xD, "Next pattern", "leaves this pattern early"),
    (0xE, "Special", "small extras: repeat, cut, delay"),
    (0xF, "Speed", "changes the speed of the song"),
];

fn digit_words(fx: u8, par: u8) -> String {
    let (x, y) = (par >> 4, par & 15);
    let how = |n: u8| match n { 0 => "as before", 1..=3 => "slowly", 4..=8 => "at medium speed", _ => "fast" };
    let pace = |n: u8| match n { 0 => "as before", 1..=8 => "slowly", 9..=31 => "at medium speed", _ => "fast" };
    match fx {
        0 if par == 0 => "no effect".into(),
        0 => format!("flickers between this note, {x} and {y} half tones higher"),
        1 => format!("rises {}", pace(par)),
        2 => format!("falls {}", pace(par)),
        3 => format!("glides to this note {}", pace(par)),
        4 => format!("trembles {}, {}", how(x), match y { 0 => "as wide as before", 1..=4 => "a little", 5..=9 => "clearly", _ => "widely" }),
        7 => "volume trembles".into(),
        8 => match par { 0..=100 => "from the left".into(), 101..=154 => "from the middle".into(), _ => "from the right".into() },
        9 => format!("starts {} samples into the sound", par as usize * 256),
        0xA if x > 0 => format!("gets louder, {}", how(x)),
        0xA => format!("gets quieter, {}", how(y)),
        0xB => format!("jumps to place {} of the song", par as usize + 1),
        0xC => format!("volume {} of 64", par.min(64)),
        0xD => "goes to the next pattern".into(),
        5 => format!("goes on gliding and gets {}", if x > 0 { "louder" } else { "quieter" }),
        6 => format!("goes on trembling and gets {}", if x > 0 { "louder" } else { "quieter" }),
        16 => format!("volume of the whole song {} of 64", par.min(64)),
        17 => format!("the whole song gets {}", if x > 0 { "louder" } else { "quieter" }),
        20 => format!("lets the key go after {par} ticks"),
        25 => format!("moves to the {}", if x > 0 { "right" } else { "left" }),
        27 => format!("starts again every {y} ticks"),
        29 => format!("sounds {} ticks, rests {} ticks", x + 1, y + 1),
        33 => "slides very finely".into(),
        0xE => match x { 9 => "repeats the note quickly".into(), 0xC => format!("cuts the note after {y} ticks"), 0xD => format!("starts {y} ticks late"), _ => "a small extra".into() },
        0xF if par < 32 => format!("{par} ticks for every row"),
        0xF => format!("tempo {par}"),
        _ => "unknown effect, kept as it is".into(),
    }
}


/// The same for S3M and IT, which use letters.
pub const LETTERS: [(u8, &str, &str); 16] = [
    (10, "Chord flicker", "jumps quickly between three notes, like old computer games"),
    (6, "Slide up", "the note rises"),
    (5, "Slide down", "the note falls"),
    (7, "Glide to note", "slides from the last note to this one"),
    (8, "Tremble", "the pitch trembles (vibrato)"),
    (18, "Flutter", "the volume trembles (tremolo)"),
    (24, "Left or right", "puts the note to one side"),
    (15, "Start later", "begins further inside the sample"),
    (4, "Louder or quieter", "the volume climbs or falls"),
    (17, "Repeat", "strikes the note again and again"),
    (26, "Filter", "makes it dull or bright (IT only)"),
    (2, "Jump", "goes on at another place in the song"),
    (3, "Next pattern", "leaves this pattern early"),
    (19, "Special", "small extras: cut, delay, repeat a part"),
    (1, "Ticks a row", "changes the speed of the song"),
    (20, "Tempo", "changes the beats a minute"),
];

fn letter_words(fx: u8, par: u8) -> String {
    let (x, y) = (par >> 4, par & 15);
    let as_digit = |fx| digit_words(fx, par);
    let slide = |what: &str| match par { 0 => format!("{what} as before"), 0xE0.. => format!("{what} a tiny bit"), 1..=8 => format!("{what} slowly"), 9..=31 => format!("{what} at medium speed"), _ => format!("{what} fast") };
    match fx {
        1 => format!("{par} ticks for every row"),
        2 => as_digit(0xB),
        3 => "goes to the next pattern".into(),
        4 if par == 0 => "gets louder or quieter as before".into(),
        4 if y == 15 && x > 0 => "gets a little louder".into(),
        4 if x == 15 && y > 0 => "gets a little quieter".into(),
        4 => as_digit(0xA),
        5 => slide("falls"),
        6 => slide("rises"),
        7 => as_digit(3),
        8 | 21 => as_digit(4),
        9 => as_digit(29),
        10 => if par == 0 { "flickers as before".into() } else { as_digit(0) },
        11 => as_digit(6),
        12 => as_digit(5),
        13 => format!("volume of this channel {} of 64", par.min(64)),
        14 => "this channel gets louder or quieter".into(),
        15 => as_digit(9),
        16 => "moves to the left or right".into(),
        17 => as_digit(27),
        18 => "volume trembles".into(),
        19 => match x { 0xB => if y == 0 { "a part that repeats begins here".into() } else { format!("repeats the part {y} times") }, 0xC => format!("cuts the note after {y} ticks"), 0xD => format!("starts {y} ticks late"), 0xE => format!("waits {y} rows"), 8 => "left or right".into(), _ => "a small extra".into() },
        20 if par >= 32 => format!("tempo {par}"),
        20 => "the tempo slides".into(),
        22 => format!("volume of the whole song {par}"),
        23 => "the whole song gets louder or quieter".into(),
        24 => as_digit(8),
        25 => "swings between left and right".into(),
        26 if par < 128 => format!("filter: {}", match par { 0..=40 => "dull", 41..=90 => "warm", _ => "bright" }),
        26 => "filter: sharper or softer".into(),
        _ => "unknown effect, kept as it is".into(),
    }
}

pub fn effect_words(kind: Kind, fx: u8, par: u8) -> String {
    if kind.digits() { digit_words(fx, par) } else { letter_words(fx, par) }
}
pub fn effects(kind: Kind) -> &'static [(u8, &'static str, &'static str)] {
    if kind.digits() { &EFFECTS } else { &LETTERS }
}
/// An effect as the trackers write it: A04.
pub fn effect_code(kind: Kind, fx: u8) -> char {
    if kind.digits() { char::from_digit(fx.min(35) as u32, 36).unwrap().to_ascii_uppercase() } else if fx == 0 { '.' } else { (b'@' + fx.min(26)) as char }
}

/// The volume column: two characters, and words for it. Above 64 it holds small effects.
pub fn volume_code(kind: Kind, v: u16) -> String {
    match v {
        NO_VOL => "..".into(),
        0..=64 => format!("{v:02X}"),
        _ if kind.digits() => format!("{}{:X}", ["-", "+", "d", "u", "s", "v", "p", "l", "r", "g"][(v as usize >> 4).clamp(6, 15) - 6], v & 15),
        128..=192 => format!("{:02X}", v - 128),
        65..=124 => format!("{}{}", ["a", "b", "c", "d", "e", "f"][(v as usize - 65) / 10], (v - 65) % 10),
        193..=212 => format!("{}{}", ["g", "h"][(v as usize - 193) / 10], (v - 193) % 10),
        _ => "??".into(),
    }
}
fn volume_words(kind: Kind, v: u16) -> String {
    match v {
        0..=64 => format!("volume {v} of 64"),
        _ if kind.digits() => ["gets quieter", "gets louder", "a little quieter", "a little louder", "trembling speed", "trembles", "placed left or right", "moves left", "moves right", "glides to this note"][(v as usize >> 4).clamp(6, 15) - 6].into(),
        128..=192 => "placed left or right".into(),
        65..=124 => ["a little louder", "a little quieter", "gets louder", "gets quieter", "falls", "rises"][(v as usize - 65) / 10].into(),
        193..=212 => ["glides to this note", "trembles"][(v as usize - 193) / 10].into(),
        _ => "unknown, kept as it is".into(),
    }
}

/// The whole cell in one sentence.
pub fn explain(c: &Cell, s: &Song) -> String {
    let mut t = match c.note {
        NONE => String::new(),
        OFF => "Lets the key go".into(),
        CUT => "Cuts the note".into(),
        FADE => "Lets the note fade away".into(),
        n => format!("Plays {}", note_name(n)),
    };
    if c.ins > 0 {
        t += &format!(" with {}", s.instruments.get(c.ins as usize - 1).map_or("an instrument that does not exist", |i| if i.name.trim().is_empty() { "a nameless instrument" } else { &i.name }));
    }
    if c.vol != NO_VOL {
        t += &format!("{}{}", if t.is_empty() { "" } else { ", " }, volume_words(s.kind, c.vol));
    }
    if c.has_fx() {
        t += &format!("{}{}", if t.is_empty() { "The sound " } else { "; it " }, effect_words(s.kind, c.fx, c.par));
    }
    if t.is_empty() { "Nothing new here: what sounds goes on".into() } else { t.trim_start().into() }
}
