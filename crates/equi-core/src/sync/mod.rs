//! Bringing a profile and its Java runtime to its signed manifest.
//!
//! `strict` files and the Java runtime are checked in full and extras in their
//! directories are deleted; `once` files are only restored when missing.

mod manifest;
mod plan;

use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

use equi_format::FormatError;
use equi_format::manifest::Manifest;
use equi_format::paths::ProfileId;
use equi_format::platform::Platform;
use equi_format::signed_ref::VerifyError;
use tokio::sync::watch;

pub use manifest::fetch_manifest;

use crate::data_dir::Layout;
use crate::download::{DownloadError, Downloader, Progress};
use crate::locks::{LockError, lock_named};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Download(#[from] DownloadError),
    #[error("invalid manifest reference or manifest: {0}")]
    Format(#[from] FormatError),
    #[error("the manifest is not trusted: {0}")]
    Verify(#[from] VerifyError),
    #[error("the manifest is for profile {got}, not {expected}")]
    WrongProfile { expected: ProfileId, got: ProfileId },
    #[error("rollback: the manifest has sequence {got}, but {seen} was seen before")]
    Rollback { seen: u64, got: u64 },
    #[error("state file {path}: {reason}")]
    State { path: PathBuf, reason: String },
    #[error("asset {sha1} is not in the published asset list")]
    AssetMissing { sha1: String },
    #[error("invalid asset data: {reason}")]
    AssetIndex { reason: String },
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

/// The ids of the optional mod groups that are switched on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModSelection(pub BTreeSet<String>);

impl ModSelection {
    /// The groups that are `enabled` in the manifest.
    pub fn defaults(manifest: &Manifest) -> Self {
        Self(
            manifest
                .mod_groups
                .iter()
                .filter(|g| g.enabled)
                .map(|g| g.id.clone())
                .collect(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyMode {
    /// Hash every strict and Java file.
    Full,
    /// Only look for missing files.
    PresenceOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Files read and hashed.
    pub hashed: usize,
    /// Files downloaded.
    pub downloaded: usize,
    /// Extra files and links deleted.
    pub deleted: usize,
}

/// What [`sync_profile`] brings the client to.
#[derive(Debug, Clone, Copy)]
pub struct SyncRequest<'a> {
    pub manifest: &'a Manifest,
    pub platform: Platform,
    pub selection: &'a ModSelection,
    pub mode: VerifyMode,
    /// Files the strict cleanup must leave, though the manifest does not list
    /// them (the `map_to_resources` copies).
    pub keep: &'a [PathBuf],
}

/// Brings the client directory and the Java runtime to `req.manifest`. Holds
/// the shared `java` lock for the call; the caller holds the profile sync lock.
pub async fn sync_profile(
    dl: &Downloader,
    layout: &Layout,
    req: &SyncRequest<'_>,
    progress: &watch::Sender<Progress>,
) -> Result<SyncReport, SyncError> {
    let _java_lock = lock_named(layout, "java").await?;
    let expected = plan::expected(req.manifest, layout, req.platform, req.selection);
    let roots = plan::extra_roots(req.manifest, layout, req.platform);
    let (mode, keep) = (req.mode, req.keep.to_vec());
    let prepared =
        tokio::task::spawn_blocking(move || plan::prepare(&expected, &roots, &keep, mode))
            .await
            .map_err(|e| SyncError::Io {
                path: layout.root().to_owned(),
                source: io::Error::other(e),
            })??;
    let downloaded = prepared.items.len();
    dl.download_all(prepared.items, progress).await?;
    Ok(SyncReport {
        hashed: prepared.hashed,
        downloaded,
        deleted: prepared.deleted,
    })
}
