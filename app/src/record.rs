//! Recording from one or several sources at once: microphones and line in, everything the computer plays, single programs.
//! Every source shows how loud it is right now, so that the right one is easy to find.

use crate::player::{Reader, Shared};
use crate::sound::Sound;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Mic, Speakers, Program(u32) }

struct Store {
    ch: Vec<Vec<f32>>,
    start: Instant,
    /// When sound came in last.
    last: Instant,
    rate: u32,
}

/// Where the sound of a source arrives.
#[derive(Default)]
pub struct Tap {
    top: AtomicU32,
    store: Mutex<Option<Store>>,
}

impl Tap {
    fn push(&self, data: &[f32], n: usize) {
        let top = data.iter().fold(0f32, |m, v| m.max(v.abs()));
        self.top.fetch_max(top.to_bits(), Relaxed);
        let Ok(mut s) = self.store.lock() else { return };
        let Some(s) = s.as_mut() else { return };
        let frames = data.len() / n;
        // Windows sends nothing while nothing plays: such gaps become silence, so that several sources stay together.
        let due = (s.start.elapsed().as_secs_f64() * s.rate as f64) as usize;
        let have = s.ch[0].len() + frames;
        // Only after a real pause: clocks of sound cards drift apart, and that must not tear holes into a long recording.
        let paused = s.last.elapsed().as_secs_f64() > 0.1;
        s.last = Instant::now();
        let gap = if paused && due > have + s.rate as usize / 20 { due - have } else { 0 };
        for (c, to) in s.ch.iter_mut().enumerate() {
            to.resize(to.len() + gap, 0.0);
            to.extend(data.iter().skip(c).step_by(n));
        }
    }
    /// Loudest sample since the last question.
    fn level(&self) -> f32 {
        f32::from_bits(self.top.swap(0, Relaxed))
    }
}

pub struct Source {
    pub kind: Kind,
    pub name: String,
    pub sub: String,
    pub chosen: bool,
    pub problem: Option<String>,
    /// Shown level, falling slowly.
    pub level: f32,
    /// Seconds since there was sound; large: never.
    pub quiet: f32,
    best: f32,
    least: f32,
    tap: Arc<Tap>,
    rate: u32,
    channels: usize,
    stream: Option<cpal::Stream>,
    #[cfg(windows)]
    program: Option<win::Capture>,
}

fn listen<T: cpal::SizedSample>(d: &cpal::Device, c: cpal::StreamConfig, tap: Arc<Tap>) -> Result<cpal::Stream, cpal::Error>
where f32: cpal::FromSample<T> {
    let n = c.channels as usize;
    let mut b = vec![];
    d.build_input_stream(c, move |data: &[T], _: &cpal::InputCallbackInfo| {
        b.clear();
        b.extend(data.iter().map(|v| <f32 as cpal::FromSample<T>>::from_sample_(*v)));
        tap.push(&b, n);
    }, |_| {}, None)
}

impl Source {
    fn new(kind: Kind, name: String, sub: &str) -> Source {
        Source { kind, name, sub: sub.into(), chosen: false, problem: None, level: 0.0, quiet: 1e9, best: 0.0, least: 1.0, tap: Arc::default(), rate: 48000, channels: 2, stream: None, #[cfg(windows)] program: None }
    }
    fn device(kind: Kind, d: &cpal::Device, usual: bool) -> Source {
        let name = d.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Unknown device".into());
        let sub = match (kind, usual) {
            (Kind::Mic, true) => "Microphone or line in, the usual one",
            (Kind::Mic, false) => "Microphone or line in",
            (_, true) => "Everything the computer plays",
            _ => "Everything played on this device",
        };
        let mut s = Source::new(kind, name, sub);
        let r = (|| {
            // Listening on a device for playing gives what it plays.
            let c = if kind == Kind::Mic { d.default_input_config() } else { d.default_output_config() }?;
            let f = c.sample_format();
            let c: cpal::StreamConfig = c.into();
            (s.rate, s.channels) = (c.sample_rate, (c.channels as usize).min(2));
            let t = s.tap.clone();
            let st = match f {
                cpal::SampleFormat::F32 => listen::<f32>(d, c, t),
                cpal::SampleFormat::I16 => listen::<i16>(d, c, t),
                cpal::SampleFormat::I32 => listen::<i32>(d, c, t),
                cpal::SampleFormat::U8 => listen::<u8>(d, c, t),
                cpal::SampleFormat::U16 => listen::<u16>(d, c, t),
                _ => Err(cpal::ErrorKind::UnsupportedConfig.into()),
            }?;
            st.play()?;
            Ok::<_, cpal::Error>(st)
        })();
        match r {
            Ok(st) => s.stream = Some(st),
            Err(e) => s.problem = Some(match e.kind() {
                cpal::ErrorKind::PermissionDenied => "Not allowed: switch on microphone access in the privacy settings of the system".into(),
                cpal::ErrorKind::DeviceBusy => "Another program uses it alone".into(),
                _ => "Does not answer".into(),
            }),
        }
        s
    }
}

pub struct Recorder {
    pub list: Vec<Source>,
    pub since: Option<Instant>,
    /// Looking for the source with sound, since then.
    pub finding: Option<Instant>,
    pub found: String,
    pub separate: bool,
    #[cfg(windows)]
    watch: Option<win::Watch>,
}

impl Recorder {
    pub fn new() -> Recorder {
        let mut r = Recorder { list: vec![], since: None, finding: None, found: String::new(), separate: false, #[cfg(windows)] watch: Some(win::Watch::start()) };
        r.scan();
        r
    }
    /// A made-up list, for pictures and tests.
    pub fn demo() -> Recorder {
        let mut list = vec![Source::new(Kind::Program(1), "Firefox".into(), "Program"), Source::new(Kind::Program(2), "Super Game".into(), "Program"),
            Source::new(Kind::Speakers, "Speakers (Sound Card)".into(), "Everything the computer plays"), Source::new(Kind::Mic, "Microphone (Webcam)".into(), "Microphone or line in, the usual one"),
            Source::new(Kind::Mic, "Line In (Sound Card)".into(), "Microphone or line in")];
        for (s, l) in list.iter_mut().zip([0.4, 0.0, 0.4, 0.01, 0.0]) {
            s.level = l;
            s.quiet = if l > 0.1 { 0.0 } else { 1e9 };
        }
        list[0].chosen = true;
        list[3].chosen = true;
        list[4].problem = Some("Another program uses it alone".into());
        Recorder { list, since: None, finding: None, found: String::new(), separate: false, #[cfg(windows)] watch: None }
    }
    /// Looks for devices again; keeps what was chosen.
    pub fn scan(&mut self) {
        let chosen: Vec<(String, bool)> = self.list.iter().filter(|s| s.chosen).map(|s| (s.name.clone(), s.kind == Kind::Mic)).collect();
        let first = self.list.is_empty();
        self.list.clear();
        let h = cpal::default_host();
        let id = |d: Option<cpal::Device>| d.and_then(|d| d.id().ok());
        let (out, mic) = (id(h.default_output_device()), id(h.default_input_device()));
        for d in h.output_devices().into_iter().flatten() {
            self.list.push(Source::device(Kind::Speakers, &d, d.id().ok() == out));
        }
        for d in h.input_devices().into_iter().flatten() {
            self.list.push(Source::device(Kind::Mic, &d, d.id().ok() == mic));
        }
        // The usual devices first.
        self.list.sort_by_key(|s| (s.kind == Kind::Mic, !(s.sub.ends_with("usual one") || s.sub.ends_with("computer plays"))));
        for s in &mut self.list {
            s.chosen = chosen.contains(&(s.name.clone(), s.kind == Kind::Mic)) || first && s.sub.ends_with("usual one") && s.problem.is_none();
        }
    }
    pub fn step(&mut self, dt: f32) {
        #[cfg(windows)]
        let peaks = {
            let now = self.watch.as_ref().map(|w| w.list()).unwrap_or_default();
            if self.since.is_none() && self.watch.is_some() {
                self.list.retain(|s| !matches!(s.kind, Kind::Program(p) if !now.iter().any(|n| n.0 == p)));
            }
            for (i, (pid, name, _)) in now.iter().enumerate() {
                if !self.list.iter().any(|s| s.kind == Kind::Program(*pid)) && self.since.is_none() {
                    self.list.insert(i.min(self.list.len()), Source::new(Kind::Program(*pid), name.clone(), "Program"));
                }
            }
            now
        };
        for s in &mut self.list {
            #[allow(unused_mut)]
            let mut l = s.tap.level();
            #[cfg(windows)]
            if let Kind::Program(p) = s.kind {
                l = l.max(peaks.iter().find(|n| n.0 == p).map_or(0.0, |n| n.2));
                if let Some(e) = s.program.as_ref().and_then(|c| c.problem()) {
                    s.problem = Some(e);
                }
            }
            s.quiet = if l > 0.004 { 0.0 } else { s.quiet + dt };
            s.level = l.max(s.level - dt * 1.5);
            (s.best, s.least) = (s.best.max(l), s.least.min(s.level));
        }
        if self.finding.is_some_and(|t| t.elapsed().as_secs_f32() > 5.0) {
            self.finding = None;
            self.pick();
        }
    }
    pub fn find(&mut self) {
        self.finding = Some(Instant::now());
        self.found.clear();
        for s in &mut self.list {
            (s.best, s.least) = (0.0, 1.0);
        }
    }
    /// Takes the most exact source that was heard: a program before the whole computer, that before a microphone.
    fn pick(&mut self) {
        let loud = |s: &Source| if s.kind == Kind::Mic { s.best - s.least } else { s.best };
        let of = |f: fn(&Kind) -> bool, over: f32| self.list.iter().enumerate().filter(|(_, s)| f(&s.kind) && s.problem.is_none() && loud(s) > over).max_by(|a, b| loud(a.1).total_cmp(&loud(b.1))).map(|v| v.0);
        let i = of(|k| matches!(k, Kind::Program(_)), 0.002).or(of(|k| *k == Kind::Speakers, 0.002)).or(of(|k| *k == Kind::Mic, 0.02));
        for (j, s) in self.list.iter_mut().enumerate() {
            if i.is_some() {
                s.chosen = Some(j) == i;
            }
        }
        self.found = match i {
            Some(i) => format!("Found it: {}", self.list[i].name),
            None => "No sound was heard. Is it really playing? Is a cable loose, or the microphone switched off?".into(),
        };
    }
    pub fn start(&mut self) {
        let now = Instant::now();
        for s in self.list.iter_mut().filter(|s| s.chosen) {
            *s.tap.store.lock().unwrap() = Some(Store { ch: vec![vec![]; s.channels], start: now, last: now, rate: s.rate });
            #[cfg(windows)]
            if let Kind::Program(pid) = s.kind {
                s.program = Some(win::Capture::start(pid, s.tap.clone()));
            }
        }
        self.since = Some(now);
        self.finding = None;
        self.found.clear();
    }
    /// The recorded sounds, all of the same length.
    pub fn stop(&mut self) -> Vec<(String, Sound)> {
        let Some(t) = self.since.take() else { return vec![] };
        let secs = t.elapsed().as_secs_f64();
        let mut out = vec![];
        for s in self.list.iter_mut() {
            #[cfg(windows)]
            {
                s.program = None;
            }
            if let Some(mut st) = s.tap.store.lock().unwrap().take() {
                let len = (secs * st.rate as f64) as usize;
                st.ch.iter_mut().for_each(|c| c.resize(len, 0.0));
                out.push((s.name.clone(), Sound::new(st.rate, st.ch)));
            }
        }
        out
    }
}

/// The same sound at another rate.
pub fn resample(s: &Sound, rate: u32) -> Sound {
    if s.rate == rate {
        return s.clone();
    }
    let shared = Arc::new(Shared::default());
    shared.set(0..s.len(), false, 1.0, 0.0, 1.0);
    let mut r = Reader::new(s.clone(), shared, rate);
    r.full();
    let len = (s.len() as u64 * rate as u64 / s.rate as u64) as usize;
    let both: Vec<[f32; 2]> = (0..len).map(|_| r.next()).collect();
    Sound::new(rate, (0..s.ch.len().min(2)).map(|c| both.iter().map(|v| v[c]).collect()).collect())
}

/// All together; quieter where it would become too loud.
pub fn mix(list: &[(String, Sound)]) -> Option<Sound> {
    let rate = list.iter().map(|s| s.1.rate).max()?;
    let all: Vec<Sound> = list.iter().map(|s| resample(&s.1, rate)).collect();
    let (len, n) = (all.iter().map(Sound::len).max()?, all.iter().map(|s| s.ch.len()).max()?);
    let mut ch = vec![vec![0.0f32; len]; n];
    for s in &all {
        for (c, to) in ch.iter_mut().enumerate() {
            to.iter_mut().zip(s.ch[c.min(s.ch.len() - 1)].data.iter()).for_each(|(a, b)| *a += b);
        }
    }
    let top = ch.iter().flatten().fold(0f32, |m, v| m.max(v.abs()));
    if top > 1.0 {
        ch.iter_mut().flatten().for_each(|v| *v /= top);
    }
    Some(Sound::new(rate, ch))
}

/// The sound of single programs (Windows 10 version 2004 and later).
#[cfg(windows)]
mod win {
    use super::Tap;
    use std::mem::ManuallyDrop;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::core::{implement, Interface, Owned, Ref, Result, PWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, BLOB, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::System::Threading::{CreateEventW, GetCurrentThread, OpenProcess, QueryFullProcessImageNameW, SetThreadPriority, WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_TIME_CRITICAL};
    use windows::Win32::System::Variant::VT_BLOB;

    /// Number of the process, name, loudness now.
    type Heard = Vec<(u32, String, f32)>;

    /// Keeps the list of programs with sound up to date.
    pub struct Watch {
        list: Arc<Mutex<Heard>>,
        stop: Arc<AtomicBool>,
    }

    fn name(pid: u32) -> Option<String> {
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
            let _ = CloseHandle(h);
            r.ok()?;
        }
        let path = String::from_utf16_lossy(&b[..n as usize]);
        let stem = std::path::Path::new(&path).file_stem()?.to_string_lossy().into_owned();
        Some(match stem.to_lowercase().as_str() {
            "chrome" => "Google Chrome".into(),
            "msedge" => "Microsoft Edge".into(),
            "msedgewebview2" => "Web page inside a program".into(),
            "firefox" => "Firefox".into(),
            "vlc" => "VLC".into(),
            _ => stem[..1].to_uppercase() + &stem[1..],
        })
    }

    unsafe fn sessions() -> Result<Vec<(u32, String, IAudioMeterInformation)>> {
        let mut out: Vec<(u32, String, IAudioMeterInformation)> = vec![];
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devices = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for i in 0..devices.GetCount()? {
                let Ok(m) = devices.Item(i)?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let e = m.GetSessionEnumerator()?;
                for j in 0..e.GetCount()? {
                    let Ok(c) = e.GetSession(j) else { continue };
                    let (Ok(c2), Ok(meter)) = (c.cast::<IAudioSessionControl2>(), c.cast::<IAudioMeterInformation>()) else { continue };
                    let pid = c2.GetProcessId().unwrap_or(0);
                    if pid == 0 || pid == std::process::id() || c.GetState() == Ok(AudioSessionStateExpired) {
                        continue;
                    }
                    if let Some(n) = name(pid) {
                        out.push((pid, n, meter));
                    }
                }
            }
        }
        Ok(out)
    }

    impl Watch {
        pub fn start() -> Watch {
            let w = Watch { list: Arc::default(), stop: Arc::default() };
            let (list, stop) = (w.list.clone(), w.stop.clone());
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let mut now = vec![];
                let mut last: Option<Instant> = None;
                while !stop.load(Relaxed) {
                    if last.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                        now = unsafe { sessions() }.unwrap_or_default();
                        last = Some(Instant::now());
                    }
                    let mut heard: Heard = vec![];
                    for (pid, name, m) in &now {
                        let v = unsafe { m.GetPeakValue() }.unwrap_or(0.0);
                        match heard.iter_mut().find(|h| h.0 == *pid) {
                            Some(h) => h.2 = h.2.max(v),
                            None => heard.push((*pid, name.clone(), v)),
                        }
                    }
                    *list.lock().unwrap() = heard;
                    std::thread::sleep(Duration::from_millis(40));
                }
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

    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct Ready(mpsc::Sender<()>);
    impl IActivateAudioInterfaceCompletionHandler_Impl for Ready_Impl {
        fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
            let _ = self.0.send(());
            Ok(())
        }
    }

    /// Records one program with everything it started, until dropped.
    pub struct Capture {
        stop: Arc<AtomicBool>,
        problem: Arc<Mutex<Option<String>>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    unsafe fn client(pid: u32) -> Result<IAudioClient> {
        let mut p = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 { ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } },
        };
        // Never dropped: dropping would hand memory of this function back to Windows.
        let v = ManuallyDrop::new(PROPVARIANT { Anonymous: PROPVARIANT_0 { Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
            vt: VT_BLOB, wReserved1: 0, wReserved2: 0, wReserved3: 0,
            Anonymous: PROPVARIANT_0_0_0 { blob: BLOB { cbSize: size_of_val(&p) as u32, pBlobData: (&raw mut p).cast() } },
        }) } });
        let (tx, rx) = mpsc::channel();
        let ready: IActivateAudioInterfaceCompletionHandler = Ready(tx).into();
        unsafe {
            let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*v), &ready)?;
            // `p` must live until Windows is done with it.
            let _ = rx.recv();
            let (mut hr, mut got) = (windows::core::HRESULT(0), None);
            op.GetActivateResult(&mut hr, &mut got)?;
            hr.ok()?;
            got.ok_or(windows::core::Error::empty())?.cast()
        }
    }

    unsafe fn run(pid: u32, tap: &Tap, stop: &AtomicBool) -> Result<()> {
        let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: 48000, nAvgBytesPerSec: 48000 * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let c = client(pid)?;
            c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 4_000_000, 0, &f, None)?;
            let get: IAudioCaptureClient = c.GetService()?;
            let signal = Owned::new(CreateEventW(None, false, false, None)?);
            c.SetEventHandle(*signal)?;
            // Windows keeps only a few hundredths of a second: whoever comes late loses sound.
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
            c.Start()?;
            while !stop.load(Relaxed) {
                while get.GetNextPacketSize()? > 0 {
                    let (mut data, mut n, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                    get.GetBuffer(&mut data, &mut n, &mut flags, None, None)?;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        tap.push(&vec![0.0; n as usize * 2], 2);
                    } else {
                        tap.push(std::slice::from_raw_parts(data.cast::<f32>(), n as usize * 2), 2);
                    }
                    get.ReleaseBuffer(n)?;
                }
                WaitForSingleObject(*signal, 100);
            }
            c.Stop()
        }
    }

    impl Capture {
        pub fn start(pid: u32, tap: Arc<Tap>) -> Capture {
            let (stop, problem) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
            let (s, p) = (stop.clone(), problem.clone());
            let thread = std::thread::spawn(move || {
                if let Err(e) = unsafe { run(pid, &tap, &s) } {
                    *p.lock().unwrap() = Some(format!("Cannot be recorded alone ({:#010x}). Choose \"Everything the computer plays\"", e.code().0));
                }
            });
            Capture { stop, problem, thread: Some(thread) }
        }
        pub fn problem(&self) -> Option<String> {
            self.problem.lock().unwrap().clone()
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
}

/// Plays a tone nobody can hear (80 dB below full loudness) and records it: from the speakers and from this program alone.
/// Never opens a microphone.
pub fn selftest() -> Result<String, String> {
    use crate::player::Player;
    let tone: Vec<f32> = (0..48000 * 9).map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / 48000.0).sin() * 1e-4).collect();
    let d = cpal::default_host().default_output_device().ok_or("no speakers")?;
    let mut list = vec![Source::device(Kind::Speakers, &d, true)];
    if cfg!(windows) {
        list.push(Source::new(Kind::Program(std::process::id()), "this program".into(), ""));
    }
    list.iter_mut().for_each(|s| s.chosen = true);
    let mut r = Recorder { list, ..Recorder::demo() };
    r.start();
    std::thread::sleep(std::time::Duration::from_millis(1000));
    let s = Arc::new(Shared::default());
    s.set(0..tone.len(), false, 1.0, 0.0, 1.0);
    let p = Player::start(Sound::new(48000, vec![tone]), s)?;
    std::thread::sleep(std::time::Duration::from_millis(8000));
    drop(p);
    r.step(0.1);
    let problems: Vec<String> = r.list.iter().filter_map(|s| s.problem.clone()).collect();
    let mut text = String::new();
    let mut good = problems.is_empty();
    for (n, s) in r.stop() {
        // Strength and phase of the 1000 Hz tone in this 50th of a second.
        let at = |i: usize| {
            let (n, from) = (s.rate as usize / 50, i * s.rate as usize / 50);
            let (a, b) = s.ch[0].data[from..from + n].iter().enumerate().fold((0f64, 0f64), |(a, b), (k, v)| { let w = std::f64::consts::TAU * 1000.0 * (from + k) as f64 / s.rate as f64; (a + *v as f64 * w.cos(), b + *v as f64 * w.sin()) });
            (a.hypot(b) * 2.0 / n as f64, b.atan2(a))
        };
        let before = (10..40).map(|i| at(i).0).fold(0.0, f64::max);
        let during: Vec<(f64, f64)> = (100..400).map(at).collect();
        let level = during.iter().map(|v| v.0).sum::<f64>() / during.len() as f64;
        // Lost sound makes the phase jump; a hole makes the tone weak.
        let holes = during.windows(2).filter(|w| (w[0].1 - w[1].1).cos() < 0.95 || w[1].0 < level * 0.8).count();
        good &= (5e-5..2e-4).contains(&level) && before < level / 10.0 && holes == 0;
        text += &format!("{n}: {:.2} s at {} Hz, tone before {before:.1e}, while playing {level:.2e}, holes {holes}\n", s.seconds(s.len()), s.rate);
    }
    text += &problems.join("\n");
    if good { Ok(text) } else { Err(text) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gaps_become_silence_and_all_have_one_length() {
        let t = Tap::default();
        let ago = Instant::now() - std::time::Duration::from_secs(1);
        *t.store.lock().unwrap() = Some(Store { ch: vec![vec![]; 2], start: ago, last: ago, rate: 1000 });
        t.push(&[0.5, -0.5].repeat(100), 2);
        // A clock that runs behind, without a pause: nothing is put in.
        t.store.lock().unwrap().as_mut().unwrap().start = ago - std::time::Duration::from_secs(1);
        t.push(&[], 2);
        let s = t.store.lock().unwrap().take().unwrap();
        assert!((999..1100).contains(&s.ch[0].len()));
        assert_eq!((s.ch[0][10], *s.ch[0].last().unwrap(), *s.ch[1].last().unwrap()), (0.0, 0.5, -0.5));
    }
    #[test]
    fn mix_of_different_rates() {
        let tone = |rate: u32| Sound::new(rate, vec![(0..rate).map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / rate as f32).sin() * 0.4).collect()]);
        let m = mix(&[("a".into(), tone(48000)), ("b".into(), tone(44100))]).unwrap();
        assert_eq!((m.rate, m.len()), (48000, 48000));
        let worst = m.ch[0].data.iter().enumerate().skip(50).take(47000).map(|(i, v)| (v - 0.8 * (std::f32::consts::TAU * 440.0 * i as f32 / 48000.0).sin()).abs()).fold(0.0, f32::max);
        assert!(worst < 0.005, "{worst}");
        let loud = Sound::new(1000, vec![vec![0.9; 10]]);
        assert!(mix(&[("a".into(), loud.clone()), ("b".into(), loud)]).unwrap().loudest(0..10) <= 1.0);
    }
    #[test]
    fn find_prefers_the_program() {
        let mut r = Recorder::demo();
        for (s, b) in r.list.iter_mut().zip([0.2, 0.0, 0.3, 0.5, 0.9]) {
            s.best = b;
            s.least = 0.0;
        }
        r.pick();
        assert!(r.list[0].chosen && r.list.iter().filter(|s| s.chosen).count() == 1);
        r.list.iter_mut().for_each(|s| s.best = 0.0);
        r.pick();
        assert!(r.found.starts_with("No sound") && r.list[0].chosen);
    }
}
