//! Alt copies: a second or third account on a profile that is already
//! running plays in a temporary copy of the client directory.
//!
//! Folders listed in `linked` are directory links into the real client, so
//! they are shared; everything else is cloned (copy-on-write where the file
//! system supports it) or copied. On macOS it is always copied: an APFS clone
//! reports an FSEvents event for its source too, and the tamper guard of the
//! game running in the real client would take that for a change and kill
//! it. The copy is deleted when the game ends. Deleting never follows a
//! link: a link is removed as a link.
//!
//! Layout: `alts/<id>-<uuid>/` is the copy and `alts/<id>-<uuid>.lock` is
//! locked exclusively for as long as the copy is in use, so that a leftover
//! of a crashed launcher can be told from a copy that is still in use.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use equil_format::manifest::Linked;
use equil_format::paths::{ProfileId, RelPath};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::copy::{clone_or_copy_file, copy_file};
use crate::data_dir::Layout;
use crate::locks::{FileLock, LockError, try_lock_path};

const LOCK_SUFFIX: &str = ".lock";

#[derive(Debug, thiserror::Error)]
pub enum AltError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("cannot copy {from} to {to}: {source}")]
    Copy {
        from: PathBuf,
        to: PathBuf,
        source: io::Error,
    },
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error("cannot walk {path}: {source}")]
    Walk {
        path: PathBuf,
        source: walkdir::Error,
    },
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> AltError {
    let path = path.to_owned();
    move |source| AltError::Io { path, source }
}

/// Something the player may want to know about an alt copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AltWarning {
    /// The file system refused directory links, so the `linked` folders were
    /// copied. Changes in them do not reach the real client.
    LinksUnsupported,
}

/// The directory an alt account plays in. Holds its lock until it is
/// removed or dropped.
#[derive(Debug)]
pub struct AltCopy {
    /// The game directory to use.
    pub dir: PathBuf,
    /// False when `dir` is the real client directory (`linked = ["*"]`):
    /// nothing was created and `remove` deletes nothing.
    pub owned: bool,
    pub warnings: Vec<AltWarning>,
    /// The lock held while the copy is in use, and its file.
    lock: Option<(FileLock, PathBuf)>,
}

/// Makes an alt copy of the client `real`, using links when the file system
/// allows them.
pub fn create(
    layout: &Layout,
    id: &ProfileId,
    real: &Path,
    linked: &Linked,
) -> Result<AltCopy, AltError> {
    let links = match linked {
        Linked::All => true,
        Linked::Dirs(_) => links_supported(&layout.alts()),
    };
    create_with(layout, id, real, linked, links)
}

/// Like [`create`], with the link support decided by the caller.
pub fn create_with(
    layout: &Layout,
    id: &ProfileId,
    real: &Path,
    linked: &Linked,
    links: bool,
) -> Result<AltCopy, AltError> {
    let dirs = match linked {
        Linked::All => {
            return Ok(AltCopy {
                dir: real.to_owned(),
                owned: false,
                warnings: Vec::new(),
                lock: None,
            });
        }
        Linked::Dirs(dirs) => dirs,
    };

    let alts = layout.alts();
    fs::create_dir_all(&alts).map_err(io_at(&alts))?;
    let name = format!("{id}-{}", Uuid::new_v4().simple());
    let lock_path = alts.join(format!("{name}{LOCK_SUFFIX}"));
    // The lock goes first: a directory without a lock file is a leftover.
    let lock = try_lock_path(&lock_path)?.ok_or_else(|| AltError::Io {
        path: lock_path.clone(),
        source: io::Error::new(io::ErrorKind::AlreadyExists, "the alt lock is already held"),
    })?;
    let dir = alts.join(&name);
    let mut copy = AltCopy {
        dir,
        owned: true,
        warnings: Vec::new(),
        lock: Some((lock, lock_path)),
    };
    if let Err(error) = fill(&mut copy, real, dirs, links) {
        // Best effort; whatever stays is a leftover for the next start.
        if let Err(cleanup) = copy.remove() {
            tracing::warn!("removing the half-made alt copy failed: {cleanup}");
        }
        return Err(error);
    }
    Ok(copy)
}

fn fill(copy: &mut AltCopy, real: &Path, dirs: &[RelPath], links: bool) -> Result<(), AltError> {
    fs::create_dir_all(real).map_err(io_at(real))?;
    fs::create_dir_all(&copy.dir).map_err(io_at(&copy.dir))?;

    // A linked folder inside another linked folder is already shared.
    let mut top: Vec<&RelPath> = Vec::new();
    for dir in dirs {
        if !top.iter().any(|kept| dir.starts_with(kept)) {
            top.retain(|kept| !kept.starts_with(dir));
            top.push(dir);
        }
    }
    let skip: Vec<PathBuf> = top.iter().map(|d| d.to_path(real)).collect();
    for path in &skip {
        fs::create_dir_all(path).map_err(io_at(path))?;
    }

    copy_tree(real, &copy.dir, &skip)?;

    for rel in top {
        let source = rel.to_path(real);
        let target = rel.to_path(&copy.dir);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(io_at(parent))?;
        }
        if links {
            make_link(&source, &target, true).map_err(io_at(&target))?;
        } else {
            if !copy.warnings.contains(&AltWarning::LinksUnsupported) {
                copy.warnings.push(AltWarning::LinksUnsupported);
            }
            copy_tree(&source, &target, &[])?;
        }
    }
    Ok(())
}

/// Copies `source` to `target` without following links; `skip` lists source
/// paths that are left out.
fn copy_tree(source: &Path, target: &Path, skip: &[PathBuf]) -> Result<(), AltError> {
    fs::create_dir_all(target).map_err(io_at(target))?;
    let walker = WalkDir::new(source)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| !skip.iter().any(|s| s == e.path()));
    for entry in walker {
        let entry = entry.map_err(|source_err| AltError::Walk {
            path: source.to_owned(),
            source: source_err,
        })?;
        let from = entry.path();
        // Entries are always under `source`.
        let Ok(rel) = from.strip_prefix(source) else {
            continue;
        };
        let to = target.join(rel);
        let kind = entry.file_type();
        if kind.is_dir() {
            fs::create_dir_all(&to).map_err(io_at(&to))?;
        } else if kind.is_symlink() {
            let link_target = fs::read_link(from).map_err(io_at(from))?;
            let is_dir = fs::metadata(from).map(|m| m.is_dir()).unwrap_or(false);
            make_link(&link_target, &to, is_dir).map_err(io_at(&to))?;
        } else if kind.is_file() {
            copy_file_to(from, &to)?;
        }
        // Sockets, pipes and devices are not part of a client.
    }
    Ok(())
}

/// Clones or copies one file; on macOS copies it (see the module docs). A
/// failure may come from either side, so the error names both paths.
fn copy_file_to(from: &Path, to: &Path) -> Result<(), AltError> {
    let result = if cfg!(target_os = "macos") {
        copy_file(from, to)
    } else {
        clone_or_copy_file(from, to)
    };
    result.map_err(|source| AltError::Copy {
        from: from.to_owned(),
        to: to.to_owned(),
        source,
    })
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path, _is_dir: bool) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn make_link(target: &Path, link: &Path, is_dir: bool) -> io::Result<()> {
    if is_dir {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

/// True when `dir` is a link, or on Windows any reparse point such as a
/// junction. Such a path must never be entered when deleting.
fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Removes a link itself, never what it points to.
fn remove_link(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
        if meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return fs::remove_dir(path);
        }
        fs::remove_file(path)
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        fs::remove_file(path)
    }
}

/// Makes a directory link in a scratch directory under `dir` and removes it
/// again. False when the file system or the OS rights do not allow it.
pub fn links_supported(dir: &Path) -> bool {
    let probe = dir.join(format!(".link-probe-{}", Uuid::new_v4().simple()));
    let target = probe.join("target");
    let link = probe.join("link");
    let made = fs::create_dir_all(&target).is_ok() && make_link(&target, &link, true).is_ok();
    // Remove with the same no-follow rules as everything else.
    let cleaned = remove_tree_no_follow(&probe).is_ok();
    made && cleaned
}

/// Deletes `path` and everything under it. Links are removed as links and
/// never entered, so nothing outside the tree is touched. A missing path is
/// fine.
pub fn remove_tree_no_follow(path: &Path) -> Result<(), AltError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_at(path)(e)),
    };
    if is_link(&meta) {
        return remove_link(path, &meta).map_err(io_at(path));
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path).map_err(io_at(path))? {
            let entry = entry.map_err(io_at(path))?;
            remove_tree_no_follow(&entry.path())?;
        }
        fs::remove_dir(path).map_err(io_at(path))
    } else {
        fs::remove_file(path).map_err(io_at(path))
    }
}

impl AltCopy {
    /// Deletes the copy and its lock file. Linked folders stay in the real
    /// client. Does nothing when the copy is the real directory.
    pub fn remove(mut self) -> Result<(), AltError> {
        let Some((lock, lock_path)) = self.lock.take() else {
            return Ok(());
        };
        // The lock is held while deleting, so no cleanup takes the copy over.
        let result = remove_tree_no_follow(&self.dir);
        // Windows cannot delete an open file.
        drop(lock);
        result?;
        match fs::remove_file(&lock_path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_at(&lock_path)(e)),
            _ => Ok(()),
        }
    }
}

/// Deletes the alt copies nobody uses: those whose lock can be taken, and
/// directories without a lock file. Returns how many copies were removed.
pub fn cleanup_leftovers(layout: &Layout) -> Result<usize, AltError> {
    let alts = layout.alts();
    let entries = match fs::read_dir(&alts) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(io_at(&alts)(e)),
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry.map_err(io_at(&alts))?;
        let path = entry.path();
        let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some(name) = file_name.strip_suffix(LOCK_SUFFIX) {
            let Some(lock) = try_lock_path(&path)? else {
                continue; // in use
            };
            let dir = alts.join(name);
            let existed = fs::symlink_metadata(&dir).is_ok();
            remove_tree_no_follow(&dir)?;
            drop(lock);
            match fs::remove_file(&path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_at(&path)(e)),
                _ => {}
            }
            if existed {
                removed += 1;
            }
        } else if entry.file_type().map_err(io_at(&path))?.is_dir()
            && !alts.join(format!("{file_name}{LOCK_SUFFIX}")).exists()
            // The listing is not a snapshot: when a copy's lock file came
            // first in it, the branch above has removed the copy already,
            // and the directory is still listed after it.
            && fs::symlink_metadata(&path).is_ok()
        {
            remove_tree_no_follow(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_failed_file_copy_names_both_paths() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        fs::write(&from, b"x").unwrap();
        let to = dir.path().join("missing-dir").join("to");
        let message = copy_file_to(&from, &to).unwrap_err().to_string();
        assert!(message.contains(&to.display().to_string()), "{message}");
        assert!(message.contains(&from.display().to_string()), "{message}");
    }
}
