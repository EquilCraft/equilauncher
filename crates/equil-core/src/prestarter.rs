//! The launcher's side of the prestarter: following its exit, putting the
//! prestarter it staged in place of the running one, and starting it.
//!
//! The prestarter holds `prestarter.lock` in the install directory for its
//! whole life and may leave a downloaded replacement of itself in
//! `prestarter.new`. A process cannot replace its own file everywhere, so the
//! launcher does it once the prestarter is gone. Nothing unverified is written
//! to the prestarter's path: the staged file must match the artifact of the
//! saved, signed release.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use equil_format::FormatError;
use equil_format::hash::{Blake3Hash, hash_file};
use equil_format::install::{
    APPIMAGE_ENV, ARG_DEBUG, InstallRecord, PRESTARTER_LOCK, RECORD_FILE, RELEASE_FILE,
    RELEASE_REF_FILE, STAGED_PRESTARTER,
};
use equil_format::platform::Platform;
use equil_format::release::{ArtifactKind, ReleaseError, ReleaseManifest};
use equil_format::sign::PublicKey;
use equil_format::signed_ref::SignedRef;
use tokio::sync::watch;

/// How long a replacement is retried while Windows denies access, e.g. while
/// the exiting prestarter's file is still locked.
const REPLACE_RETRY_FOR: Duration = Duration::from_secs(2);
const REPLACE_RETRY_PAUSE: Duration = Duration::from_millis(50);
const OLD_SUFFIX: &str = ".old";

/// What [`update_prestarter`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrestarterUpdate {
    /// Nothing was staged, there is no prestarter to replace, or the staged
    /// file is the one in place already.
    UpToDate,
    /// The staged file now is the prestarter.
    Replaced,
    /// The prestarter's file or its directory cannot be written. The staged
    /// file is kept for another try.
    NotWritable,
}

#[derive(Debug, thiserror::Error)]
pub enum PrestarterError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("install record: {0}")]
    Record(FormatError),
    #[error("the install record has no prestarter")]
    NotRecorded,
    #[error("the saved release cannot be read: {0}")]
    SavedRelease(FormatError),
    #[error("the saved release is not authentic: {0}")]
    Release(#[from] ReleaseError),
    #[error("the saved release has no {kind} for {platform}")]
    NoArtifact { kind: String, platform: Platform },
    #[error("the staged prestarter does not match the release")]
    Mismatch,
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> PrestarterError {
    let path = path.to_owned();
    move |source| PrestarterError::Io { path, source }
}

/// What follows the prestarter. Clone it freely.
#[derive(Debug, Clone)]
pub struct PrestarterWatch {
    /// `true` once the prestarter has let go of its lock (it exited, or none
    /// ran). Never goes back to `false`.
    pub exited: watch::Receiver<bool>,
    /// The outcome of the replacement, published after `exited` and after the
    /// lock is released again. It stays `None`, and the sender is gone, when
    /// the update failed (that is logged).
    pub update: watch::Receiver<Option<PrestarterUpdate>>,
}

/// Waits for the prestarter's lock on one thread, then replaces the
/// prestarter from `prestarter.new` while holding it.
pub fn follow(install_dir: PathBuf, trusted: Vec<PublicKey>) -> PrestarterWatch {
    let (exited_tx, exited) = watch::channel(false);
    let (update_tx, update) = watch::channel(None);
    let spawned = thread::Builder::new()
        .name("prestarter-follow".to_owned())
        .spawn({
            let install_dir = install_dir.clone();
            move || {
                let lock = match take_lock(&install_dir) {
                    Ok(lock) => lock,
                    Err(error) => {
                        tracing::warn!("cannot follow the prestarter: {error}");
                        // Nothing to wait for: Play must not hang on it.
                        exited_tx.send_replace(true);
                        return;
                    }
                };
                exited_tx.send_replace(true);
                remove_aside_files(&install_dir);
                let outcome = match Platform::current() {
                    Some(platform) => update_prestarter(&install_dir, &trusted, platform),
                    None => Ok(PrestarterUpdate::UpToDate),
                };
                drop(lock);
                match outcome {
                    Ok(update) => {
                        update_tx.send_replace(Some(update));
                    }
                    Err(error) => tracing::warn!("cannot update the prestarter: {error}"),
                }
            }
        });
    if let Err(error) = spawned {
        // The closure and its senders are gone: the receivers see the end.
        tracing::warn!("cannot follow the prestarter: {error}");
    }
    PrestarterWatch { exited, update }
}

/// Blocks until `prestarter.lock` is ours; creates the directory and the file.
fn take_lock(install_dir: &Path) -> Result<File, PrestarterError> {
    fs::create_dir_all(install_dir).map_err(io_err(install_dir))?;
    let path = install_dir.join(PRESTARTER_LOCK);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(io_err(&path))?;
    file.lock().map_err(io_err(&path))?;
    Ok(file)
}

/// Puts `<install_dir>/prestarter.new` over the recorded prestarter file when
/// it is the verified artifact of the saved release and differs from the file
/// in place. The caller holds `prestarter.lock`.
pub fn update_prestarter(
    install_dir: &Path,
    trusted: &[PublicKey],
    platform: Platform,
) -> Result<PrestarterUpdate, PrestarterError> {
    let staged = install_dir.join(STAGED_PRESTARTER);
    if !exists(&staged)? {
        return Ok(PrestarterUpdate::UpToDate);
    }
    let Some((target, kind)) = recorded_prestarter(install_dir)? else {
        // Never create a prestarter nobody recorded.
        return Ok(PrestarterUpdate::UpToDate);
    };
    if !exists(&target)? {
        return Ok(PrestarterUpdate::UpToDate);
    }

    let expected = match verified_artifact(install_dir, trusted, kind, platform, &staged) {
        Ok(expected) => expected,
        Err(error) => {
            // What cannot be proven is not kept.
            remove_staged(&staged);
            return Err(error);
        }
    };
    let (current, _) = hash_file(&target).map_err(io_err(&target))?;
    if current == expected {
        remove_staged(&staged);
        return Ok(PrestarterUpdate::UpToDate);
    }

    match replace(&staged, &target) {
        Ok(()) => {
            remove_staged(&staged);
            Ok(PrestarterUpdate::Replaced)
        }
        Err(error) if not_writable(&error) => Ok(PrestarterUpdate::NotWritable),
        Err(error) => Err(io_err(&target)(error)),
    }
}

fn exists(path: &Path) -> Result<bool, PrestarterError> {
    match fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_err(path)(e)),
    }
}

fn remove_staged(staged: &Path) {
    if let Err(error) = fs::remove_file(staged)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!("cannot delete {}: {error}", staged.display());
    }
}

fn not_writable(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    )
}

/// The recorded prestarter file and its kind, if `install.json` has one.
fn recorded_prestarter(
    install_dir: &Path,
) -> Result<Option<(PathBuf, ArtifactKind)>, PrestarterError> {
    let path = install_dir.join(RECORD_FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(&path)(e)),
    };
    let record = InstallRecord::from_json(&bytes).map_err(PrestarterError::Record)?;
    Ok(record
        .prestarter
        .map(|location| (PathBuf::from(location.path), location.kind)))
}

/// Re-verifies the saved release and checks `staged` against its artifact of
/// `kind`. Returns the artifact's hash.
fn verified_artifact(
    install_dir: &Path,
    trusted: &[PublicKey],
    kind: ArtifactKind,
    platform: Platform,
    staged: &Path,
) -> Result<Blake3Hash, PrestarterError> {
    let read = |name: &str| {
        let path = install_dir.join(name);
        fs::read(&path).map_err(io_err(&path))
    };
    let signed =
        SignedRef::from_json(&read(RELEASE_REF_FILE)?).map_err(PrestarterError::SavedRelease)?;
    let release = ReleaseManifest::open(&signed, &read(RELEASE_FILE)?, trusted)?;
    let artifact = release
        .artifact(kind, platform)
        .ok_or_else(|| PrestarterError::NoArtifact {
            kind: kind.to_string(),
            platform,
        })?;
    let (hash, size) = hash_file(staged).map_err(io_err(staged))?;
    if hash != artifact.hash || size != artifact.size {
        return Err(PrestarterError::Mismatch);
    }
    Ok(artifact.hash)
}

/// Puts `staged` over `target`. Windows may deny access for a moment while the
/// old file is still in use, so it is retried for a short time there.
fn replace(staged: &Path, target: &Path) -> io::Result<()> {
    let deadline = Instant::now() + REPLACE_RETRY_FOR;
    loop {
        match replace_once(staged, target) {
            Err(e)
                if cfg!(windows)
                    && e.kind() == io::ErrorKind::PermissionDenied
                    && Instant::now() < deadline =>
            {
                thread::sleep(REPLACE_RETRY_PAUSE);
            }
            result => return result,
        }
    }
}

/// Copies `staged` next to `target`, gives the copy the target's permissions
/// and renames it over the target. On Windows, a target that cannot be
/// replaced is moved aside to `<name>.<millis>.old` first (a running
/// executable can be renamed but not overwritten).
fn replace_once(staged: &Path, target: &Path) -> io::Result<()> {
    let permissions = fs::metadata(target)?.permissions();
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = target.with_file_name(format!(".{name}.{}.new", std::process::id()));
    let result = (|| {
        fs::copy(staged, &temp)?;
        fs::set_permissions(&temp, permissions)?;
        match fs::rename(&temp, target) {
            Err(e) if cfg!(windows) => rename_after_aside(&temp, target).map_err(|_| e),
            result => result,
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Moves `target` aside and renames `temp` into its place. When that fails,
/// the old file goes back.
fn rename_after_aside(temp: &Path, target: &Path) -> io::Result<()> {
    let aside = move_aside(target)?;
    fs::rename(temp, target).inspect_err(|_| {
        let _ = fs::rename(&aside, target);
    })
}

/// Renames `path` to `<name>.<millis>.old` and returns the new path.
fn move_aside(path: &Path) -> io::Result<PathBuf> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let mut name = path.file_name().map(OsString::from).unwrap_or_default();
    name.push(format!(".{millis}{OLD_SUFFIX}"));
    let aside = path.with_file_name(name);
    fs::rename(path, &aside)?;
    Ok(aside)
}

/// Best effort: deletes `<name>.<millis>.old` files next to the recorded
/// prestarter. Only plain files go; a link is never followed.
fn remove_aside_files(install_dir: &Path) {
    let Ok(Some((target, _))) = recorded_prestarter(install_dir) else {
        return;
    };
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some(file) = file.to_str() else { continue };
        let is_aside = file
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(OLD_SUFFIX))
            .is_some_and(|millis| !millis.is_empty() && millis.bytes().all(|b| b.is_ascii_digit()));
        // `file_type` does not follow links.
        if is_aside && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Starts the prestarter of the install record, detached from the launcher:
/// no stdin, its own process group on Unix. With `debug` it gets `--debug`.
pub fn start_prestarter(install_dir: &Path, debug: bool) -> Result<(), PrestarterError> {
    let Some((path, _)) = recorded_prestarter(install_dir)? else {
        return Err(PrestarterError::NotRecorded);
    };
    let mut command = Command::new(&path);
    if debug {
        command.arg(ARG_DEBUG);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The launcher may run from an AppImage; the prestarter must not take
    // that for its own location.
    for name in APPIMAGE_ENV {
        command.env_remove(name);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    // The child outlives this process; it is never waited for.
    command.spawn().map(drop).map_err(io_err(&path))
}
