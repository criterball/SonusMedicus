//! What the program remembers. The file lies beside the program: it stays portable.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// The warning at the first start was accepted.
    pub agreed: bool,
    pub theme: String,
    pub face: String,
    pub letters: f32,
    pub zoom: f32,
    pub full: bool,
    pub lamp: String,
    pub visual: String,
    pub ai: bool,
    /// Every sound in a window of its own, instead of tabs.
    pub windows: bool,
    /// Buttons of the full view in the order of the user; "|" is a gap. Empty: the usual ones.
    pub tools: Vec<String>,
    pub effects: Vec<String>,
    pub save: crate::save::Options,
    pub record: crate::live::Options,
    pub split: crate::split::Way,
    /// Where converted files go; None: beside the old ones.
    pub convert_to: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { agreed: false, theme: "cobalt".into(), face: "clean".into(), letters: 1.0, zoom: 1.0, full: false, lamp: "warm".into(), visual: "bars".into(), ai: false, windows: false, tools: vec![], effects: vec![], save: Default::default(), record: Default::default(), split: Default::default(), convert_to: None }
    }
}

/// Everything the program stores lies here.
pub fn folder() -> Option<PathBuf> {
    static HERE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    HERE.get_or_init(find).clone()
}

/// Beside the AppImage or the program. A program installed for everybody keeps its things in the user's own folder.
#[cfg(target_os = "linux")]
fn find() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // Only if this is really that AppImage, and not a program started by another one.
    let image = std::env::var_os("APPDIR").filter(|d| exe.starts_with(d)).and_then(|_| std::env::var_os("APPIMAGE")).map(PathBuf::from);
    let beside = image.as_deref().unwrap_or(&exe).parent()?;
    let d = beside.join("SonusMedicusData");
    if !beside.starts_with("/usr") && !beside.starts_with("/opt") && std::fs::create_dir_all(&d).is_ok() {
        return Some(d);
    }
    let own = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    Some(own.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?.join("SonusMedicus"))
}
#[cfg(windows)]
fn find() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("SonusMedicusData"))
}
/// Beside SonusMedicus.app, never inside it. An app among the Applications, or one in a place where nothing can be written,
/// keeps its things in the user's Library.
#[cfg(target_os = "macos")]
fn find() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let beside = exe.ancestors().find(|a| a.extension().is_some_and(|x| x == "app")).unwrap_or(&exe).parent()?;
    let d = beside.join("SonusMedicusData");
    if beside != std::path::Path::new("/Applications") && std::fs::create_dir_all(&d).is_ok() {
        return Some(d);
    }
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/SonusMedicus"))
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("settings.json"))
}

impl Settings {
    pub fn load() -> Settings {
        let mut s: Settings = file().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        s.letters = s.letters.clamp(0.8, 1.6);
        s.zoom = s.zoom.clamp(0.7, 2.0);
        s
    }
    pub fn save(&self) -> Result<(), String> {
        let f = file().ok_or("no program folder")?;
        std::fs::create_dir_all(f.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(f, serde_json::to_vec_pretty(self).unwrap()).map_err(|e| e.to_string())
    }
}
