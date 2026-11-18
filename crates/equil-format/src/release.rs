//! The launcher release manifest: launcher and prestarter artifacts per platform.

use serde::{Deserialize, Serialize};

use crate::hash::Blake3Hash;
use crate::platform::{Arch, Os};
use crate::{FORMAT_VERSION, FormatError, encode_json, parse_json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Launcher,
    LauncherAppimage,
    Prestarter,
    PrestarterAppimage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub kind: ArtifactKind,
    pub os: Os,
    pub arch: Arch,
    pub file_name: String,
    pub hash: Blake3Hash,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub format: u32,
    /// The project's build number, assigned by its CI; the launcher compares it
    /// with `Meta.launcher.required_build`.
    pub build: i64,
    /// Rollback protection: strictly increasing per published release.
    pub sequence: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<Artifact>,
}

impl ReleaseManifest {
    pub fn new(build: i64, sequence: u64, artifacts: Vec<Artifact>) -> Self {
        Self {
            format: FORMAT_VERSION,
            build,
            sequence,
            artifacts,
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, FormatError> {
        parse_json(bytes)
    }

    pub fn to_json(&self) -> Vec<u8> {
        encode_json(self)
    }
}
