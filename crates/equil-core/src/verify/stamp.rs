//! Stamps: what each watched path was when its watch began, to tell an event
//! that changed nothing from a change.
//!
//! On Unix a stamp is the device, inode, mode, link count, owner, size,
//! modification time and change time of a path, read without following
//! links. Every change to a file's content, mode, owner, links or names sets
//! its change time to the current time, and no program can set it to
//! anything else short of changing the system clock; a file put in another's
//! place has another inode. So a path whose stamp is still the same was not
//! changed, not even by a change that was undone since.
//!
//! That holds only where the file system keeps a change time of its own. FAT
//! and exFAT keep none, and macOS reports their modification time for it,
//! which any program can set. Stamps are needed only for the sources of APFS
//! clones, and APFS keeps a change time, so paths get stamps only on the
//! device of a directory where a clone works (see [`cloning_device`]).
//!
//! Windows has no change time in `std`, so there nothing gets a stamp and
//! every event counts.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use uuid::Uuid;
use walkdir::WalkDir;

/// The start of a clone probe's file name; a random id follows.
const PROBE_PREFIX: &str = ".equil-clone-";

/// The stamps of the paths under some roots.
#[derive(Debug, Default)]
pub(super) struct Snapshot {
    stamps: HashMap<PathBuf, Stamp>,
}

impl Snapshot {
    /// Stamps every path under `roots` on the device `dev`, the roots
    /// included, without following links. A path that cannot be read or lies
    /// on another device gets no stamp, so its events always count.
    pub(super) fn take(roots: &[PathBuf], dev: u64) -> Self {
        let mut stamps = HashMap::new();
        for root in roots {
            let walker = WalkDir::new(root)
                .follow_links(false)
                .follow_root_links(false);
            for entry in walker.into_iter().flatten() {
                if let Some(stamp) = Stamp::of(entry.path()).filter(|s| s.dev() == dev) {
                    stamps.insert(entry.into_path(), stamp);
                }
            }
        }
        Self { stamps }
    }

    /// True when `path` got a stamp and still has exactly that stamp.
    pub(super) fn unchanged(&self, path: &Path) -> bool {
        self.stamps
            .get(path)
            .is_some_and(|before| Stamp::of(path).as_ref() == Some(before))
    }
}

/// The device of `dir` when a file can be cloned there, else `None`. Clones
/// a scratch file in `dir` and removes both again.
pub(super) fn cloning_device(dir: &Path) -> Option<u64> {
    let dev = Stamp::of(dir)?.dev();
    let probe = dir.join(format!("{PROBE_PREFIX}{}", Uuid::new_v4().simple()));
    let mut clone = probe.clone().into_os_string();
    clone.push("-clone");
    let clone = PathBuf::from(clone);
    let cloned = fs::write(&probe, b"x").is_ok() && reflink_copy::reflink(&probe, &clone).is_ok();
    for path in [&probe, &clone] {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                tracing::warn!("cannot remove the clone probe {}: {error}", path.display());
            }
            _ => {}
        }
    }
    cloned.then_some(dev)
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    mode: u32,
    nlink: u64,
    uid: u32,
    gid: u32,
    size: u64,
    /// Seconds and nanoseconds.
    mtime: (i64, i64),
    /// Seconds and nanoseconds; the one a program cannot set.
    ctime: (i64, i64),
}

#[cfg(unix)]
impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;

        let meta = fs::symlink_metadata(path).ok()?;
        Some(Self {
            dev: meta.dev(),
            ino: meta.ino(),
            mode: meta.mode(),
            nlink: meta.nlink(),
            uid: meta.uid(),
            gid: meta.gid(),
            size: meta.size(),
            mtime: (meta.mtime(), meta.mtime_nsec()),
            ctime: (meta.ctime(), meta.ctime_nsec()),
        })
    }

    fn dev(&self) -> u64 {
        self.dev
    }
}

/// No stamp can be made: there is no change time.
#[cfg(not(unix))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stamp {}

#[cfg(not(unix))]
impl Stamp {
    fn of(_path: &Path) -> Option<Self> {
        None
    }

    fn dev(&self) -> u64 {
        match *self {}
    }
}

#[cfg(all(test, unix))]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;

    /// A file `lib.jar` in a new directory, made long enough ago that a
    /// change now gets a later change time, even where file times keep only
    /// whole seconds.
    fn old_file() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().canonicalize().unwrap().join("lib.jar");
        fs::write(&file, b"library").unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        (dir, file)
    }

    /// The stamps under `root`, on its own device.
    fn snapshot_of(root: &Path) -> Snapshot {
        let dev = fs::symlink_metadata(root).unwrap().dev();
        Snapshot::take(&[root.to_owned()], dev)
    }

    #[test]
    fn reading_or_cloning_a_file_keeps_its_stamp() {
        let (dir, file) = old_file();
        let snapshot = snapshot_of(&file);
        assert_eq!(fs::read(&file).unwrap(), b"library");
        // A clone where the file system can (APFS, btrfs, XFS), else a copy.
        crate::copy::clone_or_copy_file(&file, &dir.path().join("clone.jar")).unwrap();
        assert!(snapshot.unchanged(&file));
    }

    /// Only the change time tells: same size and modification time.
    #[test]
    fn rewriting_a_file_with_its_old_size_and_time_changes_its_stamp() {
        let (_dir, file) = old_file();
        let snapshot = snapshot_of(&file);
        let mtime = fs::metadata(&file).unwrap().modified().unwrap();
        fs::write(&file, b"hacked!").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), mtime);
        assert!(!snapshot.unchanged(&file));
    }

    /// The file another one stood in for, put back.
    #[test]
    fn renaming_a_file_away_and_back_changes_its_stamp() {
        let (dir, file) = old_file();
        let snapshot = snapshot_of(&file);
        let away = dir.path().join("away");
        fs::rename(&file, &away).unwrap();
        fs::rename(&away, &file).unwrap();
        assert!(!snapshot.unchanged(&file));
    }

    #[test]
    fn an_equal_file_in_its_place_changes_its_stamp() {
        let (dir, file) = old_file();
        let snapshot = snapshot_of(&file);
        let mtime = fs::metadata(&file).unwrap().modified().unwrap();
        let other = dir.path().join("other");
        fs::write(&other, b"library").unwrap();
        fs::File::options()
            .write(true)
            .open(&other)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        fs::rename(&other, &file).unwrap();
        assert!(!snapshot.unchanged(&file));
    }

    #[test]
    fn a_new_mode_or_link_changes_its_stamp() {
        let (dir, file) = old_file();
        let snapshot = snapshot_of(&file);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!snapshot.unchanged(&file));

        let snapshot = snapshot_of(&file);
        fs::hard_link(&file, dir.path().join("link")).unwrap();
        assert!(!snapshot.unchanged(&file));
    }

    #[test]
    fn a_removed_or_unknown_path_is_never_unchanged() {
        let (_dir, file) = old_file();
        let snapshot = snapshot_of(&file);
        fs::remove_file(&file).unwrap();
        assert!(!snapshot.unchanged(&file));
        let unknown = file.with_file_name("unknown");
        fs::write(&unknown, b"x").unwrap();
        assert!(!snapshot.unchanged(&unknown));
    }

    /// Every path under a root gets a stamp, the root too; a new entry
    /// changes the stamp of its directory.
    #[test]
    fn a_directory_and_everything_in_it_get_stamps() {
        let (_dir, file) = old_file();
        let root = file.parent().unwrap().to_owned();
        let sub = root.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("a"), b"a").unwrap();
        std::os::unix::fs::symlink(&file, root.join("link")).unwrap();
        let snapshot = snapshot_of(&root);
        for path in [&root, &file, &sub, &sub.join("a"), &root.join("link")] {
            assert!(snapshot.unchanged(path), "{}", path.display());
        }
        std::thread::sleep(Duration::from_millis(1100));
        fs::write(sub.join("b"), b"b").unwrap();
        assert!(!snapshot.unchanged(&sub));
        assert!(snapshot.unchanged(&file));
    }

    #[test]
    fn paths_on_another_device_get_no_stamp() {
        let (_dir, file) = old_file();
        let dev = fs::symlink_metadata(&file).unwrap().dev();
        let snapshot = Snapshot::take(std::slice::from_ref(&file), dev.wrapping_add(1));
        assert!(!snapshot.unchanged(&file));
    }

    /// The probe leaves nothing behind, and finds what a clone by hand finds.
    #[test]
    fn the_clone_probe_finds_the_device_where_clones_work() {
        let dir = tempfile::tempdir().unwrap();
        let by_hand = dir.path().join("by-hand");
        let probed = dir.path().join("probed");
        fs::create_dir(&by_hand).unwrap();
        fs::create_dir(&probed).unwrap();
        fs::write(by_hand.join("a"), b"a").unwrap();
        let clones = reflink_copy::reflink(by_hand.join("a"), by_hand.join("b")).is_ok();
        let dev = fs::symlink_metadata(&probed).unwrap().dev();
        assert_eq!(cloning_device(&probed), clones.then_some(dev));
        assert_eq!(fs::read_dir(&probed).unwrap().count(), 0);
        assert_eq!(cloning_device(&dir.path().join("missing")), None);
    }
}
