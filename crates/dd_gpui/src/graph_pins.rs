//! Local graph pins: saved per vault, keyed by note path, never written into notes.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const LAYOUT_FILE: &str = "graph-layout.toml";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphLayoutFile {
    #[serde(default)]
    pub pins: BTreeMap<String, PinPos>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinPos {
    pub x: f32,
    pub y: f32,
}

impl GraphLayoutFile {
    pub fn path(meta_dir: &Path) -> std::path::PathBuf {
        meta_dir.join(LAYOUT_FILE)
    }

    pub fn load(meta_dir: &Path) -> Self {
        let raw = fs::read_to_string(Self::path(meta_dir)).unwrap_or_default();
        toml::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, meta_dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(meta_dir)?;
        let body = toml::to_string_pretty(self).unwrap_or_else(|_| String::from("pins = {}\n"));
        let file = Self::path(meta_dir);
        let tmp = file.with_extension("toml.tmp");
        fs::write(&tmp, body)?;
        fs::rename(&tmp, &file)?;
        Ok(())
    }

    /// Drop pins whose notes were moved or deleted.
    pub fn retain_existing(&mut self, live_paths: &HashSet<String>) {
        self.pins.retain(|path, _| live_paths.contains(path));
    }
}

pub fn is_click(dx: f32, dy: f32) -> bool {
    dx.hypot(dy) < 4.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_under_four_pixels_is_a_click() {
        assert!(is_click(0.0, 0.0));
        assert!(is_click(3.0, 0.0));
        assert!(is_click(2.0, 2.0));
        assert!(!is_click(4.0, 0.0));
        assert!(!is_click(3.0, 3.0));
    }

    #[test]
    fn pins_round_trip_and_drop_missing_notes() {
        let dir = tempfile_dir();
        let mut file = GraphLayoutFile::default();
        file.pins
            .insert("notes/a.md".into(), PinPos { x: 12.5, y: -4.0 });
        file.pins
            .insert("notes/gone.md".into(), PinPos { x: 1.0, y: 2.0 });
        file.save(&dir).unwrap();
        let mut loaded = GraphLayoutFile::load(&dir);
        assert_eq!(loaded.pins["notes/a.md"].x, 12.5);
        let live = HashSet::from(["notes/a.md".into()]);
        loaded.retain_existing(&live);
        assert!(loaded.pins.contains_key("notes/a.md"));
        assert!(!loaded.pins.contains_key("notes/gone.md"));
        loaded.save(&dir).unwrap();
        let again = GraphLayoutFile::load(&dir);
        assert_eq!(again.pins.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    fn tempfile_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dd-vault-graph-pins-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
