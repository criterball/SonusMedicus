//! The sound of single programs on Linux, from PulseAudio or from PipeWire, which speaks the same language.

use super::{Feeder, Tap};
use futures::executor::block_on;
use pulseaudio::protocol::{self as pa, stream::BufferAttr, stream::StreamFlags, ChannelMap, Command, Prop, Props, RecordStreamParams, SampleFormat, SampleSpec};
use pulseaudio::{Client, RecordStream};
use std::collections::{HashMap, VecDeque};
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: u32 = 48000;

/// Number of the process, name, loudness now.
type Heard = Vec<(u32, String, f32)>;

struct Playing {
    /// Number of this one sound; a program can have several.
    index: u32,
    pid: u32,
    name: String,
    /// Where it is played.
    sink: u32,
}

/// Asks the sound server who plays. A line of its own: the library cannot ask this.
struct Asker {
    line: BufReader<UnixStream>,
    version: u16,
    next: u32,
}

impl Asker {
    fn new() -> Option<Asker> {
        let s = UnixStream::connect(pulseaudio::socket_path_from_env()?).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        s.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut a = Asker { line: BufReader::new(s), version: pa::MAX_VERSION, next: 0 };
        let cookie = pulseaudio::cookie_path_from_env().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
        let r: pa::AuthReply = a.ask(Command::Auth(pa::AuthParams { version: pa::MAX_VERSION, supports_shm: false, supports_memfd: false, cookie }))?;
        a.version = pa::MAX_VERSION.min(r.version);
        let mut p = Props::new();
        p.set(Prop::ApplicationName, c"SonusMedicus");
        let _: pa::SetClientNameReply = a.ask(Command::SetClientName(p))?;
        Some(a)
    }
    fn ask<R: pa::CommandReply>(&mut self, c: Command) -> Option<R> {
        let n = self.next;
        self.next += 1;
        pa::write_command_message(self.line.get_mut(), n, &c, self.version).ok()?;
        let (m, r) = pa::read_reply_message(&mut self.line, self.version).ok()?;
        (m == n).then_some(r)
    }
    fn playing(&mut self) -> Option<Vec<Playing>> {
        let all: pa::SinkInputInfoList = self.ask(Command::GetSinkInputInfoList)?;
        let who: pa::ClientInfoList = self.ask(Command::GetClientInfoList)?;
        let text = |p: &Props, k: Prop| p.get(k).map(|b| String::from_utf8_lossy(b).trim_end_matches('\0').trim().to_string()).filter(|t| !t.is_empty());
        Some(all.iter().map(|s| {
            let c = who.iter().find(|c| Some(c.index) == s.client_index);
            let get = |k: fn() -> Prop| text(&s.props, k()).or_else(|| text(&c?.props, k()));
            let pid = get(|| Prop::ApplicationProcessId).and_then(|t| t.parse().ok()).unwrap_or(0x8000_0000 | s.index);
            let name = get(|| Prop::ApplicationName).or_else(|| get(|| Prop::ApplicationProcessBinary)).unwrap_or_else(|| "Unknown program".into());
            // Older programs: "ALSA plug-in [mpv]".
            let name = name.strip_prefix("ALSA plug-in [").and_then(|n| n.strip_suffix(']')).unwrap_or(&name).to_string();
            let first = name.chars().next().map(|c| c.to_uppercase().to_string() + &name[c.len_utf8()..]).unwrap_or_default();
            Playing { index: s.index, pid, name: first, sink: s.sink_index }
        }).collect())
    }
}

/// Listens to one sound of one program. Ends when it is dropped.
fn listen(c: &Client, s: &Playing, peaks: bool, sink: impl FnMut(&[u8]) + Send + 'static) -> Option<RecordStream> {
    let monitor = block_on(c.sink_info(s.sink)).ok()?.monitor_source_index?;
    let (rate, map) = if peaks { (25, ChannelMap::mono()) } else { (RATE, ChannelMap::stereo()) };
    let n = map.num_channels();
    block_on(c.create_record_stream(RecordStreamParams {
        sample_spec: SampleSpec { format: SampleFormat::Float32Le, channels: n, sample_rate: rate },
        channel_map: map,
        source_index: Some(monitor),
        // Often and little.
        buffer_attr: BufferAttr { fragment_size: if peaks { 4 } else { RATE / 50 * 8 }, ..Default::default() },
        flags: StreamFlags { peak_detect: peaks, adjust_latency: true, no_move: peaks, ..Default::default() },
        direct_on_input_index: Some(s.index),
        ..Default::default()
    }, sink)).ok()
}

fn floats(b: &[u8]) -> impl Iterator<Item = f32> + '_ {
    b.as_chunks::<4>().0.iter().map(|v| f32::from_le_bytes(*v))
}

/// Is this program still running?
pub fn lives(pid: u32) -> bool {
    pid < 0x8000_0000 && std::path::Path::new(&format!("/proc/{pid}")).exists()
}

/// Keeps the list of programs with sound up to date.
pub struct Watch {
    list: Arc<Mutex<Heard>>,
    stop: Arc<AtomicBool>,
}

impl Watch {
    pub fn start() -> Watch {
        let w = Watch { list: Arc::default(), stop: Arc::default() };
        let (list, stop) = (w.list.clone(), w.stop.clone());
        std::thread::spawn(move || {
            let Some(mut a) = Asker::new() else { return };
            let Ok(c) = Client::from_env(c"SonusMedicus") else { return };
            /// The listener, the newest loudness, and when it came.
            type Ear = (Option<RecordStream>, Arc<Mutex<(f32, Instant)>>);
            let mut ears: HashMap<u32, Ear> = HashMap::new();
            let (mut now, mut last) = (vec![], None::<Instant>);
            while !stop.load(Relaxed) {
                if last.is_none_or(|t| t.elapsed() > Duration::from_millis(700)) {
                    let Some(l) = a.playing() else { break };
                    now = l;
                    now.retain(|p| p.pid != std::process::id());
                    ears.retain(|i, _| now.iter().any(|p| p.index == *i));
                    for p in &now {
                        ears.entry(p.index).or_insert_with(|| {
                            let v = Arc::new(Mutex::new((0.0, Instant::now())));
                            let w = v.clone();
                            (listen(&c, p, true, move |b| *w.lock().unwrap() = (floats(b).fold(0f32, |m, v| m.max(v.abs())), Instant::now())), v)
                        });
                    }
                    last = Some(Instant::now());
                }
                let mut heard: Heard = vec![];
                for p in &now {
                    let v = ears.get(&p.index).map(|e| *e.1.lock().unwrap()).filter(|v| v.1.elapsed() < Duration::from_millis(300)).map_or(0.0, |v| v.0);
                    match heard.iter_mut().find(|h| h.0 == p.pid) {
                        Some(h) => h.2 = h.2.max(v),
                        None => heard.push((p.pid, p.name.clone(), v)),
                    }
                }
                *list.lock().unwrap() = heard;
                std::thread::sleep(Duration::from_millis(40));
            }
            list.lock().unwrap().clear();
        });
        w
    }
    pub fn list(&self) -> Heard {
        self.list.lock().unwrap().clone()
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

/// What one sound of a program has brought and nobody has taken yet.
struct Part {
    _stream: RecordStream,
    data: Arc<Mutex<(VecDeque<f32>, Instant)>>,
}

/// Takes as much as all of them have and adds it up. One that is silent for a while holds nobody up.
fn mix(parts: &mut [(&mut VecDeque<f32>, bool)]) -> Vec<f32> {
    let runs = parts.iter().filter(|p| p.1).map(|p| p.0.len()).min();
    let n = runs.unwrap_or_else(|| parts.iter().map(|p| p.0.len()).max().unwrap_or(0)) / 2 * 2;
    let mut out = vec![0.0; n];
    for (q, _) in parts {
        let k = n.min(q.len());
        out.iter_mut().zip(q.drain(..k)).for_each(|(o, v)| *o += v);
    }
    out
}

/// Records everything one program plays, until dropped.
pub struct Capture {
    stop: Arc<AtomicBool>,
    problem: Arc<AtomicU32>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Capture {
    pub fn start(pid: u32, tap: Arc<Tap>) -> Capture {
        let (stop, problem) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let (s, bad) = (stop.clone(), problem.clone());
        let thread = std::thread::spawn(move || {
            let (Some(mut a), Ok(c)) = (Asker::new(), Client::from_env(c"SonusMedicus")) else { return bad.store(1, Relaxed) };
            let feed = Feeder::new(tap, 2);
            let mut parts: HashMap<u32, Part> = HashMap::new();
            let mut last = None::<Instant>;
            while !s.load(Relaxed) {
                // The next song is often a new sound for the server: it must be found quickly.
                if last.is_none_or(|t| t.elapsed() > Duration::from_millis(80)) {
                    let Some(now) = a.playing() else { return bad.store(1, Relaxed) };
                    parts.retain(|i, p| now.iter().any(|n| n.index == *i) || !p.data.lock().unwrap().0.is_empty());
                    for n in now.iter().filter(|n| n.pid == pid) {
                        if !parts.contains_key(&n.index) {
                            let data = Arc::new(Mutex::new((VecDeque::new(), Instant::now())));
                            let to = data.clone();
                            match listen(&c, n, false, move |b| {
                                let mut t = to.lock().unwrap();
                                t.0.extend(floats(b));
                                t.1 = Instant::now();
                            }) {
                                Some(r) => { parts.insert(n.index, Part { _stream: r, data }); }
                                None => bad.store(1, Relaxed),
                            }
                        }
                    }
                    last = Some(Instant::now());
                }
                let mut held: Vec<_> = parts.values().map(|p| p.data.lock().unwrap()).collect();
                let out = mix(&mut held.iter_mut().map(|h| { let on = h.1.elapsed() < Duration::from_millis(150); (&mut h.0, on) }).collect::<Vec<_>>());
                drop(held);
                if !out.is_empty() {
                    feed.give(out);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        Capture { stop, problem, thread: Some(thread) }
    }
    pub fn problem(&self) -> Option<String> {
        (self.problem.load(Relaxed) != 0).then(|| "Cannot be recorded alone. Choose \"Everything the computer plays\"".into())
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn several_sounds_of_one_program_are_added() {
        let (mut a, mut b, mut c) = (VecDeque::from(vec![0.1; 10]), VecDeque::from(vec![0.2; 6]), VecDeque::from(vec![0.5; 2]));
        // The third has ended: its rest still counts, but nobody waits for more of it.
        let m = mix(&mut [(&mut a, true), (&mut b, true), (&mut c, false)]);
        assert_eq!(m.len(), 6);
        assert!((m[0] - 0.8).abs() < 1e-6 && (m[2] - 0.3).abs() < 1e-6);
        assert_eq!((a.len(), b.len(), c.len()), (4, 0, 0));
        assert_eq!(mix(&mut [(&mut a, false)]).len(), 4);
        assert!(mix(&mut []).is_empty());
    }
}
