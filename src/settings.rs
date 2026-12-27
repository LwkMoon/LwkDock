//! Settings, stored as JSON in `%APPDATA%\LwkDock\settings.json`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Hide {
    /// When a window needs the room.
    Smart,
    Never,
    Always,
}

/// An app that stays in the dock.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pin {
    pub name: String,
    /// What is opened: a shortcut, a program, or "shell:AppsFolder\...".
    pub path: String,
    /// The program behind it, to recognise its windows.
    pub exe: String,
    /// The id that Windows groups windows by, if it has one.
    pub app_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// "gold-moon" or "clear".
    pub theme: String,
    pub icon_size: f32,
    /// 0 = off, 1 = twice as large under the cursor.
    pub magnification: f32,
    /// 0 = clear, 1 = nearly solid.
    pub glass: f32,
    pub hide: Hide,
    /// Names above the icons.
    pub labels: bool,
    /// A rounded tile behind every icon.
    pub tiles: bool,
    /// Nothing here yet: take over what is pinned to the taskbar.
    pub pins: Option<Vec<Pin>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "gold-moon".into(),
            icon_size: 44.0,
            magnification: 0.55,
            glass: 0.55,
            hide: Hide::Smart,
            labels: true,
            tiles: false,
            pins: None,
        }
    }
}

pub const SIZES: (f32, f32) = (32.0, 72.0);

impl Settings {
    /// A typo in the file must not break the dock.
    fn sane(mut self) -> Self {
        let d = Self::default();
        let limit = |v: f32, lo: f32, hi: f32, or: f32| if v.is_finite() { v.clamp(lo, hi) } else { or };
        self.icon_size = limit(self.icon_size, SIZES.0, SIZES.1, d.icon_size);
        self.magnification = limit(self.magnification, 0.0, 1.0, d.magnification);
        self.glass = limit(self.glass, 0.0, 1.0, d.glass);
        self
    }
}

fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LWKDOCK_DIR") {
        return d.into();
    }
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into()).join("LwkDock")
}

pub fn load() -> Settings {
    let path = dir().join("settings.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return Settings::default() };
    match serde_json::from_str::<Settings>(&text) {
        Ok(s) => s.sane(),
        Err(e) => {
            // Keep the file, so nothing that was typed by hand is lost.
            log!("settings.json: {e}");
            let _ = std::fs::rename(&path, dir().join("settings.broken.json"));
            Settings::default()
        }
    }
}

pub fn save(s: &Settings) {
    let _ = std::fs::create_dir_all(dir());
    let Ok(text) = serde_json::to_string_pretty(s) else { return };
    // Written next to it first, so a power cut cannot leave half a file.
    let new = dir().join("settings.json.new");
    if std::fs::write(&new, text).is_ok() {
        let _ = std::fs::rename(&new, dir().join("settings.json"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_silly_values_are_repaired() {
        let s: Settings = serde_json::from_str(r#"{"icon_size": 4000, "theme": "clear"}"#).unwrap();
        let s = s.sane();
        assert_eq!((s.icon_size, s.theme.as_str(), s.hide), (SIZES.1, "clear", Hide::Smart));
        assert!(s.pins.is_none());
    }

    #[test]
    fn survives_a_round_trip() {
        let s = Settings { pins: Some(vec![Pin { name: "A".into(), ..Default::default() }]), ..Default::default() };
        assert_eq!(serde_json::from_str::<Settings>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
    }
}
