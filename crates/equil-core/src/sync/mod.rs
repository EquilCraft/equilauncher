//! Bringing a profile and its Java runtime to its signed manifest.
//!
//! `strict` files and the Java runtime are checked in full and extras in their
//! directories are deleted; `once` files are only restored when missing.

mod manifest;
mod plan;

use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

use equil_format::FormatError;
use equil_format::manifest::Manifest;
use equil_format::paths::{ProfileId, RelPath};
use equil_format::platform::Platform;
use equil_format::signed_ref::VerifyError;
use tokio::sync::watch;

pub use manifest::fetch_manifest;

use crate::data_dir::Layout;
use crate::download::{DownloadError, Downloader, Progress};
use crate::locks::{FileLock, LockError, lock_named, lock_runtime_shared, try_lock_runtime};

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
    #[error(
        "the Java runtime {dir} is used by a running game and needs changes: close the games that use it, then play again"
    )]
    RuntimeBusy { dir: RelPath },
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

/// What [`sync_profile`] did and what it still holds.
#[derive(Debug)]
pub struct SyncOutcome {
    pub report: SyncReport,
    /// The shared lock on the Java runtime of the platform (`None` without
    /// Java). The game holds it until it has ended, so no sync changes the
    /// runtime under it.
    pub runtime: Option<FileLock>,
}

/// Every runtime directory the manifest names, each once.
fn runtime_dirs(manifest: &Manifest) -> Vec<RelPath> {
    let mut dirs: Vec<RelPath> = Vec::new();
    let named = manifest.launch.java.iter().chain(
        manifest
            .launch
            .platforms
            .iter()
            .filter_map(|p| p.java.as_ref()),
    );
    for java in named {
        if !dirs.contains(&java.dir) {
            dirs.push(java.dir.clone());
        }
    }
    dirs
}

/// Brings the client directory and the Java runtime to `req.manifest`; the
/// caller holds the profile sync lock.
///
/// Under the `java` lock it tries to lock every runtime of the manifest
/// exclusively. A runtime it cannot lock is used by a running game: it is only
/// checked, and the sync fails with [`SyncError::RuntimeBusy`] if it would
/// have to change.
pub async fn sync_profile(
    dl: &Downloader,
    layout: &Layout,
    req: &SyncRequest<'_>,
    progress: &watch::Sender<Progress>,
) -> Result<SyncOutcome, SyncError> {
    let _java_lock = lock_named(layout, "java").await?;
    let mut exclusive = Vec::new();
    let mut frozen = Vec::new();
    for dir in runtime_dirs(req.manifest) {
        match try_lock_runtime(layout, &dir)? {
            Some(lock) => exclusive.push(lock),
            None => {
                let path = dir.to_path(&layout.java_root());
                frozen.push((dir, path));
            }
        }
    }
    let expected = plan::expected(req.manifest, layout, req.platform, req.selection);
    let roots = plan::extra_roots(req.manifest, layout, req.platform);
    let (mode, keep) = (req.mode, req.keep.to_vec());
    let prepared =
        tokio::task::spawn_blocking(move || plan::prepare(&expected, &roots, &keep, &frozen, mode))
            .await
            .map_err(|e| SyncError::Io {
                path: layout.root().to_owned(),
                source: io::Error::other(e),
            })??;
    let downloaded = prepared.items.len();
    dl.download_all(prepared.items, progress).await?;
    // Our own exclusive handle would block the shared lock on the same file.
    drop(exclusive);
    let runtime = match req.manifest.launch.for_platform(req.platform).java {
        Some(java) => Some(lock_runtime_shared(layout, &java.dir).await?),
        None => None,
    };
    Ok(SyncOutcome {
        report: SyncReport {
            hashed: prepared.hashed,
            downloaded,
            deleted: prepared.deleted,
        },
        runtime,
    })
}
