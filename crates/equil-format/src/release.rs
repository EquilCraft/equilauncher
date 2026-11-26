//! The launcher release manifest: launcher and prestarter artifacts per platform.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::hash::Blake3Hash;
use crate::platform::{Arch, Os, Platform};
use crate::sign::PublicKey;
use crate::signed_ref::{SignedRef, VerifyError};
use crate::{FORMAT_VERSION, FormatError, encode_json, parse_json};

#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    #[error("release manifest is not authentic: {0}")]
    Verify(#[from] VerifyError),
    #[error("release manifest is malformed: {0}")]
    Format(#[from] FormatError),
}

#[derive(Debug, thiserror::Error)]
#[error("unknown artifact kind {0:?}")]
pub struct ParseArtifactKindError(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Launcher,
    LauncherAppimage,
    Prestarter,
    PrestarterAppimage,
}

impl ArtifactKind {
    /// The name used in the wire formats.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
            Self::LauncherAppimage => "launcher_appimage",
            Self::Prestarter => "prestarter",
            Self::PrestarterAppimage => "prestarter_appimage",
        }
    }
}

impl fmt::Display for ArtifactKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ArtifactKind {
    type Err = ParseArtifactKindError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        [
            Self::Launcher,
            Self::LauncherAppimage,
            Self::Prestarter,
            Self::PrestarterAppimage,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == s)
        .ok_or_else(|| ParseArtifactKindError(s.to_owned()))
    }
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

    /// Checks `bytes` against the signed ref and the trusted keys first, and
    /// only then parses them.
    pub fn open(
        signed: &SignedRef,
        bytes: &[u8],
        trusted: &[PublicKey],
    ) -> Result<Self, ReleaseError> {
        signed.open(bytes, trusted)?;
        Ok(Self::from_json(bytes)?)
    }

    /// The artifact of `kind` built for `platform`, if the release has one.
    pub fn artifact(&self, kind: ArtifactKind, platform: Platform) -> Option<&Artifact> {
        self.artifacts
            .iter()
            .find(|a| a.kind == kind && a.os == platform.os && a.arch == platform.arch)
    }
}
