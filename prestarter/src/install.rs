//! Writing the install directory: download, verify, replace.
//!
//! Only the prestarter that holds [`PrestarterLock`] calls the writing
//! functions. Every path handed to the file system is built from the install
//! directory and a checked file name, so nothing outside it is touched.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use equil_format::FormatError;
use equil_format::channel::LOCK_FILE;
use equil_format::hash::hash_file;
use equil_format::install::{
    InstallRecord, LAUNCHER_LOG, PRESTARTER_LOCK, PRESTARTER_LOG, PrestarterLocation, RECORD_FILE,
    RELEASE_FILE, RELEASE_REF_FILE, STAGED_PRESTARTER,
};
use equil_format::release::{Artifact, ArtifactKind, ReleaseManifest};

use crate::check::is_plain_file_name;

const PART_SUFFIX: &str = ".part";
const OLD_SUFFIX: &str = ".old";

/// Names the install directory keeps for itself; no artifact may use them.
const RESERVED: [&str; 8] = [
    RECORD_FILE,
    RELEASE_REF_FILE,
    RELEASE_FILE,
    PRESTARTER_LOCK,
    STAGED_PRESTARTER,
    PRESTARTER_LOG,
    LAUNCHER_LOG,
    LOCK_FILE,
];

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{}: {source}", path.display())]
    Format { path: PathBuf, source: FormatError },
    #[error("{0:?} is not a plain file name")]
    InvalidFileName(String),
    #[error("{} does not match the signed release", path.display())]
    Mismatch { path: PathBuf },
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> InstallError + '_ {
    move |source| InstallError::Io {
        path: path.to_owned(),
        source,
    }
}

/// The prestarter's lock on the install directory; released on drop.
#[derive(Debug)]
pub struct PrestarterLock {
    _file: File,
}

/// The install directory of one project.
#[derive(Debug, Clone)]
pub struct Install {
    dir: PathBuf,
}

impl Install {
    /// `<default_root>/launcher`. Nothing is created yet.
    pub fn new(default_root: &Path) -> Self {
        Self {
            dir: equil_format::install::install_dir(default_root),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn ensure_dir(&self) -> Result<(), InstallError> {
        fs::create_dir_all(&self.dir).map_err(io_err(&self.dir))
    }

    /// Takes `prestarter.lock`; `None` while another prestarter holds it.
    pub fn lock(&self) -> Result<Option<PrestarterLock>, InstallError> {
        self.ensure_dir()?;
        let path = self.dir.join(PRESTARTER_LOCK);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io_err(&path))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(PrestarterLock { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(io_err(&path)(e)),
        }
    }

    /// A missing record is a first run.
    pub fn read_record(&self) -> Result<InstallRecord, InstallError> {
        let path = self.dir.join(RECORD_FILE);
        match fs::read(&path) {
            Ok(bytes) => InstallRecord::from_json(&bytes)
                .map_err(|source| InstallError::Format { path, source }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(InstallRecord::new()),
            Err(e) => Err(io_err(&path)(e)),
        }
    }

    pub fn write_record(&self, record: &InstallRecord) -> Result<(), InstallError> {
        self.atomic_write(RECORD_FILE, &record.to_json())
    }

    /// Keeps the raw bytes of the verified release ref and manifest.
    pub fn save_release(
        &self,
        ref_bytes: &[u8],
        manifest_bytes: &[u8],
    ) -> Result<(), InstallError> {
        self.atomic_write(RELEASE_FILE, manifest_bytes)?;
        self.atomic_write(RELEASE_REF_FILE, ref_bytes)
    }

    /// The sequence of the saved release; `None` when none is saved or it
    /// cannot be read.
    pub fn saved_sequence(&self) -> Option<u64> {
        let bytes = fs::read(self.dir.join(RELEASE_FILE)).ok()?;
        ReleaseManifest::from_json(&bytes).ok().map(|m| m.sequence)
    }

    /// The installed launcher, when the record names it and the file exists.
    pub fn launcher_path(&self, record: &InstallRecord) -> Option<PathBuf> {
        let name = record.launcher_file.as_deref()?;
        check_name(name).ok()?;
        let path = self.dir.join(name);
        path.is_file().then_some(path)
    }

    /// Where the artifact is downloaded to: `<file_name>.part`.
    pub fn part_path(&self, artifact: &Artifact) -> Result<PathBuf, InstallError> {
        check_name(&artifact.file_name)?;
        Ok(self
            .dir
            .join(format!("{}{PART_SUFFIX}", artifact.file_name)))
    }

    /// Verifies the downloaded `.part`, puts it in place of the launcher and
    /// records it. A file installed under another name is deleted afterwards.
    pub fn commit_launcher(
        &self,
        record: &mut InstallRecord,
        artifact: &Artifact,
    ) -> Result<PathBuf, InstallError> {
        let part = self.part_path(artifact)?;
        let target = self.dir.join(&artifact.file_name);
        if !is_current(&part, artifact) {
            return Err(InstallError::Mismatch { path: part });
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&part, fs::Permissions::from_mode(0o755)).map_err(io_err(&part))?;
        }
        replace_file(&part, &target).map_err(io_err(&target))?;

        let previous = record.launcher_file.replace(artifact.file_name.clone());
        self.write_record(record)?;
        if let Some(old) = previous.filter(|old| *old != artifact.file_name) {
            self.remove_launcher_file(&old);
        }
        Ok(target)
    }

    /// Deletes a launcher file that is no longer in use. Best effort.
    fn remove_launcher_file(&self, name: &str) {
        if check_name(name).is_err() {
            tracing::warn!("not deleting the old launcher file {name:?}: not a plain file name");
            return;
        }
        let path = self.dir.join(name);
        if let Err(e) = remove_or_aside(&path) {
            tracing::warn!("cannot delete the old launcher {}: {e}", path.display());
        }
    }

    /// Where the staged prestarter waits for the launcher.
    pub fn staged_path(&self) -> PathBuf {
        self.dir.join(STAGED_PRESTARTER)
    }

    pub fn staged_is(&self, artifact: &Artifact) -> bool {
        is_current(&self.staged_path(), artifact)
    }

    /// Deletes `*.old` and `*.part` in the install directory. Errors are
    /// ignored: a leftover is harmless.
    pub fn clean_leftovers(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !(name.ends_with(OLD_SUFFIX) || name.ends_with(PART_SUFFIX)) {
                continue;
            }
            // `file_type` does not follow links; only plain files go.
            if entry.file_type().is_ok_and(|t| t.is_file()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Writes to `<name>.part` in the same directory, then renames over `name`.
    fn atomic_write(&self, name: &str, bytes: &[u8]) -> Result<(), InstallError> {
        self.ensure_dir()?;
        let target = self.dir.join(name);
        let temp = self.dir.join(format!("{name}{PART_SUFFIX}"));
        let written = File::create(&temp).and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        });
        written
            .and_then(|()| fs::rename(&temp, &target))
            .map_err(|e| {
                let _ = fs::remove_file(&temp);
                io_err(&target)(e)
            })
    }
}

/// Size and BLAKE3 of the file at `path` equal the artifact's. A missing or
/// unreadable file is not current.
pub fn is_current(path: &Path, artifact: &Artifact) -> bool {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() == artifact.size => {}
        _ => return false,
    }
    hash_file(path).is_ok_and(|(hash, size)| hash == artifact.hash && size == artifact.size)
}

/// A plain file name (see [`is_plain_file_name`]), none of the install
/// directory's own files and no leftover suffix.
fn check_name(name: &str) -> Result<(), InstallError> {
    // `*.part` and `*.old` are leftovers the next start deletes.
    if !is_plain_file_name(name)
        || RESERVED.contains(&name)
        || name.ends_with(PART_SUFFIX)
        || name.ends_with(OLD_SUFFIX)
    {
        return Err(InstallError::InvalidFileName(name.to_owned()));
    }
    Ok(())
}

/// Renames `from` over `to`. Where an executable in use cannot be replaced
/// (Windows), the old file is moved aside first.
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    if cfg!(windows) {
        remove_or_aside(to)?;
    }
    fs::rename(from, to)
}

/// Removes the file, or renames it to `<name>.<millis>.old` when it cannot be
/// removed on Windows. A missing file is fine.
fn remove_or_aside(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) if cfg!(windows) => move_aside(path).map_err(|_| e),
        Err(e) => Err(e),
    }
}

fn move_aside(path: &Path) -> io::Result<()> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let mut name = path.file_name().map(OsString::from).unwrap_or_default();
    name.push(format!(".{millis}{OLD_SUFFIX}"));
    fs::rename(path, path.with_file_name(name))
}

/// Where this prestarter runs from: `$APPIMAGE` for an AppImage, else the
/// executable. `None` when the path is not UTF-8 or unknown.
pub fn own_location() -> Option<PrestarterLocation> {
    own_location_from(
        std::env::var_os("APPIMAGE").map(PathBuf::from),
        std::env::current_exe().ok(),
    )
}

fn own_location_from(
    appimage: Option<PathBuf>,
    exe: Option<PathBuf>,
) -> Option<PrestarterLocation> {
    let (path, kind) = match appimage {
        Some(path) if path.is_absolute() && path.exists() => {
            (path, ArtifactKind::PrestarterAppimage)
        }
        _ => (exe?, ArtifactKind::Prestarter),
    };
    Some(PrestarterLocation {
        path: path.to_str()?.to_owned(),
        kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support as ts;
    use equil_format::platform::{Arch, Os, Platform};
    use equil_format::release::ReleaseManifest;

    fn artifact(name: &str, bytes: &[u8]) -> Artifact {
        ts::artifact(
            ArtifactKind::Launcher,
            Platform::new(Os::Linux, Arch::X86_64),
            name,
            bytes,
        )
    }

    fn setup() -> (tempfile::TempDir, Install) {
        let root = tempfile::tempdir().unwrap();
        let install = Install::new(root.path());
        install.ensure_dir().unwrap();
        (root, install)
    }

    fn put_part(install: &Install, artifact: &Artifact, bytes: &[u8]) {
        fs::write(install.part_path(artifact).unwrap(), bytes).unwrap();
    }

    #[test]
    fn install_dir_is_under_the_default_root() {
        let install = Install::new(Path::new("/root"));
        assert_eq!(install.dir(), Path::new("/root/launcher"));
    }

    #[test]
    fn the_second_lock_waits_for_the_first() {
        let root = tempfile::tempdir().unwrap();
        let install = Install::new(root.path());
        let first = install.lock().unwrap();
        assert!(first.is_some());
        assert!(install.lock().unwrap().is_none());
        drop(first);
        assert!(install.lock().unwrap().is_some());
    }

    #[test]
    fn missing_record_is_a_first_run() {
        let (_root, install) = setup();
        assert_eq!(install.read_record().unwrap(), InstallRecord::new());
    }

    #[test]
    fn record_round_trips() {
        let (_root, install) = setup();
        let mut record = InstallRecord::new();
        record.launcher_kind = ArtifactKind::LauncherAppimage;
        record.launcher_file = Some("game.AppImage".to_owned());
        record.prestarter = Some(PrestarterLocation {
            path: "/opt/prestarter".to_owned(),
            kind: ArtifactKind::Prestarter,
        });
        install.write_record(&record).unwrap();
        assert_eq!(install.read_record().unwrap(), record);
        assert!(!install.dir().join("install.json.part").exists());
    }

    #[test]
    fn corrupt_record_is_an_error() {
        let (_root, install) = setup();
        fs::write(install.dir().join(RECORD_FILE), b"{").unwrap();
        assert!(matches!(
            install.read_record(),
            Err(InstallError::Format { .. })
        ));
    }

    #[test]
    fn release_round_trips_and_gives_the_sequence() {
        let (_root, install) = setup();
        assert_eq!(install.saved_sequence(), None);
        let manifest = ReleaseManifest::new(7, 42, Vec::new()).to_json();
        install.save_release(b"ref-bytes", &manifest).unwrap();
        assert_eq!(
            fs::read(install.dir().join(RELEASE_REF_FILE)).unwrap(),
            b"ref-bytes"
        );
        assert_eq!(
            fs::read(install.dir().join(RELEASE_FILE)).unwrap(),
            manifest
        );
        assert_eq!(install.saved_sequence(), Some(42));
    }

    #[test]
    fn unreadable_saved_release_has_no_sequence() {
        let (_root, install) = setup();
        fs::write(install.dir().join(RELEASE_FILE), b"nope").unwrap();
        assert_eq!(install.saved_sequence(), None);
    }

    #[test]
    fn launcher_path_needs_the_file() {
        let (_root, install) = setup();
        let mut record = InstallRecord::new();
        assert_eq!(install.launcher_path(&record), None);
        record.launcher_file = Some("game".to_owned());
        assert_eq!(install.launcher_path(&record), None);
        fs::write(install.dir().join("game"), b"x").unwrap();
        assert_eq!(
            install.launcher_path(&record),
            Some(install.dir().join("game"))
        );
        record.launcher_file = Some("../game".to_owned());
        assert_eq!(install.launcher_path(&record), None);
    }

    #[test]
    fn part_path_appends_the_suffix() {
        let (_root, install) = setup();
        let a = artifact("game", b"x");
        assert_eq!(
            install.part_path(&a).unwrap(),
            install.dir().join("game.part")
        );
    }

    #[test]
    fn file_names_must_be_one_normal_component() {
        let (_root, install) = setup();
        for bad in [
            "",
            ".",
            "..",
            "../x",
            "a/b",
            "/abs",
            "dir/",
            "install.json",
            "prestarter.new",
            "launcher.lock",
            "game.old",
            "game.part",
        ] {
            let a = artifact(bad, b"x");
            assert!(
                matches!(install.part_path(&a), Err(InstallError::InvalidFileName(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn commit_installs_a_new_launcher() {
        let (_root, install) = setup();
        let bytes = b"launcher v1";
        let a = artifact("game", bytes);
        put_part(&install, &a, bytes);
        let mut record = InstallRecord::new();
        let path = install.commit_launcher(&mut record, &a).unwrap();
        assert_eq!(path, install.dir().join("game"));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!install.part_path(&a).unwrap().exists());
        assert_eq!(record.launcher_file.as_deref(), Some("game"));
        assert_eq!(install.read_record().unwrap(), record);
        assert!(is_current(&path, &a));
    }

    #[test]
    fn commit_replaces_the_same_name() {
        let (_root, install) = setup();
        let mut record = InstallRecord::new();
        let old = artifact("game", b"old");
        put_part(&install, &old, b"old");
        install.commit_launcher(&mut record, &old).unwrap();

        let new = artifact("game", b"new build");
        put_part(&install, &new, b"new build");
        let path = install.commit_launcher(&mut record, &new).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"new build");
        assert_eq!(record.launcher_file.as_deref(), Some("game"));
    }

    #[test]
    fn commit_deletes_an_old_file_with_another_name() {
        let (_root, install) = setup();
        let mut record = InstallRecord::new();
        let old = artifact("game-1", b"old");
        put_part(&install, &old, b"old");
        install.commit_launcher(&mut record, &old).unwrap();

        let new = artifact("game-2", b"new");
        put_part(&install, &new, b"new");
        install.commit_launcher(&mut record, &new).unwrap();
        assert!(!install.dir().join("game-1").exists());
        assert!(install.dir().join("game-2").exists());
        assert_eq!(
            install.read_record().unwrap().launcher_file.as_deref(),
            Some("game-2")
        );
    }

    #[test]
    fn commit_never_deletes_outside_the_install_dir() {
        let (root, install) = setup();
        let outside = root.path().join("keep");
        fs::write(&outside, b"keep").unwrap();
        let mut record = InstallRecord::new();
        record.launcher_file = Some("../keep".to_owned());
        let a = artifact("game", b"new");
        put_part(&install, &a, b"new");
        install.commit_launcher(&mut record, &a).unwrap();
        assert_eq!(fs::read(outside).unwrap(), b"keep");
    }

    #[test]
    fn commit_refuses_a_corrupt_part() {
        let (_root, install) = setup();
        let mut record = InstallRecord::new();
        let old = artifact("game", b"old");
        put_part(&install, &old, b"old");
        install.commit_launcher(&mut record, &old).unwrap();
        let before = record.clone();

        let new = artifact("game", b"expected");
        // Same size, other content.
        put_part(&install, &new, b"tampered");
        let err = install.commit_launcher(&mut record, &new).unwrap_err();
        assert!(matches!(err, InstallError::Mismatch { .. }));
        assert_eq!(fs::read(install.dir().join("game")).unwrap(), b"old");
        assert_eq!(record, before);
        assert_eq!(install.read_record().unwrap(), before);

        // Wrong size.
        put_part(&install, &new, b"short");
        assert!(install.commit_launcher(&mut record, &new).is_err());
        // No part at all.
        fs::remove_file(install.part_path(&new).unwrap()).unwrap();
        assert!(install.commit_launcher(&mut record, &new).is_err());
        assert_eq!(fs::read(install.dir().join("game")).unwrap(), b"old");
    }

    #[cfg(unix)]
    #[test]
    fn commit_makes_the_launcher_executable() {
        use std::os::unix::fs::PermissionsExt;
        let (_root, install) = setup();
        let a = artifact("game", b"bin");
        put_part(&install, &a, b"bin");
        fs::set_permissions(
            install.part_path(&a).unwrap(),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let path = install
            .commit_launcher(&mut InstallRecord::new(), &a)
            .unwrap();
        let mode = fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn is_current_checks_size_and_hash() {
        let (_root, install) = setup();
        let path = install.dir().join("f");
        let a = artifact("f", b"abc");
        assert!(!is_current(&path, &a));
        fs::write(&path, b"abc").unwrap();
        assert!(is_current(&path, &a));
        fs::write(&path, b"abd").unwrap();
        assert!(!is_current(&path, &a));
        fs::write(&path, b"abcd").unwrap();
        assert!(!is_current(&path, &a));
    }

    #[test]
    fn staged_is_checks_the_staged_file() {
        let (_root, install) = setup();
        let a = artifact("prestarter", b"new prestarter");
        assert!(!install.staged_is(&a));
        fs::write(install.staged_path(), b"new prestarter").unwrap();
        assert!(install.staged_is(&a));
        fs::write(install.staged_path(), b"other").unwrap();
        assert!(!install.staged_is(&a));
    }

    #[test]
    fn clean_leftovers_deletes_only_leftovers() {
        let (_root, install) = setup();
        let dir = install.dir();
        for name in [
            "game.part",
            "game.1700000000000.old",
            "install.json",
            "game",
            "prestarter.new",
            "release.json",
            "oldie",
        ] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        install.clean_leftovers();
        let mut left: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "game",
                "install.json",
                "oldie",
                "prestarter.new",
                "release.json"
            ]
        );
    }

    #[test]
    fn clean_leftovers_ignores_a_missing_dir() {
        let root = tempfile::tempdir().unwrap();
        Install::new(root.path()).clean_leftovers();
    }

    #[test]
    fn move_aside_renames_to_a_dated_old_file() {
        let (_root, install) = setup();
        let path = install.dir().join("game");
        fs::write(&path, b"x").unwrap();
        move_aside(&path).unwrap();
        assert!(!path.exists());
        let names: Vec<_> = fs::read_dir(install.dir())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(
            names[0].starts_with("game.") && names[0].ends_with(".old"),
            "{names:?}"
        );
        install.clean_leftovers();
        assert_eq!(fs::read_dir(install.dir()).unwrap().count(), 0);
    }

    #[test]
    fn own_location_prefers_an_existing_absolute_appimage() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("pre.AppImage");
        fs::write(&image, b"x").unwrap();
        let exe = PathBuf::from("/usr/bin/prestarter");
        let got = own_location_from(Some(image.clone()), Some(exe.clone())).unwrap();
        assert_eq!(got.kind, ArtifactKind::PrestarterAppimage);
        assert_eq!(got.path, image.to_str().unwrap());
    }

    #[test]
    fn own_location_falls_back_to_the_executable() {
        let exe = PathBuf::from("/usr/bin/prestarter");
        let dir = tempfile::tempdir().unwrap();
        for appimage in [
            None,
            Some(PathBuf::from("relative.AppImage")),
            Some(dir.path().join("missing.AppImage")),
        ] {
            let got = own_location_from(appimage, Some(exe.clone())).unwrap();
            assert_eq!(got.kind, ArtifactKind::Prestarter);
            assert_eq!(got.path, "/usr/bin/prestarter");
        }
        assert_eq!(own_location_from(None, None), None);
    }

    #[cfg(unix)]
    #[test]
    fn own_location_rejects_a_non_utf8_path() {
        use std::os::unix::ffi::OsStrExt;
        let bad = PathBuf::from(std::ffi::OsStr::from_bytes(b"/opt/pre\xff"));
        assert_eq!(own_location_from(None, Some(bad)), None);
    }

    #[test]
    fn own_location_of_this_process_is_absolute() {
        if let Some(location) = own_location() {
            assert!(Path::new(&location.path).is_absolute());
        }
    }
}
