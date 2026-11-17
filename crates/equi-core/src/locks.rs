//! Inter-process advisory locks under `<data>/locks/`.
//!
//! Locks conflict across file handles, also inside one process, so the same
//! code serves several launcher instances and several tasks of one instance.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use equi_format::paths::ProfileId;

use crate::data_dir::Layout;

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("lock file {path}: {source}")]
    Io {
        path: std::path::PathBuf,
        source: io::Error,
    },
}

/// An exclusive lock; released when dropped.
#[derive(Debug)]
pub struct FileLock {
    _file: File,
}

fn open(path: &Path) -> Result<File, LockError> {
    let io_err = |source| LockError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io_err)?;
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io_err)
}

/// Blocks until the exclusive lock on the file `path` (created if missing) is
/// ours.
pub(crate) fn lock_path(path: &Path) -> Result<FileLock, LockError> {
    let file = open(path)?;
    file.lock().map_err(|source| LockError::Io {
        path: path.to_owned(),
        source,
    })?;
    Ok(FileLock { _file: file })
}

/// [`lock_path`] on the blocking thread pool.
pub(crate) async fn lock_path_async(path: &Path) -> Result<FileLock, LockError> {
    let for_error = path.to_owned();
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || lock_path(&path))
        .await
        .map_err(|e| LockError::Io {
            path: for_error,
            source: io::Error::other(e),
        })?
}

/// Waits for the exclusive sync lock of a profile (`<id>.sync.lock`).
pub async fn lock_sync(layout: &Layout, profile: &ProfileId) -> Result<FileLock, LockError> {
    lock_path_async(&layout.locks().join(format!("{profile}.sync.lock"))).await
}

/// Takes the exclusive lock on the file `path` (created if missing) if nobody
/// holds it.
pub(crate) fn try_lock_path(path: &Path) -> Result<Option<FileLock>, LockError> {
    let file = open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(FileLock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(source)) => Err(LockError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Takes the run lock of a profile (`<id>.run.lock`) if nobody holds it.
/// Held for as long as the game of that profile runs.
pub fn try_lock_run(layout: &Layout, profile: &ProfileId) -> Result<Option<FileLock>, LockError> {
    try_lock_path(&layout.locks().join(format!("{profile}.run.lock")))
}

/// Waits for the exclusive lock `<name>.lock`, for resources shared by all
/// profiles (`assets`, `java`).
pub async fn lock_named(layout: &Layout, name: &str) -> Result<FileLock, LockError> {
    lock_path_async(&layout.locks().join(format!("{name}.lock"))).await
}
