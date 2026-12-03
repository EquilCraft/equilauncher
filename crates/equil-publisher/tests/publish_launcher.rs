//! Publishing a launcher release into a local storage directory.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use equil_format::hash::hash_bytes;
use equil_format::platform::{Arch, Os, Platform};
use equil_format::release::{ArtifactKind, ReleaseManifest};
use equil_format::signed_ref::SignedRef;
use equil_format::storage::{RELEASE_REF_KEY, object_key};
use equil_publisher::publish::{
    ArtifactSpec, PublishError, ReleaseOptions, ReleaseReport, publish_release,
};
use support::key;
use tempfile::TempDir;

const LINUX_X64: Platform = Platform::new(Os::Linux, Arch::X86_64);
const WINDOWS_ARM: Platform = Platform::new(Os::Windows, Arch::Arm64);

struct Release {
    dir: TempDir,
    storage: PathBuf,
}

impl Release {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let storage = dir.path().join("storage");
        fs::create_dir_all(&storage).unwrap();
        let release = Self { dir, storage };
        release.write("launcher", b"launcher bytes");
        release.write("prestarter.exe", b"prestarter bytes");
        release
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn spec(&self, kind: ArtifactKind, platform: Platform, name: &str) -> ArtifactSpec {
        ArtifactSpec {
            kind,
            platform,
            path: self.path(name),
        }
    }

    fn options(&self, build: i64) -> ReleaseOptions {
        ReleaseOptions {
            build,
            artifacts: vec![
                self.spec(ArtifactKind::Prestarter, WINDOWS_ARM, "prestarter.exe"),
                self.spec(ArtifactKind::Launcher, LINUX_X64, "launcher"),
            ],
            signing_key: key(),
        }
    }

    async fn publish(&self, options: &ReleaseOptions) -> Result<ReleaseReport, PublishError> {
        let store: std::sync::Arc<dyn object_store::ObjectStore> = std::sync::Arc::new(
            object_store::local::LocalFileSystem::new_with_prefix(&self.storage).unwrap(),
        );
        publish_release(store, options).await
    }

    fn ref_path(&self) -> PathBuf {
        self.storage.join(RELEASE_REF_KEY)
    }

    /// The ref and the manifest it points to, opened with the signing key.
    fn open(&self) -> (SignedRef, ReleaseManifest) {
        let signed = SignedRef::from_json(&fs::read(self.ref_path()).unwrap()).unwrap();
        let bytes = fs::read(self.storage.join(object_key(&signed.hash))).unwrap();
        let manifest = ReleaseManifest::open(&signed, &bytes, &[key().public_key()]).unwrap();
        (signed, manifest)
    }

    fn object_count(&self) -> usize {
        fn count(dir: &Path) -> usize {
            fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .map(|p| if p.is_dir() { count(&p) } else { 1 })
                .sum()
        }
        count(&self.storage.join("objects"))
    }
}

#[tokio::test]
async fn the_first_release_has_sequence_one_and_sorted_artifacts() {
    let rel = Release::new();
    let report = rel.publish(&rel.options(42)).await.unwrap();
    assert_eq!(
        report,
        ReleaseReport {
            build: 42,
            sequence: 1,
            changed: true,
            // Two artifacts, the manifest and the ref.
            uploaded: 4,
            skipped: 0,
        }
    );

    let (_, manifest) = rel.open();
    assert_eq!(manifest.build, 42);
    assert_eq!(manifest.sequence, 1);
    let kinds: Vec<_> = manifest.artifacts.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [ArtifactKind::Launcher, ArtifactKind::Prestarter]);
    let launcher = manifest
        .artifact(ArtifactKind::Launcher, LINUX_X64)
        .unwrap();
    assert_eq!(launcher.file_name, "launcher");
    assert_eq!(launcher.hash, hash_bytes(b"launcher bytes"));
    assert_eq!(launcher.size, 14);
    let stored = fs::read(rel.storage.join(object_key(&launcher.hash))).unwrap();
    assert_eq!(stored, b"launcher bytes");
    let prestarter = manifest
        .artifact(ArtifactKind::Prestarter, WINDOWS_ARM)
        .unwrap();
    assert_eq!(prestarter.file_name, "prestarter.exe");
}

#[tokio::test]
async fn a_rerun_is_unchanged() {
    let rel = Release::new();
    rel.publish(&rel.options(7)).await.unwrap();
    let ref_before = fs::read(rel.ref_path()).unwrap();

    let report = rel.publish(&rel.options(7)).await.unwrap();
    assert_eq!(
        report,
        ReleaseReport {
            build: 7,
            sequence: 1,
            changed: false,
            uploaded: 0,
            skipped: 4,
        }
    );
    assert_eq!(fs::read(rel.ref_path()).unwrap(), ref_before);
}

#[tokio::test]
async fn a_changed_artifact_bumps_the_sequence_and_uploads_only_the_new_object() {
    let rel = Release::new();
    rel.publish(&rel.options(7)).await.unwrap();
    let objects = rel.object_count();

    rel.write("launcher", b"launcher bytes, newer");
    let report = rel.publish(&rel.options(7)).await.unwrap();
    assert_eq!(report.sequence, 2);
    assert!(report.changed);
    // The new launcher object, the new manifest and the ref; the prestarter
    // object is already there.
    assert_eq!(report.uploaded, 3);
    assert_eq!(report.skipped, 1);
    assert_eq!(rel.object_count(), objects + 2);
    let (_, manifest) = rel.open();
    assert_eq!(manifest.sequence, 2);
}

#[tokio::test]
async fn a_changed_build_bumps_the_sequence_and_any_number_is_accepted() {
    let rel = Release::new();
    rel.publish(&rel.options(7)).await.unwrap();
    let report = rel.publish(&rel.options(-3)).await.unwrap();
    assert_eq!(report.sequence, 2);
    assert_eq!(rel.open().1.build, -3);
}

#[tokio::test]
async fn an_empty_artifact_list_is_an_error() {
    let rel = Release::new();
    let mut options = rel.options(1);
    options.artifacts.clear();
    let err = rel.publish(&options).await.unwrap_err();
    assert!(matches!(err, PublishError::NoArtifacts), "{err}");
    assert!(!rel.ref_path().exists());
}

#[tokio::test]
async fn a_duplicate_kind_and_platform_is_an_error() {
    let rel = Release::new();
    rel.write("other", b"other");
    let mut options = rel.options(1);
    options
        .artifacts
        .push(rel.spec(ArtifactKind::Launcher, LINUX_X64, "other"));
    let err = rel.publish(&options).await.unwrap_err();
    assert!(
        matches!(err, PublishError::DuplicateArtifact { .. }),
        "{err}"
    );
    assert!(!rel.ref_path().exists());
}

#[tokio::test]
async fn a_path_that_is_not_a_file_is_an_error() {
    let rel = Release::new();
    fs::create_dir(rel.path("dir")).unwrap();
    for name in ["dir", "missing"] {
        let mut options = rel.options(1);
        options.artifacts[0] = rel.spec(ArtifactKind::Prestarter, WINDOWS_ARM, name);
        assert!(rel.publish(&options).await.is_err(), "{name}");
    }
    assert!(!rel.ref_path().exists());
}

// APFS, the file system of macOS, refuses names that are not UTF-8 (EILSEQ),
// so such a file cannot be made there.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[tokio::test]
async fn a_non_utf8_file_name_is_an_error() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let rel = Release::new();
    let path = rel.dir.path().join(OsStr::from_bytes(b"bad\xff"));
    fs::write(&path, b"x").unwrap();
    let mut options = rel.options(1);
    options.artifacts[0].path = path;
    let err = rel.publish(&options).await.unwrap_err();
    assert!(matches!(err, PublishError::BadPath { .. }), "{err}");
}

#[tokio::test]
async fn an_unreadable_previous_ref_is_never_guessed_around() {
    let rel = Release::new();
    fs::create_dir_all(rel.ref_path().parent().unwrap()).unwrap();
    fs::write(rel.ref_path(), b"not a ref").unwrap();
    let err = rel.publish(&rel.options(1)).await.unwrap_err();
    assert!(matches!(err, PublishError::PreviousRelease(_)), "{err}");
    assert_eq!(fs::read(rel.ref_path()).unwrap(), b"not a ref");

    // A valid ref whose manifest object is gone is unreadable too.
    let rel = Release::new();
    rel.publish(&rel.options(1)).await.unwrap();
    let (signed, _) = rel.open();
    fs::remove_file(rel.storage.join(object_key(&signed.hash))).unwrap();
    assert!(rel.publish(&rel.options(1)).await.is_err());

    // A manifest object with other bytes fails the ref's hash check.
    let rel = Release::new();
    rel.publish(&rel.options(1)).await.unwrap();
    let (signed, _) = rel.open();
    fs::write(rel.storage.join(object_key(&signed.hash)), b"{}").unwrap();
    let err = rel.publish(&rel.options(1)).await.unwrap_err();
    assert!(matches!(err, PublishError::PreviousRelease(_)), "{err}");
}

#[test]
fn a_spec_splits_at_the_first_equals_sign() {
    let spec: ArtifactSpec = "launcher_appimage:linux:arm64=dir=x/app.AppImage"
        .parse()
        .unwrap();
    assert_eq!(spec.kind, ArtifactKind::LauncherAppimage);
    assert_eq!(spec.platform, Platform::new(Os::Linux, Arch::Arm64));
    assert_eq!(spec.path, PathBuf::from("dir=x/app.AppImage"));
}

#[test]
fn bad_specs_are_rejected() {
    for bad in [
        "",
        "launcher:linux:x86_64",
        "launcher:linux:x86_64=",
        "launcher:linux=path",
        "launcher:linux:x86_64:extra=path",
        "tool:linux:x86_64=path",
        "launcher:openbsd:x86_64=path",
        "launcher:linux:aarch64=path",
        "Launcher:linux:x86_64=path",
    ] {
        assert!(bad.parse::<ArtifactSpec>().is_err(), "{bad:?}");
    }
}

#[test]
fn the_cli_publishes_and_reruns() {
    let rel = Release::new();
    let key_file = rel.write("key", format!("{}\n", key_base64()).as_bytes());
    let run = || {
        let output = Command::new(env!("CARGO_BIN_EXE_equil-publisher"))
            .arg("publish-launcher")
            .arg("--storage")
            .arg(&rel.storage)
            .arg("--key-file")
            .arg(&key_file)
            .args(["--build", "-5"])
            .arg("--artifact")
            .arg(format!(
                "launcher:linux:x86_64={}",
                rel.path("launcher").display()
            ))
            .arg("--artifact")
            .arg(format!(
                "prestarter:windows:arm64={}",
                rel.path("prestarter.exe").display()
            ))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(
        run(),
        "release: build -5, sequence 1 (published)\nuploaded 4, skipped 0\n"
    );
    assert_eq!(
        run(),
        "release: build -5, sequence 1 (unchanged)\nuploaded 0, skipped 4\n"
    );
    assert_eq!(rel.open().1.build, -5);
}

fn key_base64() -> &'static str {
    "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc="
}
