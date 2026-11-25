//! Inter-process advisory locks under `<data>/locks/`.
//!
//! Locks conflict across file handles, also inside one process, so the same
//! code serves several launcher instances and several tasks of one instance.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;
use std::time::Duration;

use equil_format::paths::{ProfileId, RelPath};
use uuid::Uuid;

use crate::cancel::CancelToken;
use crate::data_dir::Layout;

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("lock file {path}: {source}")]
    Io {
        path: std::path::PathBuf,
        source: io::Error,
    },
}

/// A held lock, shared or exclusive; released when dropped.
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

const TRY_ATTEMPTS: u32 = 10;
const TRY_PAUSE: Duration = Duration::from_millis(10);

/// [`try_lock_path`], retried briefly. A real holder keeps the lock for the
/// whole game, but a game that another Play just spawned may still carry a
/// stray copy of the open file description between spawn and exec, for a few
/// milliseconds. So a refusal is retried (up to [`TRY_ATTEMPTS`] tries,
/// [`TRY_PAUSE`] apart, about 90 ms) before it counts: `None` after the last
/// try means someone really holds the lock. Lock errors return at once.
async fn try_lock_path_retry(path: &Path) -> Result<Option<FileLock>, LockError> {
    for attempt in 0..TRY_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(TRY_PAUSE).await;
        }
        if let Some(lock) = try_lock_path(path)? {
            return Ok(Some(lock));
        }
    }
    Ok(None)
}

/// Takes the run lock of a profile (`<id>.run.lock`) if nobody holds it. A
/// refusal is retried briefly (about 90 ms) before it counts. Held for as
/// long as the game of that profile runs.
pub async fn try_lock_run(
    layout: &Layout,
    profile: &ProfileId,
) -> Result<Option<FileLock>, LockError> {
    try_lock_path_retry(&layout.locks().join(format!("{profile}.run.lock"))).await
}

/// Takes the play lock of `account` on a profile
/// (`play/<id>/<uuid>.lock`) if nobody holds it. A refusal is retried briefly
/// (about 90 ms) before it counts. Held for as long as that account plays the
/// profile, in any launcher process.
pub async fn try_lock_play(
    layout: &Layout,
    profile: &ProfileId,
    account: Uuid,
) -> Result<Option<FileLock>, LockError> {
    try_lock_path_retry(
        &layout
            .locks()
            .join("play")
            .join(profile.as_str())
            .join(format!("{account}.lock")),
    )
    .await
}

/// Waits for the exclusive lock `<name>.lock`, for resources shared by all
/// profiles (`assets`, `java`).
pub async fn lock_named(layout: &Layout, name: &str) -> Result<FileLock, LockError> {
    lock_path_async(&layout.locks().join(format!("{name}.lock"))).await
}

/// The lock file of the Java runtime `dir`: `<data>/locks/java/<dir>.lock`.
fn runtime_lock_path(layout: &Layout, dir: &RelPath) -> std::path::PathBuf {
    let mut path = dir.to_path(&layout.locks().join("java")).into_os_string();
    path.push(".lock");
    path.into()
}

/// Waits for a shared lock on the Java runtime `dir`. A game holds it for as
/// long as it runs on that runtime; it conflicts with the exclusive
/// [`try_lock_runtime`] only.
pub async fn lock_runtime_shared(layout: &Layout, dir: &RelPath) -> Result<FileLock, LockError> {
    let path = runtime_lock_path(layout, dir);
    let for_error = path.clone();
    tokio::task::spawn_blocking(move || {
        let file = open(&path)?;
        file.lock_shared()
            .map_err(|source| LockError::Io { path, source })?;
        Ok(FileLock { _file: file })
    })
    .await
    .map_err(|e| LockError::Io {
        path: for_error,
        source: io::Error::other(e),
    })?
}

/// Takes the exclusive lock on the Java runtime `dir` if no game and no other
/// sync holds it. A refusal is retried briefly (about 90 ms) before it
/// counts. Take it only while holding `lock_named(layout, "java")`.
pub async fn try_lock_runtime(
    layout: &Layout,
    dir: &RelPath,
) -> Result<Option<FileLock>, LockError> {
    try_lock_path_retry(&runtime_lock_path(layout, dir)).await
}

/// How often a cancellable wait tries the lock again.
const WAIT_POLL: Duration = Duration::from_millis(50);

/// Waits for the lock on `path`, shared or exclusive, by trying it every
/// [`WAIT_POLL`]. No thread is left blocked on the file, so giving up leaves
/// nothing behind. `on_busy` runs once, when the first try found the lock
/// held. `None` means `cancel` was cancelled before the lock was ours.
async fn lock_path_or_cancel(
    path: &Path,
    shared: bool,
    cancel: &CancelToken,
    on_busy: impl FnOnce(),
) -> Result<Option<FileLock>, LockError> {
    if cancel.is_cancelled() {
        return Ok(None);
    }
    let file = open(path)?;
    let io_err = |source| LockError::Io {
        path: path.to_owned(),
        source,
    };
    let mut on_busy = Some(on_busy);
    loop {
        let tried = if shared {
            file.try_lock_shared()
        } else {
            file.try_lock()
        };
        match tried {
            Ok(()) => return Ok(Some(FileLock { _file: file })),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(source)) => return Err(io_err(source)),
        }
        if let Some(on_busy) = on_busy.take() {
            on_busy();
        }
        tokio::select! {
            () = cancel.cancelled() => return Ok(None),
            () = tokio::time::sleep(WAIT_POLL) => {}
        }
    }
}

/// [`lock_sync`] that gives up (`None`) on `cancel`. `on_busy` runs once when
/// another holder has the lock.
pub async fn lock_sync_or_cancel(
    layout: &Layout,
    profile: &ProfileId,
    cancel: &CancelToken,
    on_busy: impl FnOnce(),
) -> Result<Option<FileLock>, LockError> {
    lock_path_or_cancel(
        &layout.locks().join(format!("{profile}.sync.lock")),
        false,
        cancel,
        on_busy,
    )
    .await
}

/// [`lock_named`] that gives up (`None`) on `cancel`.
pub async fn lock_named_or_cancel(
    layout: &Layout,
    name: &str,
    cancel: &CancelToken,
) -> Result<Option<FileLock>, LockError> {
    lock_path_or_cancel(
        &layout.locks().join(format!("{name}.lock")),
        false,
        cancel,
        || {},
    )
    .await
}

/// [`lock_runtime_shared`] that gives up (`None`) on `cancel`.
pub async fn lock_runtime_shared_or_cancel(
    layout: &Layout,
    dir: &RelPath,
    cancel: &CancelToken,
) -> Result<Option<FileLock>, LockError> {
    lock_path_or_cancel(&runtime_lock_path(layout, dir), true, cancel, || {}).await
}
