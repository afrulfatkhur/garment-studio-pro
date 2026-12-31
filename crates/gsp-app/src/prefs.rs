//! Per-user settings and where they live.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub dark: bool,
    pub recent: Vec<PathBuf>,
    pub show_2d: bool,
    pub show_3d: bool,
    pub show_list: bool,
    pub show_props: bool,
    /// Put the 2D window on the left.
    pub swap: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { dark: false, recent: vec![], show_2d: true, show_3d: true, show_list: true, show_props: true, swap: false }
    }
}

pub fn dir() -> PathBuf {
    let var = |k| std::env::var_os(k).map(PathBuf::from);
    let base = if cfg!(windows) { var("APPDATA") } else { var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share"))) };
    base.unwrap_or_else(std::env::temp_dir).join("GarmentStudioPro")
}

pub fn autosave_path() -> PathBuf {
    dir().join("recovery.gsp")
}

impl Prefs {
    pub fn load() -> Prefs {
        std::fs::read(dir().join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn store(&self) {
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(dir())?;
            std::fs::write(dir().join("settings.json"), serde_json::to_vec_pretty(self)?)
        };
        if let Err(e) = write() {
            log::warn!("settings not saved: {e}");
        }
    }

    pub fn remember(&mut self, p: &Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.to_path_buf());
        self.recent.truncate(8);
    }
}
