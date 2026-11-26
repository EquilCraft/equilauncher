//! The launcher the prestarter installs and the `prestarter.new` it stages
//! carry no Mark-of-the-Web (Windows) and no quarantine attribute (macOS):
//! SmartScreen and Gatekeeper must not treat a prestarter download as a
//! browser download. Off those two systems the check is trivially clean.

use std::fs;
use std::path::Path;

use equil_format::install::{InstallRecord, STAGED_PRESTARTER};
use equil_format::platform::{Arch, Os, Platform};
use equil_format::release::ArtifactKind;

use crate::fetch::Fetcher;
use crate::install::Install;
use crate::test_support::{self as ts, TestServer};

/// The download marks `path` carries: `"Zone.Identifier"` on Windows when the
/// stream exists, `"com.apple.quarantine"` on macOS when the attribute is set.
fn download_marks(path: &Path) -> Vec<String> {
    let mut marks = Vec::new();
    // Plain `cfg!`: both probes compile on every OS and only one runs.
    if cfg!(windows) {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        if fs::File::open(&stream).is_ok() {
            marks.push("Zone.Identifier".to_owned());
        }
    }
    if cfg!(target_os = "macos") {
        let status = std::process::Command::new("xattr")
            .arg("-p")
            .arg("com.apple.quarantine")
            .arg(path)
            .output()
            .unwrap()
            .status;
        if status.success() {
            marks.push("com.apple.quarantine".to_owned());
        }
    }
    marks
}

#[tokio::test]
async fn the_installed_launcher_and_the_staged_prestarter_carry_no_download_marks() {
    let platform = Platform::new(Os::Linux, Arch::X86_64);
    let launcher_bytes = b"launcher build";
    let prestarter_bytes = b"prestarter build";
    let launcher = ts::artifact(ArtifactKind::Launcher, platform, "launcher", launcher_bytes);
    let prestarter = ts::artifact(
        ArtifactKind::Prestarter,
        platform,
        "prestarter",
        prestarter_bytes,
    );
    let server = TestServer::start().await;
    ts::put_object(&server, launcher_bytes);
    ts::put_object(&server, prestarter_bytes);
    let fetcher = Fetcher::new(vec![server.url()]);

    let root = tempfile::tempdir().unwrap();
    let install = Install::new(root.path());
    fs::create_dir_all(install.dir()).unwrap();

    // The launcher: downloaded to its `.part`, then put in place.
    let part = install.part_path(&launcher).unwrap();
    fetcher
        .download(&launcher.hash, launcher.size, &part, &mut |_| {})
        .await
        .unwrap();
    assert_eq!(
        download_marks(&part),
        Vec::<String>::new(),
        "launcher .part"
    );
    let mut record = InstallRecord::new();
    let installed = install.commit_launcher(&mut record, &launcher).unwrap();
    assert!(installed.is_file());
    assert_eq!(download_marks(&installed), Vec::<String>::new(), "launcher");

    // The prestarter: staged the way the flow does, `.part` then rename.
    let staged = install.staged_path();
    let staged_part = install.dir().join(format!("{STAGED_PRESTARTER}.part"));
    fetcher
        .download(&prestarter.hash, prestarter.size, &staged_part, &mut |_| {})
        .await
        .unwrap();
    fs::rename(&staged_part, &staged).unwrap();
    assert!(install.staged_is(&prestarter));
    assert_eq!(download_marks(&staged), Vec::<String>::new(), "staged");
}
