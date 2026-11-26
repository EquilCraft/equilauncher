//! The player data directory: where it lives by default, how it is moved and
//! how several launcher instances share it.
//!
//! The default location always holds `instance.lock`, the single-instance
//! `launcher.lock` and, on Unix when its path fits `sun_path`, `launcher.sock`
//! (a longer path moves the socket to the runtime dir), and, once the data is
//! moved elsewhere, `relocated.txt` with the new root.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use equil_format::paths::ProfileId;
use equil_format::platform::Os;

use crate::atomic::write_atomic;
use crate::single_instance;

const INSTANCE_LOCK: &str = "instance.lock";
const POINTER_FILE: &str = "relocated.txt";

#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    #[error("cannot find the home directory")]
    NoHomeDir,
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("the target directory {0} is not empty")]
    TargetNotEmpty(PathBuf),
    #[error("the target {0} is the data directory itself or lies inside it")]
    TargetInsideSource(PathBuf),
    #[error("the path {0} is not valid UTF-8")]
    NonUtf8Path(PathBuf),
    #[error("other launcher instances are running")]
    OtherInstancesRunning,
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> DataDirError {
    let path = path.to_owned();
    move |source| DataDirError::Io { path, source }
}

/// The OS this binary was built for, as far as default paths are concerned.
fn current_os() -> Os {
    if cfg!(windows) {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::Macos
    } else if cfg!(target_os = "freebsd") {
        Os::Bsd
    } else {
        Os::Linux
    }
}

/// The default data directory of `project_name` on this machine.
pub fn default_root(project_name: &str) -> Result<PathBuf, DataDirError> {
    let home = dirs::home_dir().ok_or(DataDirError::NoHomeDir)?;
    let roaming = if current_os() == Os::Windows {
        dirs::config_dir().ok_or(DataDirError::NoHomeDir)?
    } else {
        // Not used outside Windows.
        home.clone()
    };
    Ok(default_root_for(
        current_os(),
        &home,
        &roaming,
        project_name,
    ))
}

/// Windows: `<roaming>/<name>`, elsewhere `<home>/.<name>`.
pub fn default_root_for(os: Os, home: &Path, roaming: &Path, name: &str) -> PathBuf {
    match os {
        Os::Windows => roaming.join(name),
        Os::Linux | Os::Macos | Os::Bsd => home.join(format!(".{name}")),
    }
}

/// Paths inside a data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    root: PathBuf,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn clients(&self, profile: &ProfileId) -> PathBuf {
        self.root.join("clients").join(profile.as_str())
    }

    /// Parent of the Java directories, shared by all profiles.
    pub fn java_root(&self) -> PathBuf {
        self.root.join("java")
    }

    pub fn assets(&self) -> PathBuf {
        self.root.join("assets")
    }

    pub fn state(&self, profile: &ProfileId) -> PathBuf {
        self.root.join("state").join(format!("{profile}.json"))
    }

    /// The cache of the manifest view of a profile; a directory apart from
    /// `state/<id>.json`, since an id cannot contain `/`.
    pub fn view_cache(&self, profile: &ProfileId) -> PathBuf {
        self.root.join("state").join("views").join(profile.as_str())
    }

    /// The contact lines of the last verified manifest. It sits in the root,
    /// not under `state/`, where a profile named `contacts` would collide.
    pub fn last_contacts(&self) -> PathBuf {
        self.root.join("contacts.json")
    }

    pub fn locks(&self) -> PathBuf {
        self.root.join("locks")
    }

    pub fn alts(&self) -> PathBuf {
        self.root.join("alts")
    }
}

/// The data directory in use: the path in `<default>/relocated.txt` if that
/// file exists and is not blank, else `default` itself.
pub fn resolve(default: &Path) -> Result<Layout, DataDirError> {
    let pointer = default.join(POINTER_FILE);
    match fs::read_to_string(&pointer) {
        Ok(text) => {
            let target = text.trim();
            Ok(Layout::new(if target.is_empty() {
                default.to_owned()
            } else {
                PathBuf::from(target)
            }))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Layout::new(default)),
        Err(e) => Err(io_err(&pointer)(e)),
    }
}

/// A shared lock on `<default>/instance.lock`, held while this launcher
/// instance lives. Moving the data needs the exclusive lock, so it only
/// succeeds when this is the only instance.
#[derive(Debug)]
pub struct InstanceLock {
    file: File,
}

impl InstanceLock {
    pub fn acquire(default: &Path) -> Result<Self, DataDirError> {
        fs::create_dir_all(default).map_err(io_err(default))?;
        let path = default.join(INSTANCE_LOCK);
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(io_err(&path))?;
        file.lock_shared().map_err(io_err(&path))?;
        Ok(Self { file })
    }
}

/// Moves the data directory `from` to `to` and points `default` at it (or
/// removes the pointer when `to` is `default`). Needs the only instance
/// running. Nothing is followed: links are moved as links.
///
/// A failure in the middle can leave some entries in `to` and the rest in
/// `from`; the pointer is only written after everything was moved.
pub fn move_data(
    lock: &mut InstanceLock,
    default: &Path,
    from: &Layout,
    to: &Path,
) -> Result<Layout, DataDirError> {
    let to_is_default = to == default;
    check_target(from.root(), to, to_is_default)?;

    let lock_path = default.join(INSTANCE_LOCK);
    lock.file.unlock().map_err(io_err(&lock_path))?;
    match lock.file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            lock.file.lock_shared().map_err(io_err(&lock_path))?;
            return Err(DataDirError::OtherInstancesRunning);
        }
        Err(TryLockError::Error(e)) => {
            let _ = lock.file.lock_shared();
            return Err(io_err(&lock_path)(e));
        }
    }

    let result = move_entries(from.root(), to).and_then(|()| write_pointer(default, to));
    // Back to shared even when the move failed.
    let downgrade = lock.file.lock_shared().map_err(io_err(&lock_path));
    result?;
    downgrade?;
    Ok(Layout::new(to))
}

/// Entries that stay in the default directory when the data moves.
fn is_reserved(name: &std::ffi::OsStr) -> bool {
    name == INSTANCE_LOCK
        || name == POINTER_FILE
        || name == single_instance::LOCK_FILE
        || name == single_instance::SOCKET_FILE
}

fn check_target(from: &Path, to: &Path, to_is_default: bool) -> Result<(), DataDirError> {
    if to == from || to.starts_with(from) || canonical_ancestor(to).starts_with(canonical(from)) {
        return Err(DataDirError::TargetInsideSource(to.to_owned()));
    }
    match fs::read_dir(to) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(io_err(to))?;
                // The default directory still holds our lock and pointer.
                if !(to_is_default && is_reserved(&entry.file_name())) {
                    return Err(DataDirError::TargetNotEmpty(to.to_owned()));
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        // A file or a link to nowhere, not a directory.
        Err(e) if e.kind() == io::ErrorKind::NotADirectory => {
            Err(DataDirError::TargetNotEmpty(to.to_owned()))
        }
        Err(e) => Err(io_err(to)(e)),
    }
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// Canonical form of the nearest existing ancestor of `path`, with the
/// missing tail appended back.
fn canonical_ancestor(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut current = path;
    loop {
        if let Ok(real) = fs::canonicalize(current) {
            return tail.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (current.parent(), current.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_owned());
                current = parent;
            }
            _ => return path.to_owned(),
        }
    }
}

fn move_entries(from: &Path, to: &Path) -> Result<(), DataDirError> {
    fs::create_dir_all(to).map_err(io_err(to))?;
    let entries = match fs::read_dir(from) {
        Ok(entries) => entries,
        // Nothing was ever created there.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_err(from)(e)),
    };
    for entry in entries {
        let entry = entry.map_err(io_err(from))?;
        if is_reserved(&entry.file_name()) {
            continue;
        }
        let source = entry.path();
        let target = to.join(entry.file_name());
        if fs::rename(&source, &target).is_err() {
            // Typically another file system: copy, then delete the source.
            if let Err(e) = copy_entry(&source, &target) {
                let _ = remove_entry(&target);
                return Err(e);
            }
            remove_entry(&source)?;
        }
    }
    Ok(())
}

fn write_pointer(default: &Path, to: &Path) -> Result<(), DataDirError> {
    let pointer = default.join(POINTER_FILE);
    if to == default {
        return match fs::remove_file(&pointer) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_err(&pointer)(e)),
        };
    }
    let text = to
        .to_str()
        .ok_or_else(|| DataDirError::NonUtf8Path(to.to_owned()))?;
    fs::create_dir_all(default).map_err(io_err(default))?;
    write_atomic(&pointer, text.as_bytes(), false).map_err(io_err(&pointer))
}

/// Copies a file, a directory tree or a link. Links are recreated, never
/// followed.
fn copy_entry(source: &Path, target: &Path) -> Result<(), DataDirError> {
    let meta = fs::symlink_metadata(source).map_err(io_err(source))?;
    let kind = meta.file_type();
    if kind.is_symlink() {
        let link = fs::read_link(source).map_err(io_err(source))?;
        create_link(source, &link, target).map_err(io_err(target))
    } else if kind.is_dir() {
        fs::create_dir(target).map_err(io_err(target))?;
        for entry in fs::read_dir(source).map_err(io_err(source))? {
            let entry = entry.map_err(io_err(source))?;
            copy_entry(&entry.path(), &target.join(entry.file_name()))?;
        }
        fs::set_permissions(target, meta.permissions()).map_err(io_err(target))
    } else if kind.is_file() {
        fs::copy(source, target).map(drop).map_err(io_err(target))
    } else {
        Err(io_err(source)(io::Error::other("unsupported file type")))
    }
}

#[cfg(unix)]
fn create_link(_source: &Path, link: &Path, target: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(link, target)
}

#[cfg(windows)]
fn create_link(source: &Path, link: &Path, target: &Path) -> io::Result<()> {
    // Resolved relative to the link's own directory, as the OS does.
    let resolved = source
        .parent()
        .map_or_else(|| link.to_owned(), |p| p.join(link));
    if fs::metadata(resolved).is_ok_and(|m| m.is_dir()) {
        std::os::windows::fs::symlink_dir(link, target)
    } else {
        std::os::windows::fs::symlink_file(link, target)
    }
}

/// Deletes a file, a link or a directory tree without following links.
fn remove_entry(path: &Path) -> Result<(), DataDirError> {
    let meta = fs::symlink_metadata(path).map_err(io_err(path))?;
    let result = if meta.file_type().is_dir() {
        fs::remove_dir_all(path)
    } else {
        // A directory link on Windows is removed like a directory.
        fs::remove_file(path).or_else(|e| {
            if cfg!(windows) {
                fs::remove_dir(path)
            } else {
                Err(e)
            }
        })
    };
    result.map_err(io_err(path))
}

#[cfg(all(test, unix))]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn view_cache_sits_under_state_views() {
        let layout = Layout::new("/root");
        let id = ProfileId::new("main").unwrap();
        assert_eq!(layout.view_cache(&id), Path::new("/root/state/views/main"));
    }

    /// The copy fallback is what runs across file systems; renames cannot
    /// reach it in a single-file-system test.
    #[test]
    fn copy_and_remove_keep_links_as_links() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), b"keep").unwrap();

        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub/f"), b"f").unwrap();
        std::os::unix::fs::symlink(&outside, src.join("link")).unwrap();

        let dst = tmp.path().join("dst");
        copy_entry(&src, &dst).unwrap();
        assert!(fs::symlink_metadata(dst.join("link")).unwrap().is_symlink());
        assert_eq!(fs::read_link(dst.join("link")).unwrap(), outside);
        assert_eq!(fs::read(dst.join("sub/f")).unwrap(), b"f");

        remove_entry(&src).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");
    }
}
