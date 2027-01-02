//! The two rows of buttons in the full view: which ones, and in what order. The user can change both.

use crate::app::Cmd;
use crate::effects::{self, GROUPS};
use crate::icons;

#[derive(Clone, Copy, PartialEq)]
pub enum Tint { Text, Accent, Green, Red, Yellow, Faint }

pub struct Tool {
    pub id: &'static str,
    pub cmd: Cmd,
    pub icon: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub tint: Tint,
}

const fn t(id: &'static str, cmd: Cmd, icon: &'static str, label: &'static str, hint: &'static str, tint: Tint) -> Tool {
    Tool { id, cmd, icon, label, hint, tint }
}

/// Every button there is for the first row.
pub const TOOLS: &[Tool] = &[
    t("open", Cmd::Open, icons::OPEN, "Open", "Open sound files", Tint::Yellow),
    t("new", Cmd::New, icons::NEW, "New", "Start with an empty sound", Tint::Text),
    t("save", Cmd::Save, icons::SAVE, "Save", "Save as MP3, WAV, FLAC and more", Tint::Accent),
    t("project", Cmd::Project, icons::SAVE, "Project", "Save unfinished work: sound, markers and list of songs in one file (Ctrl+Shift+S)", Tint::Yellow),
    t("record", Cmd::Record, icons::RECORD, "Record", "Record from a microphone, a program or the whole computer", Tint::Red),
    t("split", Cmd::Split, icons::CUT, "Split", "Cut a recording into songs, name them and save them all", Tint::Yellow),
    t("undo", Cmd::Undo, icons::UNDO, "Undo", "Take back the last step (Ctrl+Z)", Tint::Accent),
    t("redo", Cmd::Redo, icons::REDO, "Redo", "Do it again (Ctrl+Y)", Tint::Accent),
    t("cut", Cmd::Cut, icons::CUT, "Cut", "Take the chosen part out, to paste it somewhere else", Tint::Text),
    t("copy", Cmd::Copy, icons::COPY, "Copy", "Copy the chosen part", Tint::Text),
    t("paste", Cmd::Paste, icons::PASTE, "Paste", "Put it in at the yellow line", Tint::Text),
    t("paste_new", Cmd::PasteNew, icons::PASTE_NEW, "P. new", "Paste as a new sound", Tint::Text),
    t("mix", Cmd::Mix, icons::MIX, "Mix", "Mix over what is there (Ctrl+M)", Tint::Text),
    t("delete", Cmd::Delete, icons::TRASH, "Delete", "Throw the chosen part away", Tint::Red),
    t("trim", Cmd::Trim, icons::TRIM, "Trim", "Keep only the chosen part, remove the rest", Tint::Green),
    t("all", Cmd::SelectAll, icons::SELECT_ALL, "All", "Select everything (Ctrl+A)", Tint::Accent),
    t("none", Cmd::SelectNone, icons::X, "None", "Select nothing", Tint::Faint),
    t("zoom_sel", Cmd::ZoomSelect, icons::ZOOM_SEL, "Z. sel", "Show the chosen part", Tint::Text),
    t("zoom_in", Cmd::ZoomIn, icons::ZOOM_IN, "In", "Closer (mouse wheel)", Tint::Text),
    t("zoom_out", Cmd::ZoomOut, icons::ZOOM_OUT, "Out", "Further away (mouse wheel)", Tint::Text),
    t("zoom_all", Cmd::ZoomAll, icons::ZOOM_ALL, "Z. all", "Show the whole sound", Tint::Text),
    t("close", Cmd::Close, icons::X, "Close", "Close this sound", Tint::Red),
    t("settings", Cmd::Settings, icons::SETTINGS, "Settings", "Colours, letters, meters", Tint::Faint),
];

const USUAL: &str = "open new save | undo redo | cut copy paste paste_new mix delete trim | all none | zoom_sel zoom_in zoom_out zoom_all";
pub const GAP: &str = "|";

pub fn tool(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id)
}
pub fn effect(id: &str) -> Option<&'static effects::Effect> {
    effects::ALL.iter().find(|e| format!("{:?}", e.kind) == id)
}

/// The usual row: 0 the tools, 1 the effects.
pub fn usual(row: usize) -> Vec<String> {
    if row == 0 {
        return USUAL.split(' ').map(String::from).collect();
    }
    let mut v = vec![];
    for g in GROUPS {
        if !v.is_empty() {
            v.push(GAP.to_string());
        }
        v.extend(effects::ALL.iter().filter(|e| e.group == g).map(|e| format!("{:?}", e.kind)));
    }
    v
}

/// Everything that can be in a row.
pub fn every(row: usize) -> Vec<String> {
    if row == 0 { TOOLS.iter().map(|t| t.id.to_string()).collect() } else { effects::ALL.iter().map(|e| format!("{:?}", e.kind)).collect() }
}

/// Icon and full name.
pub fn show(row: usize, id: &str) -> (&'static str, &'static str) {
    if row == 0 { tool(id).map_or(("", "Gap"), |t| (t.icon, if t.label.contains('.') { t.hint } else { t.label })) } else { effect(id).map_or(("", "Gap"), |e| (e.icon, e.studio)) }
}

/// Moves the entry at `from` so that it stands before the one now at `to` (the length: at the end).
pub fn shift(v: &mut Vec<String>, from: usize, to: usize) {
    if from < v.len() && to <= v.len() {
        let x = v.remove(from);
        v.insert(if to > from { to - 1 } else { to }, x);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_are_known() {
        for row in 0..2 {
            for id in usual(row) {
                assert!(id == GAP || every(row).contains(&id), "{id}");
            }
        }
        let mut v: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        shift(&mut v, 0, 3);
        assert_eq!(v, ["b", "c", "a"]);
        shift(&mut v, 2, 0);
        assert_eq!(v, ["a", "b", "c"]);
        shift(&mut v, 0, 1);
        assert_eq!(v, ["a", "b", "c"]);
    }
}
