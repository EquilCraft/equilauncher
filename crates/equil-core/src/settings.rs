//! The player's own settings: RAM, debug and the remembered account,
//! profile and mod choices. They live in `<data>/settings.json`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::atomic::write_atomic;
use crate::data_dir::Layout;

const SETTINGS_FILE: &str = "settings.json";
const DEFAULT_RAM_MIB: u32 = 4096;
const MIB: u64 = 1024 * 1024;

/// Granularity of the RAM slider.
pub const RAM_STEP_MIB: u32 = 512;
const RAM_FLOOR_MIB: u32 = 1024;

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("cannot encode the settings: {0}")]
    Encode(serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Memory for the game, in MiB.
    pub ram_mib: u32,
    /// Shows the game logs, and keeps the launcher on screen while a game runs.
    pub debug: bool,
    /// The account used last.
    pub account: Option<Uuid>,
    /// The profile id picked last.
    pub profile: Option<String>,
    /// Per profile id, per mod id: the player's choice.
    pub mods: BTreeMap<String, BTreeMap<String, bool>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ram_mib: DEFAULT_RAM_MIB,
            debug: false,
            account: None,
            profile: None,
            mods: BTreeMap::new(),
        }
    }
}

fn settings_path(layout: &Layout) -> PathBuf {
    layout.root().join(SETTINGS_FILE)
}

/// Reads the settings. A field missing from the file takes its default; a
/// missing or unreadable file gives the defaults (the latter with a warning).
/// Fields the launcher no longer has are ignored.
pub fn load(layout: &Layout) -> Settings {
    let defaults = Settings::default();
    let path = settings_path(layout);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return defaults,
        Err(e) => {
            tracing::warn!("cannot read {}: {e}; using the defaults", path.display());
            return defaults;
        }
    };
    match parse(&text, &defaults) {
        Ok(settings) => settings,
        Err(e) => {
            tracing::warn!("cannot parse {}: {e}; using the defaults", path.display());
            defaults
        }
    }
}

fn parse(text: &str, defaults: &Settings) -> Result<Settings, serde_json::Error> {
    let from_file: Value = serde_json::from_str(text)?;
    let mut merged = serde_json::to_value(defaults)?;
    if let (Value::Object(base), Value::Object(file)) = (&mut merged, from_file) {
        for (key, value) in file {
            base.insert(key, value);
        }
    }
    serde_json::from_value(merged)
}

/// Writes the settings atomically.
pub fn save(layout: &Layout, settings: &Settings) -> Result<(), SettingsError> {
    let path = settings_path(layout);
    let mut bytes = serde_json::to_vec_pretty(settings).map_err(SettingsError::Encode)?;
    bytes.push(b'\n');
    let io_err = |source| SettingsError::Io {
        path: path.clone(),
        source,
    };
    fs::create_dir_all(layout.root()).map_err(io_err)?;
    write_atomic(&path, &bytes, false).map_err(io_err)
}

/// The range of the RAM slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RamBounds {
    pub min_mib: u32,
    pub max_mib: u32,
}

impl RamBounds {
    /// `mib` moved inside the bounds and rounded down to the step.
    pub fn clamp(&self, mib: u32) -> u32 {
        let inside = mib.clamp(self.min_mib, self.max_mib);
        (inside / RAM_STEP_MIB * RAM_STEP_MIB).max(self.min_mib)
    }

    /// There is nothing to choose: the machine has no more than the minimum.
    pub fn is_fixed(&self) -> bool {
        self.min_mib >= self.max_mib
    }
}

/// `min(cap, physical × share / 100)` rounded down to the step; the floor is
/// 1 GiB, and when the maximum falls below it the bounds are fixed there.
pub fn ram_bounds(physical_bytes: u64, cap_mib: u32, share_percent: u32) -> RamBounds {
    let share_mib = physical_bytes / MIB * u64::from(share_percent) / 100;
    let max = u32::try_from(share_mib.min(u64::from(cap_mib))).unwrap_or(cap_mib);
    let max = max / RAM_STEP_MIB * RAM_STEP_MIB;
    RamBounds {
        min_mib: RAM_FLOOR_MIB,
        max_mib: max.max(RAM_FLOOR_MIB),
    }
}

/// Installed physical memory in bytes; 0 when the system does not say.
pub fn physical_ram_bytes() -> u64 {
    let Ok(mut system) = sysinfo::System::new() else {
        return 0;
    };
    system.refresh_memory();
    system.total_memory()
}

#[cfg(test)]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use super::*;

    const GIB: u64 = 1024 * MIB;

    fn bounds(physical: u64) -> (u32, u32) {
        let b = ram_bounds(physical, 16384, 60);
        (b.min_mib, b.max_mib)
    }

    #[test]
    fn bounds_follow_the_roadmap() {
        assert_eq!(bounds(16 * GIB), (1024, 9728));
        assert_eq!(bounds(8 * GIB), (1024, 4608));
        assert_eq!(bounds(32 * GIB), (1024, 16384));
        assert_eq!(bounds(GIB + GIB / 2), (1024, 1024));
        assert_eq!(bounds(0), (1024, 1024));
    }

    #[test]
    fn small_machines_are_fixed() {
        assert!(ram_bounds(GIB + GIB / 2, 16384, 60).is_fixed());
        assert!(ram_bounds(0, 16384, 60).is_fixed());
        assert!(!ram_bounds(16 * GIB, 16384, 60).is_fixed());
    }

    #[test]
    fn a_low_cap_wins_and_is_rounded() {
        let b = ram_bounds(64 * GIB, 6000, 60);
        assert_eq!(b.max_mib, 5632);
        let b = ram_bounds(64 * GIB, 100, 60);
        assert!(b.is_fixed());
    }

    #[test]
    fn clamp_rounds_down_inside_the_bounds() {
        let b = ram_bounds(16 * GIB, 16384, 60);
        assert_eq!(b.clamp(4096), 4096);
        assert_eq!(b.clamp(4600), 4096);
        assert_eq!(b.clamp(4607), 4096);
        assert_eq!(b.clamp(100), 1024);
        assert_eq!(b.clamp(1100), 1024);
        assert_eq!(b.clamp(20_000), 9728);
        assert_eq!(b.clamp(u32::MAX), 9728);
        let fixed = ram_bounds(GIB, 16384, 60);
        assert_eq!(fixed.clamp(8192), 1024);
    }

    #[test]
    fn physical_ram_is_reported() {
        assert!(physical_ram_bytes() > 0);
    }

    fn layout() -> (tempfile::TempDir, Layout) {
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout::new(dir.path());
        (dir, layout)
    }

    #[test]
    fn defaults_are_4_gib_without_debug() {
        let s = Settings::default();
        assert_eq!(s.ram_mib, 4096);
        assert!(!s.debug);
    }

    #[test]
    fn round_trip() {
        let (_dir, layout) = layout();
        let mut s = Settings {
            ram_mib: 6144,
            debug: true,
            account: Some(Uuid::from_u128(7)),
            profile: Some("main".into()),
            ..Settings::default()
        };
        s.mods
            .entry("main".into())
            .or_default()
            .insert("sodium".into(), false);
        save(&layout, &s).unwrap();
        assert_eq!(load(&layout), s);
    }

    #[test]
    fn missing_file_gives_the_defaults() {
        let (_dir, layout) = layout();
        assert_eq!(load(&layout), Settings::default());
    }

    #[test]
    fn broken_file_gives_the_defaults() {
        let (dir, layout) = layout();
        let d = Settings::default();
        fs::write(dir.path().join("settings.json"), "{ not json").unwrap();
        assert_eq!(load(&layout), d);
        fs::write(dir.path().join("settings.json"), r#"{"ram_mib":"lots"}"#).unwrap();
        assert_eq!(load(&layout), d);
        fs::write(dir.path().join("settings.json"), "[]").unwrap();
        assert_eq!(load(&layout), d);
    }

    #[test]
    fn missing_fields_take_the_defaults() {
        let (dir, layout) = layout();
        fs::write(dir.path().join("settings.json"), r#"{"debug":true}"#).unwrap();
        let s = load(&layout);
        assert!(s.debug);
        assert_eq!(s.ram_mib, 4096);
    }

    #[test]
    fn the_dropped_tray_setting_is_ignored() {
        let (dir, layout) = layout();
        let text = r#"{"ram_mib":6144,"hide_to_tray":true,"debug":true}"#;
        fs::write(dir.path().join("settings.json"), text).unwrap();
        let s = load(&layout);
        assert_eq!(s.ram_mib, 6144);
        assert!(s.debug);
    }

    #[test]
    fn save_creates_the_data_directory() {
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout::new(dir.path().join("new"));
        save(&layout, &Settings::default()).unwrap();
        assert!(dir.path().join("new/settings.json").is_file());
    }
}
