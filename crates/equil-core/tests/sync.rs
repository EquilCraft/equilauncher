// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use equil_core::cancel::CancelToken;
use equil_core::data_dir::Layout;
use equil_core::download::{Downloader, Progress};
use equil_core::locks::{lock_named, lock_runtime_shared, try_lock_runtime};
use equil_core::sync::{
    ModSelection, SyncError, SyncOutcome, SyncReport, SyncRequest, VerifyMode, fetch_manifest,
    last_contacts, sync_profile,
};
use equil_format::contacts::Contacts;
use equil_format::manifest::{FileRoot, Manifest};
use equil_format::paths::{ProfileId, RelPath};
use equil_format::platform::{Arch, Os, Platform};
use equil_format::sign::SecretKey;
use equil_publisher::publish::{PublishOptions, publish};
use equil_publisher::serve::RunningServer;
use equil_publisher::storage::open_store;
use support::{FixtureRepo, publish_fixture, signing_key, start_backend};
use tempfile::TempDir;
use tokio::sync::watch;
use url::Url;

const PROFILE: &str = r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]
strict = ["libraries", "mods", "natives"]

[java]
dir = "runtimes/java17"
executable = "bin/java"

[[mod_groups]]
id = "fun"
name = "Fun"
enabled = true
files = ["mods/fun.jar"]

[[mod_groups]]
id = "extra"
name = "Extra"
files = ["mods/extra.jar", "config/extra.cfg"]

[[platforms]]
os = "windows"
files = ["natives/win.dll"]

[[platforms]]
os = "linux"
files = ["natives/linux.so"]
"#;

const LINUX: Platform = Platform {
    os: Os::Linux,
    arch: Arch::X86_64,
};

/// Files of the fixture that a Linux sync with the default groups downloads:
/// lib.jar, options.txt, run.sh, linux.so, fun.jar and two Java files.
const DEFAULT_FILES: usize = 7;
/// Of those, the strict ones: lib.jar, linux.so, fun.jar and two Java files.
const DEFAULT_HASHED: usize = 5;

struct Env {
    repo: FixtureRepo,
    storage: TempDir,
    _server: RunningServer,
    data: TempDir,
    layout: Layout,
    dl: Downloader,
    manifest_url: Url,
    id: ProfileId,
    manifest: Manifest,
}

impl Env {
    async fn new() -> Self {
        let repo = FixtureRepo::new();
        repo.write("main/profile.toml", PROFILE.as_bytes());
        repo.write("main/client/mods/fun.jar", b"fun");
        repo.write("main/client/mods/extra.jar", b"extra");
        repo.write("main/client/config/extra.cfg", b"extra=1");
        repo.write("main/client/natives/win.dll", b"win");
        repo.write("main/client/natives/linux.so", b"linux");
        repo.write("runtimes/java17-windows-x86_64/bin/java", b"windows java");
        repo.write("other/profile.toml", PROFILE.as_bytes());
        repo.write("other/client/mods/fun.jar", b"fun");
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
        Self {
            repo,
            storage,
            _server: server,
            data,
            layout,
            dl,
            manifest_url,
            id,
            manifest,
        }
    }

    async fn sync(&self, selection: &ModSelection, mode: VerifyMode) -> SyncReport {
        self.sync_keeping(selection, mode, &[]).await
    }

    async fn sync_keeping(
        &self,
        selection: &ModSelection,
        mode: VerifyMode,
        keep: &[PathBuf],
    ) -> SyncReport {
        self.try_sync(&self.manifest, selection, mode, keep)
            .await
            .unwrap()
            .report
    }

    /// The sync of `manifest` with its error and the runtime lock.
    async fn try_sync(
        &self,
        manifest: &Manifest,
        selection: &ModSelection,
        mode: VerifyMode,
        keep: &[PathBuf],
    ) -> Result<SyncOutcome, SyncError> {
        let (tx, _rx) = watch::channel(Progress::default());
        let request = SyncRequest {
            manifest,
            platform: LINUX,
            selection,
            mode,
            keep,
        };
        sync_profile(&self.dl, &self.layout, &request, &tx).await
    }

    async fn try_full(&self) -> Result<SyncOutcome, SyncError> {
        self.try_sync(
            &self.manifest,
            &ModSelection::defaults(&self.manifest),
            VerifyMode::Full,
            &[],
        )
        .await
    }

    async fn full(&self) -> SyncReport {
        self.sync(&ModSelection::defaults(&self.manifest), VerifyMode::Full)
            .await
    }

    /// Writes `publisher.toml` with `lines` (or removes it) and republishes.
    async fn republish_with(&self, lines: &[&str]) {
        let path = self.repo.root.join("publisher.toml");
        if lines.is_empty() {
            let _ = fs::remove_file(&path);
        } else {
            let quoted: Vec<String> = lines.iter().map(|l| format!("{l:?}")).collect();
            let toml = format!("contacts = [{}]\n", quoted.join(", "));
            self.repo.write("publisher.toml", toml.as_bytes());
        }
        let store = open_store(self.storage.path().to_str().unwrap()).unwrap();
        publish(
            store,
            &PublishOptions::new(self.repo.root.clone(), signing_key()),
        )
        .await
        .unwrap();
    }

    async fn fetch(&self) -> Result<Manifest, SyncError> {
        let keys = [signing_key().public_key()];
        fetch_manifest(&self.dl, &self.manifest_url, &self.id, &keys, &self.layout)
            .await
            .map(|(manifest, _)| manifest)
    }

    fn client(&self, rel: &str) -> PathBuf {
        self.layout.clients(&self.id).join(rel)
    }

    fn java(&self, rel: &str) -> PathBuf {
        self.layout.java_root().join(rel)
    }
}

fn write(path: &PathBuf, content: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[tokio::test]
async fn first_sync_downloads_only_this_platforms_files() {
    let env = Env::new().await;
    let report = env.full().await;
    assert_eq!(
        report,
        SyncReport {
            hashed: 0,
            downloaded: DEFAULT_FILES,
            deleted: 0
        }
    );
    assert_eq!(fs::read(env.client("natives/linux.so")).unwrap(), b"linux");
    assert_eq!(fs::read(env.client("mods/fun.jar")).unwrap(), b"fun");
    assert_eq!(
        fs::read(env.client("libraries/lib.jar")).unwrap(),
        b"library"
    );
    assert_eq!(
        fs::read(env.java("runtimes/java17-linux-x86_64/bin/java")).unwrap(),
        b"#!java17"
    );
    assert!(!env.client("natives/win.dll").exists());
    assert!(!env.client("mods/extra.jar").exists());
    assert!(!env.client("config/extra.cfg").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o111;
        assert_ne!(mode(env.client("run.sh")), 0);
        assert_ne!(mode(env.java("runtimes/java17-linux-x86_64/bin/java")), 0);
        assert_eq!(mode(env.client("libraries/lib.jar")), 0);
    }
}

#[tokio::test]
async fn another_platforms_runtime_is_published_but_not_synced() {
    let env = Env::new().await;
    assert!(env.manifest.files.iter().any(|f| {
        f.root == FileRoot::Java && f.path.as_str() == "runtimes/java17-windows-x86_64/bin/java"
    }));
    let report = env.full().await;
    assert_eq!(report.downloaded, DEFAULT_FILES);
    assert!(!env.java("runtimes/java17-windows-x86_64").exists());
    assert!(env.java("runtimes/java17-linux-x86_64/bin/java").exists());
}

#[tokio::test]
async fn selected_group_is_downloaded() {
    let env = Env::new().await;
    let mut selection = ModSelection::defaults(&env.manifest);
    assert_eq!(selection.0.iter().collect::<Vec<_>>(), ["fun"]);
    selection.0.insert("extra".to_owned());
    env.sync(&selection, VerifyMode::Full).await;
    assert_eq!(fs::read(env.client("mods/extra.jar")).unwrap(), b"extra");
    assert_eq!(
        fs::read(env.client("config/extra.cfg")).unwrap(),
        b"extra=1"
    );
}

fn groups(selection: &ModSelection) -> Vec<&str> {
    selection.0.iter().map(String::as_str).collect()
}

#[tokio::test]
async fn resolve_without_choices_is_the_defaults() {
    let env = Env::new().await;
    let resolved = ModSelection::resolve(&env.manifest, &BTreeMap::new());
    assert_eq!(resolved, ModSelection::defaults(&env.manifest));
    assert_eq!(groups(&resolved), ["fun"]);
}

#[tokio::test]
async fn resolve_lets_a_choice_switch_a_default_on_group_off() {
    let env = Env::new().await;
    let choices = BTreeMap::from([("fun".to_owned(), false)]);
    assert!(groups(&ModSelection::resolve(&env.manifest, &choices)).is_empty());
}

#[tokio::test]
async fn resolve_lets_a_choice_switch_a_default_off_group_on() {
    let env = Env::new().await;
    let choices = BTreeMap::from([("extra".to_owned(), true), ("fun".to_owned(), true)]);
    assert_eq!(
        groups(&ModSelection::resolve(&env.manifest, &choices)),
        ["extra", "fun"]
    );
}

#[tokio::test]
async fn resolve_ignores_an_unknown_group() {
    let env = Env::new().await;
    let choices = BTreeMap::from([("gone".to_owned(), true), ("other".to_owned(), false)]);
    assert_eq!(
        ModSelection::resolve(&env.manifest, &choices),
        ModSelection::defaults(&env.manifest)
    );
}

#[tokio::test]
async fn second_full_sync_downloads_nothing() {
    let env = Env::new().await;
    env.full().await;
    let report = env.full().await;
    assert_eq!(
        report,
        SyncReport {
            hashed: DEFAULT_HASHED,
            downloaded: 0,
            deleted: 0
        }
    );
}

#[tokio::test]
async fn edited_strict_file_is_downloaded_again() {
    let env = Env::new().await;
    env.full().await;
    // Same size, so only the hash tells.
    fs::write(env.client("libraries/lib.jar"), b"LIBRARY").unwrap();
    fs::write(
        env.java("runtimes/java17-linux-x86_64/lib/modules"),
        b"JAVA MODULES",
    )
    .unwrap();
    let report = env.full().await;
    assert_eq!(report.downloaded, 2);
    assert_eq!(
        fs::read(env.client("libraries/lib.jar")).unwrap(),
        b"library"
    );
    assert_eq!(
        fs::read(env.java("runtimes/java17-linux-x86_64/lib/modules")).unwrap(),
        b"java modules"
    );
}

#[tokio::test]
async fn edited_once_file_is_untouched_and_deleted_one_restored() {
    let env = Env::new().await;
    env.full().await;
    fs::write(env.client("config/options.txt"), b"fov=110").unwrap();
    fs::remove_file(env.client("run.sh")).unwrap();
    let report = env.full().await;
    assert_eq!(report.downloaded, 1);
    assert_eq!(
        fs::read(env.client("config/options.txt")).unwrap(),
        b"fov=110"
    );
    assert_eq!(fs::read(env.client("run.sh")).unwrap(), b"#!/bin/sh\n");
}

#[tokio::test]
async fn extras_go_only_inside_strict_paths() {
    let env = Env::new().await;
    env.full().await;
    write(&env.client("mods/extra_mod.jar"), b"x");
    write(&env.client("libraries/deep/er/x.jar"), b"x");
    write(&env.client("saves/world/level.dat"), b"x");
    write(&env.client("config/user.cfg"), b"x");
    let part = env.client("mods/fun.jar.part");
    write(&part, b"fu");
    let report = env.full().await;
    assert_eq!(report.deleted, 2);
    assert_eq!(report.downloaded, 0);
    assert!(!env.client("mods/extra_mod.jar").exists());
    assert!(!env.client("libraries/deep/er/x.jar").exists());
    assert!(env.client("saves/world/level.dat").exists());
    assert!(env.client("config/user.cfg").exists());
    // The part of an expected file is not an extra.
    assert!(part.exists());
}

#[tokio::test]
async fn kept_files_survive_in_a_strict_dir_and_other_extras_go() {
    let env = Env::new().await;
    env.full().await;
    let kept = env.client("mods/kept.jar");
    write(&kept, b"kept");
    write(&env.client("mods/extra_mod.jar"), b"x");
    let report = env
        .sync_keeping(
            &ModSelection::defaults(&env.manifest),
            VerifyMode::Full,
            std::slice::from_ref(&kept),
        )
        .await;
    assert_eq!(report.deleted, 1);
    assert_eq!(fs::read(&kept).unwrap(), b"kept");
    assert!(!env.client("mods/extra_mod.jar").exists());
}

#[tokio::test]
async fn disabled_group_files_go_inside_strict_paths_only() {
    let env = Env::new().await;
    env.full().await;
    write(&env.client("mods/extra.jar"), b"extra");
    write(&env.client("config/extra.cfg"), b"extra=1");
    // The Windows file is not expected on Linux either.
    write(&env.client("natives/win.dll"), b"win");
    let report = env.full().await;
    assert_eq!(report.deleted, 2);
    assert!(!env.client("mods/extra.jar").exists());
    assert!(!env.client("natives/win.dll").exists());
    assert!(env.client("config/extra.cfg").exists());
}

#[tokio::test]
async fn runtime_dir_extras_go_and_other_runtimes_stay() {
    let env = Env::new().await;
    env.full().await;
    write(&env.java("runtimes/java17-linux-x86_64/bin/extra"), b"x");
    write(
        &env.java("runtimes/java17-linux-x86_64/legal/notes.txt"),
        b"x",
    );
    write(&env.java("runtimes/java21/bin/java"), b"other");
    let report = env.full().await;
    assert_eq!(report.deleted, 2);
    assert!(!env.java("runtimes/java17-linux-x86_64/bin/extra").exists());
    assert!(
        !env.java("runtimes/java17-linux-x86_64/legal/notes.txt")
            .exists()
    );
    assert_eq!(
        fs::read(env.java("runtimes/java21/bin/java")).unwrap(),
        b"other"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn symlinks_in_strict_dirs_are_removed_without_following() {
    use std::os::unix::fs::symlink;

    let env = Env::new().await;
    env.full().await;
    let outside = env.data.path().join("outside");
    write(&outside.join("keep.txt"), b"keep");
    symlink(&outside, env.client("mods/dirlink")).unwrap();
    symlink(outside.join("keep.txt"), env.client("mods/filelink")).unwrap();
    symlink("nowhere", env.client("libraries/dangling")).unwrap();
    // A link in place of an expected file is replaced by the real file.
    fs::remove_file(env.client("mods/fun.jar")).unwrap();
    symlink(outside.join("keep.txt"), env.client("mods/fun.jar")).unwrap();

    let report = env.full().await;
    assert_eq!(report.deleted, 3);
    assert_eq!(report.downloaded, 1);
    assert!(fs::symlink_metadata(env.client("mods/dirlink")).is_err());
    assert!(fs::symlink_metadata(env.client("mods/filelink")).is_err());
    assert!(fs::symlink_metadata(env.client("libraries/dangling")).is_err());
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"keep");
    let meta = fs::symlink_metadata(env.client("mods/fun.jar")).unwrap();
    assert!(meta.is_file());
    assert_eq!(fs::read(env.client("mods/fun.jar")).unwrap(), b"fun");
}

#[tokio::test]
async fn presence_only_hashes_nothing() {
    let env = Env::new().await;
    env.full().await;
    fs::write(env.client("libraries/lib.jar"), b"LIBRARY").unwrap();
    fs::remove_file(env.client("mods/fun.jar")).unwrap();
    let report = env
        .sync(
            &ModSelection::defaults(&env.manifest),
            VerifyMode::PresenceOnly,
        )
        .await;
    assert_eq!(report.hashed, 0);
    assert_eq!(report.downloaded, 1);
    // The edited file is not noticed without hashing.
    assert_eq!(
        fs::read(env.client("libraries/lib.jar")).unwrap(),
        b"LIBRARY"
    );
    assert_eq!(fs::read(env.client("mods/fun.jar")).unwrap(), b"fun");
}

#[tokio::test]
async fn sequence_is_stored_and_rollback_is_rejected() {
    let env = Env::new().await;
    let keys = [signing_key().public_key()];
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(env.layout.state(&env.id)).unwrap()).unwrap();
    assert_eq!(state["max_sequence"], 1);

    let ref_path = env.storage.path().join("profiles/main/current.json");
    let first_ref = fs::read(&ref_path).unwrap();
    env.repo.write("main/client/config/options.txt", b"fov=90");
    let store = open_store(env.storage.path().to_str().unwrap()).unwrap();
    publish(
        store,
        &PublishOptions::new(env.repo.root.clone(), signing_key()),
    )
    .await
    .unwrap();
    let (manifest, _) = fetch_manifest(&env.dl, &env.manifest_url, &env.id, &keys, &env.layout)
        .await
        .unwrap();
    assert_eq!(manifest.sequence, 2);

    fs::write(&ref_path, first_ref).unwrap();
    let err = fetch_manifest(&env.dl, &env.manifest_url, &env.id, &keys, &env.layout)
        .await
        .unwrap_err();
    assert!(
        matches!(err, SyncError::Rollback { seen: 2, got: 1 }),
        "{err:?}"
    );
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(env.layout.state(&env.id)).unwrap()).unwrap();
    assert_eq!(state["max_sequence"], 2);
}

fn lines(items: &[&str]) -> Contacts {
    Contacts(items.iter().map(|l| (*l).to_owned()).collect())
}

#[tokio::test]
async fn last_contacts_follow_the_verified_manifests() {
    let env = Env::new().await;
    let fresh = Layout::new(env.data.path().join("fresh"));
    assert_eq!(last_contacts(&fresh).unwrap(), Contacts::default());
    assert_eq!(last_contacts(&env.layout).unwrap(), Contacts::default());
    assert!(!env.layout.last_contacts().exists());

    env.republish_with(&["Discord: [join](https://example.com/d)", "mail me"])
        .await;
    env.fetch().await.unwrap();
    let first = lines(&["Discord: [join](https://example.com/d)", "mail me"]);
    assert_eq!(last_contacts(&env.layout).unwrap(), first);
    assert_eq!(
        env.layout.last_contacts(),
        env.data.path().join("contacts.json")
    );

    // A rolled-back manifest with other lines stores nothing.
    let ref_path = env.storage.path().join("profiles/main/current.json");
    let old_ref = fs::read(&ref_path).unwrap();
    env.republish_with(&["new line"]).await;
    env.fetch().await.unwrap();
    let second = lines(&["new line"]);
    assert_eq!(last_contacts(&env.layout).unwrap(), second);
    let newest_ref = fs::read(&ref_path).unwrap();
    fs::write(&ref_path, old_ref).unwrap();
    let err = env.fetch().await.unwrap_err();
    assert!(matches!(err, SyncError::Rollback { .. }), "{err:?}");
    assert_eq!(last_contacts(&env.layout).unwrap(), second);

    // So does a manifest of an untrusted key.
    fs::write(&ref_path, newest_ref).unwrap();
    env.republish_with(&["other line"]).await;
    let other = SecretKey::from_base64("CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=").unwrap();
    let err = fetch_manifest(
        &env.dl,
        &env.manifest_url,
        &env.id,
        &[other.public_key()],
        &env.layout,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, SyncError::Verify(_)), "{err:?}");
    assert_eq!(last_contacts(&env.layout).unwrap(), second);

    // A manifest without lines clears them.
    env.republish_with(&[]).await;
    env.fetch().await.unwrap();
    assert_eq!(last_contacts(&env.layout).unwrap(), Contacts::default());
}

#[tokio::test]
async fn corrupt_contacts_file_is_a_state_error() {
    let env = Env::new().await;
    fs::write(env.layout.last_contacts(), b"{ not json").unwrap();
    let err = last_contacts(&env.layout).unwrap_err();
    assert!(matches!(err, SyncError::State { .. }), "{err:?}");
}

#[tokio::test]
async fn corrupt_contacts_file_does_not_fail_the_fetch() {
    let env = Env::new().await;
    env.republish_with(&["fresh line"]).await;
    fs::write(env.layout.last_contacts(), b"{ not json").unwrap();
    env.fetch().await.unwrap();
    assert_eq!(last_contacts(&env.layout).unwrap(), lines(&["fresh line"]));
}

#[tokio::test]
async fn untrusted_key_is_rejected() {
    let env = Env::new().await;
    let other = SecretKey::from_base64("CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=").unwrap();
    let layout = Layout::new(env.data.path().join("fresh"));
    let err = fetch_manifest(
        &env.dl,
        &env.manifest_url,
        &env.id,
        &[other.public_key()],
        &layout,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, SyncError::Verify(_)), "{err:?}");
    assert!(!layout.state(&env.id).exists());
}

#[tokio::test]
async fn ref_of_another_profile_is_rejected() {
    let env = Env::new().await;
    let other_url = env.manifest_url.join("../other/current.json").unwrap();
    let err = fetch_manifest(
        &env.dl,
        &other_url,
        &env.id,
        &[signing_key().public_key()],
        &env.layout,
    )
    .await
    .unwrap_err();
    match err {
        SyncError::WrongProfile { expected, got } => {
            assert_eq!(expected.as_str(), "main");
            assert_eq!(got.as_str(), "other");
        }
        other => panic!("{other:?}"),
    }
}

fn java17() -> RelPath {
    RelPath::new("runtimes/java17-linux-x86_64").unwrap()
}

fn assert_busy(result: Result<SyncOutcome, SyncError>) {
    match result {
        Err(SyncError::RuntimeBusy { dir }) => assert_eq!(dir, java17()),
        other => panic!("expected RuntimeBusy, got {other:?}"),
    }
}

#[tokio::test]
async fn a_busy_runtime_that_needs_a_change_fails_and_nothing_is_deleted() {
    let env = Env::new().await;
    env.full().await;
    let modules = env.java("runtimes/java17-linux-x86_64/lib/modules");
    fs::write(&modules, b"JAVA MODULES").unwrap();
    let extra = env.client("mods/extra_mod.jar");
    write(&extra, b"x");

    let _game = lock_runtime_shared(&env.layout, &java17()).await.unwrap();
    assert_busy(env.try_full().await);
    assert_eq!(fs::read(&modules).unwrap(), b"JAVA MODULES");
    assert!(extra.exists());
}

#[tokio::test]
async fn a_busy_runtime_with_an_extra_file_fails() {
    let env = Env::new().await;
    env.full().await;
    let extra = env.java("runtimes/java17-linux-x86_64/extra.txt");
    write(&extra, b"x");
    let extra_in_client = env.client("mods/extra_mod.jar");
    write(&extra_in_client, b"x");

    let _game = lock_runtime_shared(&env.layout, &java17()).await.unwrap();
    assert_busy(env.try_full().await);
    assert!(extra.exists());
    assert!(extra_in_client.exists());
}

#[tokio::test]
async fn a_busy_runtime_that_is_intact_syncs_the_client() {
    let env = Env::new().await;
    env.full().await;
    fs::write(env.client("libraries/lib.jar"), b"LIBRARY").unwrap();

    let _game = lock_runtime_shared(&env.layout, &java17()).await.unwrap();
    let outcome = env.try_full().await.unwrap();
    assert_eq!(outcome.report.downloaded, 1);
    assert_eq!(
        fs::read(env.client("libraries/lib.jar")).unwrap(),
        b"library"
    );
}

#[tokio::test]
async fn the_sync_repairs_everything_once_the_runtime_is_free() {
    let env = Env::new().await;
    env.full().await;
    let modules = env.java("runtimes/java17-linux-x86_64/lib/modules");
    fs::write(&modules, b"JAVA MODULES").unwrap();
    let extra = env.client("mods/extra_mod.jar");
    write(&extra, b"x");
    write(&env.java("runtimes/java17-linux-x86_64/extra.txt"), b"x");

    let game = lock_runtime_shared(&env.layout, &java17()).await.unwrap();
    assert_busy(env.try_full().await);
    drop(game);

    let outcome = env.try_full().await.unwrap();
    assert_eq!(outcome.report.downloaded, 1);
    assert_eq!(outcome.report.deleted, 2);
    assert_eq!(fs::read(&modules).unwrap(), b"java modules");
    assert!(!extra.exists());
    assert!(!env.java("runtimes/java17-linux-x86_64/extra.txt").exists());
}

#[tokio::test]
async fn a_shared_lock_on_another_runtime_blocks_nothing() {
    let env = Env::new().await;
    env.full().await;
    fs::write(
        env.java("runtimes/java17-linux-x86_64/lib/modules"),
        b"JAVA MODULES",
    )
    .unwrap();

    let other = RelPath::new("runtimes/java21").unwrap();
    let _game = lock_runtime_shared(&env.layout, &other).await.unwrap();
    let outcome = env.try_full().await.unwrap();
    assert_eq!(outcome.report.downloaded, 1);
}

#[tokio::test]
async fn the_finished_sync_holds_its_runtime_until_dropped() {
    let env = Env::new().await;
    let outcome = env.try_full().await.unwrap();
    assert!(outcome.runtime.is_some());
    assert!(
        try_lock_runtime(&env.layout, &java17())
            .await
            .unwrap()
            .is_none(),
        "a game on the runtime blocks exclusive locks"
    );
    drop(outcome);
    assert!(
        try_lock_runtime(&env.layout, &java17())
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn a_profile_without_java_holds_no_runtime() {
    let env = Env::new().await;
    let mut manifest = env.manifest.clone();
    manifest.launch.java = None;
    manifest.files.retain(|f| f.root == FileRoot::Client);
    let outcome = env
        .try_sync(
            &manifest,
            &ModSelection::defaults(&manifest),
            VerifyMode::Full,
            &[],
        )
        .await
        .unwrap();
    assert!(outcome.runtime.is_none());
    assert!(
        try_lock_runtime(&env.layout, &java17())
            .await
            .unwrap()
            .is_some()
    );
}

/// `sync_profile` of `env` with a downloader that watches `cancel`.
async fn sync_with_cancel(env: &Env, cancel: &CancelToken) -> Result<SyncOutcome, SyncError> {
    let dl = env.dl.clone().with_cancel(cancel.clone());
    let (tx, _rx) = watch::channel(Progress::default());
    let selection = ModSelection::defaults(&env.manifest);
    let request = SyncRequest {
        manifest: &env.manifest,
        platform: LINUX,
        selection: &selection,
        mode: VerifyMode::Full,
        keep: &[],
    };
    sync_profile(&dl, &env.layout, &request, &tx).await
}

#[tokio::test]
async fn a_cancelled_token_stops_the_sync_and_keeps_the_extras() {
    let env = Env::new().await;
    env.full().await;
    write(&env.client("mods/extra_mod.jar"), b"x");
    write(&env.client("libraries/deep/x.jar"), b"x");
    write(&env.client("mods/fun.jar"), b"edited");
    let cancel = CancelToken::new();
    cancel.cancel();
    let result = sync_with_cancel(&env, &cancel).await;
    assert!(matches!(result, Err(SyncError::Cancelled)), "{result:?}");
    assert!(env.client("mods/extra_mod.jar").exists());
    assert!(env.client("libraries/deep/x.jar").exists());
    assert_eq!(fs::read(env.client("mods/fun.jar")).unwrap(), b"edited");

    // The next sync with a live token repairs everything.
    let report = env.full().await;
    assert_eq!(report.deleted, 2);
    assert_eq!(report.downloaded, 1);
}

#[tokio::test]
async fn a_cancel_ends_the_wait_for_the_java_lock() {
    let env = Env::new().await;
    let held = lock_named(&env.layout, "java").await.unwrap();
    let cancel = CancelToken::new();
    let task = tokio::spawn({
        let cancel = cancel.clone();
        let env_dl = env.dl.clone().with_cancel(cancel);
        let layout = env.layout.clone();
        let manifest = env.manifest.clone();
        async move {
            let (tx, _rx) = watch::channel(Progress::default());
            let selection = ModSelection::defaults(&manifest);
            let request = SyncRequest {
                manifest: &manifest,
                platform: LINUX,
                selection: &selection,
                mode: VerifyMode::Full,
                keep: &[],
            };
            sync_profile(&env_dl, &layout, &request, &tx).await
        }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!task.is_finished());
    cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap_or_else(|_| panic!("the cancel was not honoured"))
        .unwrap();
    assert!(matches!(result, Err(SyncError::Cancelled)), "{result:?}");
    drop(held);
}
