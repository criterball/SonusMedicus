//! Stands by while something is recorded: keeps the computer awake (a screen that switches off takes its sound device with it),
//! and connects again when a device goes away or the computer plays on another one.

use super::*;

pub struct Guarded {
    pub tap: Arc<Tap>,
    pub kind: Kind,
    /// Follows the computer to the device it plays on.
    pub usual: bool,
    pub id: Option<String>,
    pub rate: u32,
    pub stream: Option<cpal::Stream>,
    /// The turn of the last remark about a device that stays away.
    pub told: u32,
}

pub struct Guard { stop: Arc<AtomicBool>, thread: Option<std::thread::JoinHandle<()>> }

impl Guard {
    pub fn start(mut list: Vec<Guarded>) -> Guard {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let thread = std::thread::spawn(move || {
            let _awake = Awake::new();
            let h = cpal::default_host();
            let mut turn = 0u32;
            let mut before = slept();
            while !s.load(Relaxed) {
                let (now, was) = (slept(), before);
                before = now;
                for g in &mut list {
                    if now - was > 2.0 {
                        g.tap.note(&format!("The computer slept for {}. The recording rested meanwhile.", if now - was < 90.0 { format!("{:.0} seconds", now - was) } else { format!("{:.0} minutes", (now - was) / 60.0) }));
                    }
                    g.look(&h, turn);
                }
                turn += 1;
                std::thread::park_timeout(Duration::from_millis(250));
            }
        });
        Guard { stop, thread: Some(thread) }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

/// Where the computer plays now.
fn now_playing_on(h: &cpal::Host) -> Option<String> {
    let id = h.default_output_device()?.id().ok()?.to_string();
    Some(if cfg!(target_os = "linux") { id + ".monitor" } else { id })
}

impl Guarded {
    fn look(&mut self, h: &cpal::Host, turn: u32) {
        if self.tap.lost.swap(false, Relaxed) && self.stream.take().is_some() {
            self.tap.away.store(true, Relaxed);
            self.tap.note("The sound device went away.");
        }
        if self.usual && self.stream.is_some() && turn % 4 == 3 && let Some(now) = now_playing_on(h) && self.id.as_ref() != Some(&now) {
            self.stream = None;
            self.tap.away.store(true, Relaxed);
            self.tap.note("The computer now plays on another device.");
        }
        if self.tap.away.load(Relaxed) && self.stream.is_none() && turn.is_multiple_of(2) {
            // Asked anew: the old connection to the sound system may be dead itself.
            let h = &cpal::default_host();
            let id = |d: &cpal::Device| d.id().ok().map(|i| i.to_string());
            let found = if self.kind == Kind::Mic {
                h.input_devices().into_iter().flatten().find(|d| id(d) == self.id)
            } else {
                heard(h).into_iter().find(|d| if self.usual { d.1 } else { id(&d.0) == self.id }).map(|d| d.0)
            };
            let r = found.ok_or("It is not there.".to_string()).and_then(|d| open(self.kind, &d, &self.tap, Some(self.rate)).1.map(|s| (d, s)).map_err(|e| e.to_string()));
            // Every ten seconds is often enough to read.
            if let Err(e) = &r && turn.saturating_sub(self.told) >= 40 {
                self.told = turn;
                self.tap.note(&format!("Cannot connect again yet: {e}"));
            }
            if let Ok((d, st)) = r {
                self.id = id(&d);
                self.stream = Some(st);
                // An old message belongs to the old connection.
                self.tap.lost.store(false, Relaxed);
                self.tap.away.store(false, Relaxed);
                self.tap.note(&format!("Connected again: {}.", d.description().map_or("device".into(), |d| d.name().trim_start_matches("Monitor of ").to_string())));
            }
        }
    }
}

/// No sleep and no dark screen until this is dropped.
struct Awake(
    #[cfg(target_os = "macos")] Option<std::process::Child>,
    /// The desktop forgets the wish when this connection closes, even after a crash.
    #[cfg(target_os = "linux")] #[allow(dead_code)] Option<zbus::blocking::Connection>,
);

impl Awake {
    #[cfg(windows)]
    fn new() -> Awake {
        use windows::Win32::System::Power::*;
        // Holds for this thread until it says otherwise or ends.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
        Awake()
    }
    /// A small program of the system does it; it ends with this one, even after a crash.
    #[cfg(target_os = "macos")]
    fn new() -> Awake {
        use std::process::Stdio;
        Awake(std::process::Command::new("/usr/bin/caffeinate").args(["-d", "-i", "-w", &std::process::id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok())
    }
    #[cfg(target_os = "linux")]
    fn new() -> Awake {
        let ask = || -> zbus::Result<zbus::blocking::Connection> {
            let c = zbus::blocking::Connection::session()?;
            let s = "org.freedesktop.ScreenSaver";
            c.call_method(Some(s), "/org/freedesktop/ScreenSaver", Some(s), "Inhibit", &(crate::NAME, "Recording sound"))?;
            Ok(c)
        };
        Awake(ask().ok())
    }
}
impl Drop for Awake {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::System::Power::*;
            SetThreadExecutionState(ES_CONTINUOUS);
        }
        #[cfg(target_os = "macos")]
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
