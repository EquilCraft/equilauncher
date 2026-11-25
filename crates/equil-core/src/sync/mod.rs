//! Bringing a profile and its Java runtime to its signed manifest.
//!
//! `strict` files and the Java runtime are checked in full and extras in their
//! directories are deleted; `once` files are only restored when missing.

mod manifest;
mod plan;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::PathBuf;

use equil_format::FormatError;
use equil_format::manifest::Manifest;
use equil_format::paths::{ProfileId, RelPath};
use equil_format::platform::Platform;
use equil_format::signed_ref::VerifyError;
use tokio::sync::watch;

pub use manifest::{cached_view, fetch_manifest, last_contacts, view_manifest};

use crate::data_dir::Layout;
use crate::download::{DownloadError, Downloader, Progress};
use crate::locks::{
    FileLock, LockError, lock_named_or_cancel, lock_runtime_shared_or_cancel, try_lock_runtime,
};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Download(DownloadError),
    /// The [`CancelToken`](crate::cancel::CancelToken) was cancelled; the
    /// files of finished steps stay, unfinished downloads keep their `.part`.
    #[error("cancelled")]
    Cancelled,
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

impl From<DownloadError> for SyncError {
    fn from(error: DownloadError) -> Self {
        match error {
            DownloadError::Cancelled => Self::Cancelled,
            other => Self::Download(other),
        }
    }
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

    /// The defaults with the player's `choices` applied: a choice overrides
    /// the group's `enabled`; ids the manifest does not have are ignored.
    pub fn resolve(manifest: &Manifest, choices: &BTreeMap<String, bool>) -> Self {
        Self(
            manifest
                .mod_groups
                .iter()
                .filter(|g| choices.get(&g.id).copied().unwrap_or(g.enabled))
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

/// The runtime directory of `platform`; empty without Java. Runtimes of other
/// platforms are never touched.
fn runtime_dirs(manifest: &Manifest, platform: Platform) -> Vec<RelPath> {
    manifest
        .launch
        .for_platform(platform)
        .java
        .map(|java| java.dir)
        .into_iter()
        .collect()
}

/// Brings the client directory and the Java runtime to `req.manifest`; the
/// caller holds the profile sync lock.
///
/// Under the `java` lock it tries to lock the runtime of `req.platform`
/// exclusively. A runtime it cannot lock is used by a running game: it is only
/// checked, and the sync fails with [`SyncError::RuntimeBusy`] if it would
/// have to change.
pub async fn sync_profile(
    dl: &Downloader,
    layout: &Layout,
    req: &SyncRequest<'_>,
    progress: &watch::Sender<Progress>,
) -> Result<SyncOutcome, SyncError> {
    let cancel = dl.cancel_token();
    let _java_lock = lock_named_or_cancel(layout, "java", cancel)
        .await?
        .ok_or(SyncError::Cancelled)?;
    let mut exclusive = Vec::new();
    let mut frozen = Vec::new();
    for dir in runtime_dirs(req.manifest, req.platform) {
        match try_lock_runtime(layout, &dir).await? {
            Some(lock) => exclusive.push(lock),
            None => {
                let path = dir.to_path(&layout.java_root());
                frozen.push((dir, path));
            }
        }
    }
    let expected = plan::expected(req.manifest, layout, req.platform, req.selection);
    let roots = plan::extra_roots(req.manifest, layout, req.platform);
    let (mode, keep, token) = (req.mode, req.keep.to_vec(), cancel.clone());
    let prepared = tokio::task::spawn_blocking(move || {
        plan::prepare(&expected, &roots, &keep, &frozen, mode, &token)
    })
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
        Some(java) => Some(
            lock_runtime_shared_or_cancel(layout, &java.dir, cancel)
                .await?
                .ok_or(SyncError::Cancelled)?,
        ),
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
