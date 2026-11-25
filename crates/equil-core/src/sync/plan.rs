//! What a sync has to do: the expected files, the ones to download and the
//! extras to delete. Everything here is blocking disk work.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use equil_format::manifest::{Category, FileEntry, FileRoot, Manifest};
use equil_format::paths::RelPath;
use equil_format::platform::Platform;
use rayon::prelude::*;
use walkdir::WalkDir;

use super::{ModSelection, SyncError, VerifyMode};
use crate::cancel::CancelToken;
use crate::data_dir::Layout;
use crate::download::DownloadItem;

/// A manifest entry that this sync keeps on disk.
pub(super) struct Expected {
    pub entry: FileEntry,
    pub dest: PathBuf,
}

impl Expected {
    /// The Java directory is always strict, whatever the entry says.
    fn is_strict(&self) -> bool {
        self.entry.root == FileRoot::Java || self.entry.category == Category::Strict
    }
}

/// The result of [`prepare`].
pub(super) struct Prepared {
    pub items: Vec<DownloadItem>,
    pub hashed: usize,
    pub deleted: usize,
}

/// Entries for `platform` that have no group or a selected one.
pub(super) fn expected(
    manifest: &Manifest,
    layout: &Layout,
    platform: Platform,
    selection: &ModSelection,
) -> Vec<Expected> {
    let clients = layout.clients(&manifest.profile);
    let java = layout.java_root();
    manifest
        .files
        .iter()
        .filter(|e| e.applies_to(platform))
        .filter(|e| e.group.as_ref().is_none_or(|g| selection.0.contains(g)))
        .map(|e| Expected {
            dest: e.path.to_path(match e.root {
                FileRoot::Client => &clients,
                FileRoot::Java => &java,
            }),
            entry: e.clone(),
        })
        .collect()
}

/// The directories whose unexpected files are deleted, each with the base
/// directory it lives under: the strict paths of the client and the runtime
/// directory of `platform`.
pub(super) fn extra_roots(
    manifest: &Manifest,
    layout: &Layout,
    platform: Platform,
) -> Vec<(PathBuf, PathBuf)> {
    let clients = layout.clients(&manifest.profile);
    let java = layout.java_root();
    let mut roots: Vec<_> = manifest
        .strict
        .iter()
        .map(|p| (p.to_path(&clients), clients.clone()))
        .collect();
    if let Some(runtime) = manifest.launch.for_platform(platform).java {
        roots.push((runtime.dir.to_path(&java), java));
    }
    roots
}

/// Finds the extras and the files that must be downloaded, then deletes the
/// extras. The `keep` paths are never deleted as extras. A `frozen` runtime
/// (its `dir` and its path) must not change: if it has an extra or a file to
/// download, nothing is deleted and the result is `RuntimeBusy`. `cancel` is
/// checked between files: a cancel before the deletions keeps every extra;
/// one during them stops between files.
pub(super) fn prepare(
    expected: &[Expected],
    roots: &[(PathBuf, PathBuf)],
    keep: &[PathBuf],
    frozen: &[(RelPath, PathBuf)],
    mode: VerifyMode,
    cancel: &CancelToken,
) -> Result<Prepared, SyncError> {
    let cancelled = || {
        if cancel.is_cancelled() {
            Err(SyncError::Cancelled)
        } else {
            Ok(())
        }
    };
    cancelled()?;
    let keep: HashSet<&Path> = expected
        .iter()
        .map(|e| e.dest.as_path())
        .chain(keep.iter().map(PathBuf::as_path))
        .collect();
    let extras = find_extras(roots, &keep, cancel)?;
    let checked = expected
        .par_iter()
        .map(|e| {
            cancelled()?;
            check(e, mode)
        })
        .collect::<Result<Vec<_>, _>>()?;
    cancelled()?;
    let busy = |path: &Path| {
        frozen
            .iter()
            .find(|(_, dir)| path.starts_with(dir))
            .map(|(dir, _)| SyncError::RuntimeBusy { dir: dir.clone() })
    };
    if let Some(error) = extras.iter().find_map(|path| busy(path)) {
        return Err(error);
    }
    let needs_download = expected
        .iter()
        .zip(&checked)
        .filter(|(_, (download, _))| *download);
    if let Some(error) = needs_download.clone().find_map(|(e, _)| busy(&e.dest)) {
        return Err(error);
    }
    let deleted = remove_extras(extras, cancel)?;
    let hashed = checked.iter().filter(|(_, hashed)| *hashed).count();
    let items = needs_download
        .map(|(e, _)| DownloadItem {
            hash: e.entry.hash,
            size: e.entry.size,
            dest: e.dest.clone(),
            executable: e.entry.executable,
        })
        .collect();
    Ok(Prepared {
        items,
        hashed,
        deleted,
    })
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> SyncError {
    let path = path.to_owned();
    move |source| SyncError::Io { path, source }
}

/// Returns `(needs download, was hashed)`.
fn check(e: &Expected, mode: VerifyMode) -> Result<(bool, bool), SyncError> {
    let meta = match fs::symlink_metadata(&e.dest) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok((true, false)),
        Err(err) => return Err(io_at(&e.dest)(err)),
    };
    // A `once` file that exists is never touched; PresenceOnly trusts any file.
    if !e.is_strict() || mode == VerifyMode::PresenceOnly {
        return Ok((false, false));
    }
    // A link is replaced by a real file (the rename does not touch its target).
    if !meta.is_file() || meta.len() != e.entry.size {
        return Ok((true, false));
    }
    let (hash, _) = equil_format::hash::hash_file(&e.dest).map_err(io_at(&e.dest))?;
    Ok((hash != e.entry.hash, true))
}

/// The files and links under `roots` that are not in `keep`.
fn find_extras(
    roots: &[(PathBuf, PathBuf)],
    keep: &HashSet<&Path>,
    cancel: &CancelToken,
) -> Result<BTreeSet<PathBuf>, SyncError> {
    let mut extras = BTreeSet::new();
    for (root, base) in roots {
        if behind_link(root, base) {
            tracing::debug!(path = %root.display(), "not cleaning a path behind a link");
            continue;
        }
        for entry in WalkDir::new(root).follow_links(false) {
            if cancel.is_cancelled() {
                return Err(SyncError::Cancelled);
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(e)
                    if e.io_error()
                        .is_some_and(|i| i.kind() == io::ErrorKind::NotFound) =>
                {
                    continue;
                }
                Err(e) => {
                    let path = e.path().unwrap_or(root).to_owned();
                    return Err(SyncError::Io {
                        path,
                        source: io::Error::other(e),
                    });
                }
            };
            let path = entry.path();
            if !entry.file_type().is_dir() && !keep.contains(path) && !is_kept_part(path, keep) {
                extras.insert(path.to_owned());
            }
        }
    }
    Ok(extras)
}

fn remove_extras(extras: BTreeSet<PathBuf>, cancel: &CancelToken) -> Result<usize, SyncError> {
    let mut deleted = 0;
    for path in extras {
        if cancel.is_cancelled() {
            return Err(SyncError::Cancelled);
        }
        match remove(&path) {
            Ok(()) => deleted += 1,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_at(&path)(e)),
        }
    }
    Ok(deleted)
}

/// The unfinished download of an expected file.
fn is_kept_part(path: &Path, keep: &HashSet<&Path>) -> bool {
    path.to_str()
        .and_then(|s| s.strip_suffix(".part"))
        .is_some_and(|s| keep.contains(Path::new(s)))
}

/// Removes a file or a link (a link to a directory included, which Windows
/// removes as a directory); never follows it.
fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(_) if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() || m.is_symlink()) => {
            fs::remove_dir(path)
        }
        other => other,
    }
}

/// Whether a directory between `base` (excluded) and `root` (excluded) is a link.
fn behind_link(root: &Path, base: &Path) -> bool {
    let Ok(rel) = root.strip_prefix(base) else {
        return false;
    };
    let mut current = base.to_owned();
    let mut parts = rel.components().peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            break;
        }
        current.push(part);
        if fs::symlink_metadata(&current).is_ok_and(|m| m.file_type().is_symlink()) {
            return true;
        }
    }
    false
}
