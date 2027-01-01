//! What Windows itself can open (WMA, sound of AVI and WMV films and more) and its maker of M4A files.

use crate::files::Progress;
use crate::sound::Sound;
use std::path::Path;

#[cfg(target_os = "linux")]
pub use lin::{m4a, open, save_m4a};
/// Can M4A files be made here?
#[cfg(not(target_os = "linux"))]
pub fn m4a() -> bool {
    true
}
#[cfg(windows)]
pub use win::{open, save_m4a};
#[cfg(target_os = "macos")]
pub use mac::{newer, open, quit_asks, save_m4a};

/// How much room the disk of this folder has left.
pub fn free(folder: &Path) -> Option<u64> {
    let there = folder.ancestors().find(|f| f.is_dir())?;
    #[cfg(windows)]
    {
        let mut n = 0;
        unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&windows::core::HSTRING::from(there), Some(&mut n), None, None) }.ok()?;
        Some(n)
    }
    #[cfg(unix)]
    {
        let p = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(there.as_os_str())).ok()?;
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        (unsafe { libc::statvfs(p.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
    }
}

/// Keys and names as they are called on this system.
pub fn words(s: &str) -> String {
    if cfg!(target_os = "macos") { s.replace("Ctrl+", "Cmd+") } else { s.into() }
}

/// A file that goes away by itself.
#[cfg(unix)]
struct Passing(std::path::PathBuf);
#[cfg(unix)]
impl Passing {
    fn new() -> Passing {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        Passing(std::env::temp_dir().join(format!("SonusMedicus-{}-{}.wav", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))))
    }
}
#[cfg(unix)]
impl Drop for Passing {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Waits for a converter; the user can stop it.
#[cfg(unix)]
fn convert(c: &mut std::process::Command, who: &str, p: &Progress) -> Result<(), String> {
    use std::process::Stdio;
    let bad = |e: std::io::Error| format!("{who} did not work: {e}");
    let mut c = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(bad)?;
    loop {
        if let Some(s) = c.try_wait().map_err(bad)? {
            return if s.success() { Ok(()) } else { Err(format!("{who} did not accept this sound.")) };
        }
        if p.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = c.kill();
            let _ = c.wait();
            return Err(String::new());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn plain_wav(s: &Sound, to: &Path, p: &Progress) -> Result<(), String> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(to).map_err(crate::files::plain)?);
    crate::save::write(s, &crate::save::Options { format: crate::save::Format::Wav, ..Default::default() }, &mut f, p)?;
    f.into_inner().map(|_| ()).map_err(|e| crate::files::plain(e.into_error()))
}

/// Linux: with ffmpeg, if it is installed.
#[cfg(target_os = "linux")]
mod lin {
    use super::*;
    use std::process::Command;

    fn ffmpeg() -> Option<&'static Path> {
        static AT: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        AT.get_or_init(|| std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("ffmpeg")).find(|f| f.is_file())).as_deref()
    }
    pub fn m4a() -> bool {
        ffmpeg().is_some()
    }
    const NONE: &str = "This kind of file needs the program ffmpeg. Install it with the software manager of your system, then start SonusMedicus again.";

    pub fn open(path: &Path, p: &Progress) -> Result<Sound, String> {
        let t = Passing::new();
        // "file:" so that a name can never be taken for anything else.
        let mut from = std::ffi::OsString::from("file:");
        from.push(std::path::absolute(path).map_err(crate::files::plain)?);
        convert(Command::new(ffmpeg().ok_or(NONE)?).args(["-nostdin", "-v", "error", "-y", "-i"]).arg(from).args(["-map", "0:a:0", "-c:a", "pcm_f32le", "-f", "wav"]).arg(&t.0), "ffmpeg", p)?;
        crate::files::open(&t.0, p).map(|s| s.0)
    }
    pub fn save_m4a(s: &Sound, kbps: u32, path: &Path, p: &Progress) -> Result<(), String> {
        let at = ffmpeg().ok_or(NONE)?;
        let t = Passing(path.with_extension("wav.part"));
        plain_wav(&if s.rate > 48000 { s.at_rate(48000) } else { s.clone() }, &t.0, p)?;
        let mut to = std::ffi::OsString::from("file:");
        to.push(std::path::absolute(path).map_err(crate::files::plain)?);
        convert(Command::new(at).args(["-nostdin", "-v", "error", "-y", "-i"]).arg(&t.0).args(["-map", "0:a:0", "-map_metadata", "-1", "-c:a", "aac", "-b:a", &format!("{kbps}k"), "-f", "ipod"]).arg(to), "ffmpeg", p)
    }
}

/// macOS brings a converter of its own, /usr/bin/afconvert.
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::process::Command;

    fn convert(args: &[&str], from: &Path, to: &Path, p: &Progress) -> Result<(), String> {
        super::convert(Command::new("/usr/bin/afconvert").args(args).arg(from).arg(to), "The converter of macOS", p)
    }

    pub fn open(path: &Path, p: &Progress) -> Result<Sound, String> {
        let t = Passing::new();
        convert(&["-f", "WAVE", "-d", "LEF32"], path, &t.0, p)?;
        crate::files::open(&t.0, p).map(|s| s.0)
    }

    pub fn save_m4a(s: &Sound, kbps: u32, path: &Path, p: &Progress) -> Result<(), String> {
        let t = Passing(path.with_extension("wav.part"));
        let s = if s.rate > 48000 { s.at_rate(48000) } else { s.clone() };
        plain_wav(&s, &t.0, p)?;
        // Small rates and one channel allow less than the wanted number.
        let mut r = Ok(());
        for k in [kbps, kbps * 2 / 3, kbps / 2, kbps / 4, 32, 16] {
            r = convert(&["-f", "m4af", "-d", "aac", "-q", "127", "-s", "0", "-b", &(k * 1000).to_string()], &t.0, path, p);
            if r.as_ref().err().is_none_or(|e: &String| e.is_empty()) {
                break;
            }
        }
        r
    }

    /// Is this macOS at least so new?
    pub fn newer(major: isize, minor: isize) -> bool {
        let v = objc2_foundation::NSOperatingSystemVersion { majorVersion: major, minorVersion: minor, patchVersion: 0 };
        objc2_foundation::NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(v)
    }

    /// "Quit" in the menu would end the program at once; so it closes the window instead, which asks about unsaved sounds.
    pub fn quit_asks() {
        use objc2::sel;
        let Some(m) = objc2::MainThreadMarker::new() else { return };
        let Some(menu) = objc2_app_kit::NSApplication::sharedApplication(m).mainMenu() else { return };
        for top in menu.itemArray().iter() {
            let Some(sub) = top.submenu() else { continue };
            for i in sub.itemArray().iter() {
                if i.action() == Some(sel!(terminate:)) {
                    unsafe { i.setAction(Some(sel!(performClose:))) };
                }
            }
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;
    use windows::core::{Result as Win, HSTRING};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    /// Media Foundation, as long as this lives.
    struct Started(bool);
    impl Started {
        fn new() -> Win<Started> {
            unsafe {
                let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                let s = Started(com);
                MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
                Ok(s)
            }
        }
    }
    impl Drop for Started {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
                if self.0 {
                    CoUninitialize();
                }
            }
        }
    }

    pub fn open(path: &Path, p: &Progress) -> Result<Sound, String> {
        let _on = Started::new().map_err(|e| e.message())?;
        let (rate, ch) = read(path, p).map_err(|e| e.message())?;
        if p.cancel.load(Relaxed) {
            return Err(String::new());
        }
        if rate == 0 || ch.first().is_none_or(Vec::is_empty) {
            return Err("no sound".into());
        }
        Ok(Sound::new(rate, ch))
    }

    fn read(path: &Path, p: &Progress) -> Win<(u32, Vec<Vec<f32>>)> {
        const SOUND: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        unsafe {
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path), None)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(SOUND, true)?;
            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            r.SetCurrentMediaType(SOUND, None, &want)?;
            let long = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok().and_then(|v| u64::try_from(&v).ok()).unwrap_or(0).max(1);
            let kind = || -> Win<(u32, usize)> {
                let t = r.GetCurrentMediaType(SOUND)?;
                Ok((t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?, t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?.max(1) as usize))
            };
            let (mut rate, mut n) = kind()?;
            let mut ch = vec![vec![]; n];
            while !p.cancel.load(Relaxed) {
                let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
                r.ReadSample(SOUND, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    let now = kind()?;
                    if now != (rate, n) {
                        if ch[0].is_empty() {
                            (rate, n) = now;
                            ch = vec![vec![]; n];
                        } else {
                            break;
                        }
                    }
                }
                if let Some(s) = sample {
                    let b = s.ConvertToContiguousBuffer()?;
                    let (mut data, mut len) = (std::ptr::null_mut(), 0u32);
                    b.Lock(&mut data, None, Some(&mut len))?;
                    let bytes = std::slice::from_raw_parts(data, len as usize);
                    for f in bytes.chunks_exact(4 * n) {
                        for (c, v) in ch.iter_mut().zip(f.chunks_exact(4)) {
                            let v = f32::from_le_bytes([v[0], v[1], v[2], v[3]]);
                            c.push(if v.is_finite() { v } else { 0.0 });
                        }
                    }
                    b.Unlock()?;
                    p.done.store((time as u64 / (long / 1000).max(1)).min(999) as u32, Relaxed);
                }
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
                    break;
                }
            }
            Ok((rate, ch))
        }
    }

    /// `kbps`: 96, 128, 160 or 192; the sound has 44100 or 48000 Hz and one or two channels.
    pub fn save_m4a(s: &Sound, kbps: u32, path: &Path, p: &Progress) -> Result<(), String> {
        let bad = |e: windows::core::Error| format!("Windows could not make the M4A file: {}", e.message());
        let _on = Started::new().map_err(bad)?;
        write(s, kbps, path, p).map_err(bad)?;
        if p.cancel.load(Relaxed) { Err(String::new()) } else { Ok(()) }
    }

    fn write(s: &Sound, kbps: u32, path: &Path, p: &Progress) -> Win<()> {
        unsafe {
            let how = {
                let mut a = None;
                MFCreateAttributes(&mut a, 1)?;
                a.unwrap()
            };
            // The name ends in .part while it is written, so the kind must be told.
            how.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            let w = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &how)?;
            let n = s.ch.len() as u32;
            let kind = |of: &windows::core::GUID| -> Win<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, of)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, s.rate)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, n)?;
                Ok(t)
            };
            let to = kind(&MFAudioFormat_AAC)?;
            to.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kbps * 125)?;
            let line = w.AddStream(&to)?;
            let from = kind(&MFAudioFormat_PCM)?;
            from.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, n * 2)?;
            from.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, n * 2 * s.rate)?;
            w.SetInputMediaType(line, &from, None)?;
            w.BeginWriting()?;
            let time = |i: usize| (i as u64 * 10_000_000 / s.rate as u64) as i64;
            for a in (0..s.len()).step_by(16384) {
                p.done.store((a as u64 * 1000 / s.len() as u64) as u32, Relaxed);
                if p.cancel.load(Relaxed) {
                    return Ok(());
                }
                let b = (a + 16384).min(s.len());
                let bytes: Vec<u8> = (a..b).flat_map(|i| s.ch.iter().map(move |c| c.data[i])).flat_map(|v| ((v * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect();
                let buf = MFCreateMemoryBuffer(bytes.len() as u32)?;
                let mut to = std::ptr::null_mut();
                buf.Lock(&mut to, None, None)?;
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
                buf.Unlock()?;
                buf.SetCurrentLength(bytes.len() as u32)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buf)?;
                sample.SetSampleTime(time(a))?;
                sample.SetSampleDuration(time(b) - time(a))?;
                w.WriteSample(line, &sample)?;
            }
            w.Finalize()
        }
    }
}
