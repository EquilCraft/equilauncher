// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::Duration;

use equil_core::prestarter::{
    PrestarterError, PrestarterUpdate, follow, start_prestarter, update_prestarter,
};
use equil_format::hash::hash_bytes;
use equil_format::install::{
    InstallRecord, PRESTARTER_LOCK, PrestarterLocation, RECORD_FILE, RELEASE_FILE,
    RELEASE_REF_FILE, STAGED_PRESTARTER,
};
use equil_format::platform::{Arch, Os, Platform};
use equil_format::release::{Artifact, ArtifactKind, ReleaseManifest};
use equil_format::sign::{PublicKey, SecretKey};
use equil_format::signed_ref::SignedRef;
use tempfile::TempDir;
use tokio::time::timeout;

const OLD: &[u8] = b"old prestarter";
const NEW: &[u8] = b"new prestarter";

const PLATFORM: Platform = Platform::new(Os::Linux, Arch::X86_64);

struct Setup {
    _tmp: TempDir,
    install: PathBuf,
    target: PathBuf,
    key: SecretKey,
}

impl Setup {
    fn trusted(&self) -> Vec<PublicKey> {
        vec![self.key.public_key()]
    }

    fn staged(&self) -> PathBuf {
        self.install.join(STAGED_PRESTARTER)
    }
}

fn artifact(kind: ArtifactKind, platform: Platform, bytes: &[u8]) -> Artifact {
    Artifact {
        kind,
        os: platform.os,
        arch: platform.arch,
        file_name: format!("{kind}"),
        hash: hash_bytes(bytes),
        size: bytes.len() as u64,
    }
}

fn save_release(install: &Path, key: &SecretKey, artifacts: Vec<Artifact>) {
    let manifest = ReleaseManifest::new(3, 1, artifacts).to_json();
    let signed = SignedRef::create(&manifest, key);
    fs::write(install.join(RELEASE_FILE), &manifest).unwrap();
    fs::write(install.join(RELEASE_REF_FILE), signed.to_json()).unwrap();
}

/// An install dir with the prestarter `OLD` in place, `NEW` staged and a
/// release that names `NEW` as the prestarter for `platform`.
fn setup(platform: Platform) -> Setup {
    let tmp = TempDir::new().unwrap();
    let install = tmp.path().join("launcher");
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&install).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let target = bin.join("prestarter");
    fs::write(&target, OLD).unwrap();
    fs::write(install.join(STAGED_PRESTARTER), NEW).unwrap();

    let key = SecretKey::generate().unwrap();
    save_release(
        &install,
        &key,
        vec![artifact(ArtifactKind::Prestarter, platform, NEW)],
    );
    let mut record = InstallRecord::new();
    record.prestarter = Some(PrestarterLocation {
        path: target.to_str().unwrap().to_owned(),
        kind: ArtifactKind::Prestarter,
    });
    fs::write(install.join(RECORD_FILE), record.to_json()).unwrap();
    Setup {
        _tmp: tmp,
        install,
        target,
        key,
    }
}

#[test]
fn a_verified_staged_file_replaces_the_prestarter() {
    let s = setup(PLATFORM);
    let outcome = update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap();
    assert_eq!(outcome, PrestarterUpdate::Replaced);
    assert_eq!(fs::read(&s.target).unwrap(), NEW);
    assert!(!s.staged().exists());
    // No temporary copy is left next to the target.
    let names: Vec<_> = fs::read_dir(s.target.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["prestarter"]);
}

#[cfg(unix)]
#[test]
fn the_replacement_keeps_the_permissions_of_the_target() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup(PLATFORM);
    fs::set_permissions(&s.target, fs::Permissions::from_mode(0o750)).unwrap();
    fs::set_permissions(s.staged(), fs::Permissions::from_mode(0o600)).unwrap();
    update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap();
    let mode = fs::metadata(&s.target).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o750);
}

#[test]
fn without_a_staged_file_it_is_up_to_date() {
    let s = setup(PLATFORM);
    fs::remove_file(s.staged()).unwrap();
    let outcome = update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap();
    assert_eq!(outcome, PrestarterUpdate::UpToDate);
    assert_eq!(fs::read(&s.target).unwrap(), OLD);
}

#[test]
fn a_missing_prestarter_file_is_not_created() {
    let s = setup(PLATFORM);
    fs::remove_file(&s.target).unwrap();
    let outcome = update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap();
    assert_eq!(outcome, PrestarterUpdate::UpToDate);
    assert!(!s.target.exists());
}

#[test]
fn without_a_recorded_prestarter_nothing_is_replaced() {
    let s = setup(PLATFORM);
    fs::write(s.install.join(RECORD_FILE), InstallRecord::new().to_json()).unwrap();
    let outcome = update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap();
    assert_eq!(outcome, PrestarterUpdate::UpToDate);
    assert_eq!(fs::read(&s.target).unwrap(), OLD);
}

#[test]
fn the_same_hash_deletes_the_staged_file() {
    let s = setup(PLATFORM);
    fs::write(&s.target, NEW).unwrap();
    let outcome = update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap();
    assert_eq!(outcome, PrestarterUpdate::UpToDate);
    assert!(!s.staged().exists());
    assert_eq!(fs::read(&s.target).unwrap(), NEW);
}

#[test]
fn a_staged_file_that_differs_from_the_release_is_deleted_with_an_error() {
    let s = setup(PLATFORM);
    fs::write(s.staged(), b"tampered").unwrap();
    let error = update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap_err();
    assert!(matches!(error, PrestarterError::Mismatch), "{error}");
    assert!(!s.staged().exists());
    assert_eq!(fs::read(&s.target).unwrap(), OLD);
}

#[test]
fn a_saved_release_signed_by_another_key_is_refused() {
    let s = setup(PLATFORM);
    let other = SecretKey::generate().unwrap().public_key();
    let error = update_prestarter(&s.install, &[other], PLATFORM).unwrap_err();
    assert!(matches!(error, PrestarterError::Release(_)), "{error}");
    assert!(!s.staged().exists());
    assert_eq!(fs::read(&s.target).unwrap(), OLD);
}

#[test]
fn a_release_without_the_recorded_kind_for_the_platform_is_refused() {
    let s = setup(PLATFORM);
    // The release only has the AppImage and another platform's prestarter.
    save_release(
        &s.install,
        &s.key,
        vec![
            artifact(ArtifactKind::PrestarterAppimage, PLATFORM, NEW),
            artifact(
                ArtifactKind::Prestarter,
                Platform::new(Os::Windows, Arch::X86_64),
                NEW,
            ),
        ],
    );
    let error = update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap_err();
    assert!(
        matches!(error, PrestarterError::NoArtifact { .. }),
        "{error}"
    );
    assert!(!s.staged().exists());
}

#[test]
fn without_a_saved_release_the_staged_file_is_deleted_with_an_error() {
    let s = setup(PLATFORM);
    fs::remove_file(s.install.join(RELEASE_FILE)).unwrap();
    let error = update_prestarter(&s.install, &s.trusted(), PLATFORM).unwrap_err();
    assert!(matches!(error, PrestarterError::Io { .. }), "{error}");
    assert!(!s.staged().exists());
    assert_eq!(fs::read(&s.target).unwrap(), OLD);
}

#[cfg(unix)]
#[test]
fn a_read_only_directory_keeps_the_staged_file() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup(PLATFORM);
    let dir = s.target.parent().unwrap().to_owned();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    // Root ignores directory permissions: nothing to test then.
    let probe = dir.join("probe");
    if fs::write(&probe, b"").is_ok() {
        fs::remove_file(&probe).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }

    let outcome = update_prestarter(&s.install, &s.trusted(), PLATFORM);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(outcome.unwrap(), PrestarterUpdate::NotWritable);
    assert!(s.staged().exists());
    assert_eq!(fs::read(&s.target).unwrap(), OLD);
}

#[tokio::test]
async fn exited_is_set_only_after_the_prestarter_lock_is_freed() {
    let s = setup(Platform::current().unwrap());
    let lock = File::create(s.install.join(PRESTARTER_LOCK)).unwrap();
    lock.lock().unwrap();

    let mut watch = follow(s.install.clone(), s.trusted());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!*watch.exited.borrow());
    assert_eq!(*watch.update.borrow(), None);
    assert_eq!(fs::read(&s.target).unwrap(), OLD);

    drop(lock);
    timeout(Duration::from_secs(5), watch.exited.wait_for(|v| *v))
        .await
        .unwrap()
        .unwrap();
    let update = timeout(
        Duration::from_secs(5),
        watch.update.wait_for(Option::is_some),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(*update, Some(PrestarterUpdate::Replaced));
    drop(update);
    assert_eq!(fs::read(&s.target).unwrap(), NEW);

    // The lock is free again once the outcome is out.
    let again = File::open(s.install.join(PRESTARTER_LOCK)).unwrap();
    again.try_lock().unwrap();
}

#[tokio::test]
async fn follow_creates_the_lock_and_reports_up_to_date_without_a_stage() {
    let tmp = TempDir::new().unwrap();
    let install = tmp.path().join("fresh").join("launcher");
    let mut watch = follow(install.clone(), Vec::new());
    timeout(Duration::from_secs(5), watch.exited.wait_for(|v| *v))
        .await
        .unwrap()
        .unwrap();
    let update = timeout(
        Duration::from_secs(5),
        watch.update.wait_for(Option::is_some),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(*update, Some(PrestarterUpdate::UpToDate));
    assert!(install.join(PRESTARTER_LOCK).exists());
}

#[tokio::test]
async fn a_failed_update_ends_the_watch_without_an_outcome() {
    let s = setup(Platform::current().unwrap());
    fs::write(s.staged(), b"tampered").unwrap();
    let mut watch = follow(s.install.clone(), s.trusted());
    timeout(Duration::from_secs(5), watch.exited.wait_for(|v| *v))
        .await
        .unwrap()
        .unwrap();
    // The sender goes away without a value.
    let ended = timeout(Duration::from_secs(5), watch.update.changed())
        .await
        .unwrap();
    assert!(ended.is_err());
    assert_eq!(*watch.update.borrow(), None);
}

#[cfg(unix)]
#[test]
fn start_prestarter_runs_the_recorded_file_with_the_debug_flag() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup(PLATFORM);
    let out = s.install.join("args.txt");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$#\" \"$@\" > '{}.tmp'\nmv '{0}.tmp' '{0}'\n",
        out.display()
    );
    fs::write(&s.target, script).unwrap();
    fs::set_permissions(&s.target, fs::Permissions::from_mode(0o755)).unwrap();

    let wait_for_args = || {
        for _ in 0..200 {
            if let Ok(text) = fs::read_to_string(&out) {
                return text;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("the stub prestarter did not run");
    };

    start_prestarter(&s.install, true).unwrap();
    assert_eq!(wait_for_args(), "1\n--debug\n");
    fs::remove_file(&out).unwrap();

    start_prestarter(&s.install, false).unwrap();
    assert_eq!(wait_for_args(), "0\n");
}

#[test]
fn start_prestarter_needs_a_recorded_prestarter() {
    let s = setup(PLATFORM);
    fs::write(s.install.join(RECORD_FILE), InstallRecord::new().to_json()).unwrap();
    let error = start_prestarter(&s.install, false).unwrap_err();
    assert!(matches!(error, PrestarterError::NotRecorded), "{error}");

    fs::remove_file(s.install.join(RECORD_FILE)).unwrap();
    assert!(start_prestarter(&s.install, false).is_err());
}

#[test]
fn follow_deletes_the_files_moved_aside_next_to_the_prestarter() {
    let s = setup(Platform::current().unwrap());
    let bin = s.target.parent().unwrap();
    for name in ["prestarter.1700000000000.old", "prestarter.5.old"] {
        fs::write(bin.join(name), b"old").unwrap();
    }
    // Not leftovers of the prestarter: other names, other directories.
    for name in [
        "prestarter.old",
        "prestarter.x.old",
        "other.5.old",
        "prestarter.5",
    ] {
        fs::write(bin.join(name), b"keep").unwrap();
    }
    fs::write(s.install.join("prestarter.5.old"), b"keep").unwrap();

    let mut watch = follow(s.install.clone(), s.trusted());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async {
        timeout(
            Duration::from_secs(5),
            watch.update.wait_for(|outcome| outcome.is_some()),
        )
        .await
        .unwrap()
        .unwrap();
    });

    let mut names: Vec<_> = fs::read_dir(bin)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "other.5.old",
            "prestarter",
            "prestarter.5",
            "prestarter.old",
            "prestarter.x.old"
        ]
    );
    assert!(s.install.join("prestarter.5.old").exists());
}
