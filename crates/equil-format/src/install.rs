//! The install directory of the launcher and the prestarter: file names,
//! launcher arguments and the install record. Only the prestarter writes the
//! record.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::platform::Os;
use crate::release::ArtifactKind;
use crate::{FORMAT_VERSION, FormatError, encode_json, parse_json};

/// The install directory inside the default root. A data move never moves it.
pub const INSTALL_DIR: &str = "launcher";
/// The install record.
pub const RECORD_FILE: &str = "install.json";
/// The raw bytes of the last verified release ref.
pub const RELEASE_REF_FILE: &str = "release-ref.json";
/// The raw bytes of the last verified release manifest.
pub const RELEASE_FILE: &str = "release.json";
/// Held by the prestarter for its whole life.
pub const PRESTARTER_LOCK: &str = "prestarter.lock";
/// A downloaded prestarter waiting for the launcher to put it in place.
pub const STAGED_PRESTARTER: &str = "prestarter.new";
/// The prestarter log, written with `--debug` only.
pub const PRESTARTER_LOG: &str = "prestarter.log";
/// The launcher log, written with `--debug` only.
pub const LAUNCHER_LOG: &str = "launcher.log";

/// Passed by the prestarter: it already checks for updates.
pub const ARG_FROM_PRESTARTER: &str = "--from-prestarter";
/// Turns on the log files of both programs.
pub const ARG_DEBUG: &str = "--debug";

/// Environment an AppImage sets for its own process. The prestarter and the
/// launcher must not pass it on to each other, or the child would take the
/// parent's AppImage for its own location.
pub const APPIMAGE_ENV: [&str; 4] = ["APPIMAGE", "APPDIR", "ARGV0", "OWD"];

/// `<default_root>/launcher`.
pub fn install_dir(default_root: &Path) -> PathBuf {
    default_root.join(INSTALL_DIR)
}

/// Windows: `<roaming>/<name>`, elsewhere `<home>/.<name>`.
pub fn default_root_for(os: Os, home: &Path, roaming: &Path, name: &str) -> PathBuf {
    match os {
        Os::Windows => roaming.join(name),
        Os::Linux | Os::Macos | Os::Bsd => home.join(format!(".{name}")),
    }
}

/// Where the prestarter lives, so the launcher can start it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrestarterLocation {
    /// Absolute path of the file to run.
    pub path: String,
    /// `prestarter` or `prestarter_appimage`.
    pub kind: ArtifactKind,
}

/// `install.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRecord {
    pub format: u32,
    /// `launcher` or `launcher_appimage`: which artifact is installed.
    pub launcher_kind: ArtifactKind,
    /// The name of the installed launcher file in the install directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prestarter: Option<PrestarterLocation>,
}

impl InstallRecord {
    /// A record of a first run: the plain launcher, nothing known yet.
    pub fn new() -> Self {
        Self {
            format: FORMAT_VERSION,
            launcher_kind: ArtifactKind::Launcher,
            launcher_file: None,
            prestarter: None,
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, FormatError> {
        parse_json(bytes)
    }

    pub fn to_json(&self) -> Vec<u8> {
        encode_json(self)
    }
}

impl Default for InstallRecord {
    fn default() -> Self {
        Self::new()
    }
}
