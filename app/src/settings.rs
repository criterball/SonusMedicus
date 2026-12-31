//! What the program remembers. The file lies beside the program: it stays portable.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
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
}

impl Default for Settings {
    fn default() -> Self {
        Settings { theme: "cobalt".into(), face: "clean".into(), letters: 1.0, zoom: 1.0, full: false, lamp: "warm".into(), visual: "bars".into(), ai: false, windows: false, tools: vec![], effects: vec![] }
    }
}

fn file() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("SonusMedicusData").join("settings.json"))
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
