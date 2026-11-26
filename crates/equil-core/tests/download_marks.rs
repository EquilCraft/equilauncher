//! Files the launcher syncs carry no Mark-of-the-Web (Windows) and no
//! quarantine attribute (macOS): a launcher-run download is not a browser
//! download, so SmartScreen and Gatekeeper must not see it as one. Off those
//! two systems the check is trivially clean.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::path::Path;
use std::time::Duration;

use equil_core::data_dir::Layout;
use equil_core::download::{Downloader, Progress};
use equil_core::sync::{ModSelection, SyncRequest, VerifyMode, fetch_manifest, sync_profile};
use equil_format::paths::ProfileId;
use equil_format::platform::Platform;
use support::{publish_fixture, runtime_dir, signing_key, start_backend, stub_repo};
use tokio::sync::watch;

/// The download marks `path` carries: `"Zone.Identifier"` on Windows when the
/// stream exists, `"com.apple.quarantine"` on macOS when the attribute is set.
fn download_marks(path: &Path) -> Vec<String> {
    let mut marks = Vec::new();
    // Plain `cfg!`: both probes compile on every OS and only one runs.
    if cfg!(windows) {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        if std::fs::File::open(&stream).is_ok() {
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
async fn synced_client_and_java_files_carry_no_download_marks() {
    let repo = stub_repo(support::PROFILE);
    let (storage, _) = publish_fixture(&repo).await;
    let (server, _) = start_backend(&storage, |_| {}).await;
    let data = tempfile::tempdir().unwrap();
    let layout = Layout::new(data.path());
    let storage_url = server.base_url.join("storage/").unwrap();
    let manifest_url = storage_url.join("profiles/main/current.json").unwrap();
    let dl = Downloader::new(vec![storage_url], 4)
        .unwrap()
        .with_backoff(Duration::from_millis(1));
    let id: ProfileId = "main".parse().unwrap();
    let (manifest, _) = fetch_manifest(
        &dl,
        &manifest_url,
        &id,
        &[signing_key().public_key()],
        &layout,
    )
    .await
    .unwrap();

    let selection = ModSelection::defaults(&manifest);
    let request = SyncRequest {
        manifest: &manifest,
        platform: Platform::current().unwrap(),
        selection: &selection,
        mode: VerifyMode::Full,
        keep: &[],
    };
    let (tx, _rx) = watch::channel(Progress::default());
    let _outcome = sync_profile(&dl, &layout, &request, &tx).await.unwrap();

    let client_file = layout.clients(&id).join("libraries/lib.jar");
    let java = layout.java_root().join(runtime_dir()).join("bin/java");
    for path in [client_file, java] {
        assert!(path.is_file(), "{} was not synced", path.display());
        assert_eq!(
            download_marks(&path),
            Vec::<String>::new(),
            "{}",
            path.display()
        );
    }
}
