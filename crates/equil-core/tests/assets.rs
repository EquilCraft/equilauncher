// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use equil_core::assets::{SyncedAssets, sync_assets};
use equil_core::data_dir::Layout;
use equil_core::download::{Downloader, Progress};
use equil_core::sync::SyncError;
use equil_format::assets::{AssetList, AssetObject};
use equil_format::hash::hash_bytes;
use equil_format::manifest::{AssetsRef, ObjectRef};
use equil_format::storage::object_key;
use support::start_backend;
use tempfile::TempDir;
use tokio::sync::watch;

const INDEX_ID: &str = "1.8";

/// An asset: its name in the index, a fake sha1 and the content.
struct Asset {
    name: &'static str,
    sha1: String,
    content: &'static [u8],
}

fn assets() -> Vec<Asset> {
    vec![
        Asset {
            name: "icons/icon.png",
            sha1: format!("{:040x}", 0xaa01),
            content: b"icon",
        },
        Asset {
            name: "minecraft/lang/en_US.lang",
            sha1: format!("{:040x}", 0xbb02),
            content: b"lang",
        },
        // The same object under a second name.
        Asset {
            name: "minecraft/lang/en_GB.lang",
            sha1: format!("{:040x}", 0xbb02),
            content: b"lang",
        },
    ]
}

fn put(storage: &Path, bytes: &[u8]) -> ObjectRef {
    let hash = hash_bytes(bytes);
    let path = storage.join(object_key(&hash));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    ObjectRef {
        hash,
        size: bytes.len() as u64,
    }
}

fn index_json(assets: &[Asset], flags: &str) -> Vec<u8> {
    let objects: Vec<String> = assets
        .iter()
        .map(|a| {
            format!(
                r#""{}": {{"hash": "{}", "size": {}}}"#,
                a.name,
                a.sha1,
                a.content.len()
            )
        })
        .collect();
    format!(r#"{{{flags} "objects": {{{}}}}}"#, objects.join(",")).into_bytes()
}

struct Env {
    storage: TempDir,
    _server: equil_publisher::serve::RunningServer,
    data: TempDir,
    layout: Layout,
    dl: Downloader,
    index: ObjectRef,
}

impl Env {
    /// Publishes the index and the objects of `assets`, but leaves out the
    /// objects whose sha1 is in `leave_out` from the asset list.
    async fn new(assets: &[Asset], flags: &str, leave_out: &[&str]) -> (Self, AssetsRef) {
        let storage = tempfile::tempdir().unwrap();
        let index = put(storage.path(), &index_json(assets, flags));
        let mut objects: Vec<AssetObject> = Vec::new();
        for a in assets {
            let r = put(storage.path(), a.content);
            if leave_out.contains(&a.sha1.as_str()) || objects.iter().any(|o| o.sha1 == a.sha1) {
                continue;
            }
            objects.push(AssetObject {
                sha1: a.sha1.clone(),
                hash: r.hash,
                size: r.size,
            });
        }
        let list = AssetList::new(INDEX_ID.to_owned(), index, objects);
        let list_ref = put(storage.path(), &list.to_json());
        let (server, _) = start_backend(&storage, |_| {}).await;
        let storage_url = server.base_url.join("storage/").unwrap();
        let dl = Downloader::new(vec![storage_url], 4)
            .unwrap()
            .with_backoff(Duration::from_millis(1));
        let data = tempfile::tempdir().unwrap();
        let layout = Layout::new(data.path());
        let env = Self {
            storage,
            _server: server,
            data,
            layout,
            dl,
            index,
        };
        let assets_ref = AssetsRef {
            index_id: INDEX_ID.to_owned(),
            list: list_ref,
        };
        (env, assets_ref)
    }

    async fn sync(
        &self,
        assets_ref: &AssetsRef,
        game_dir: &Path,
    ) -> (Result<SyncedAssets, SyncError>, Progress) {
        let (tx, rx) = watch::channel(Progress::default());
        let result = sync_assets(&self.dl, &self.layout, assets_ref, game_dir, &tx).await;
        let progress = *rx.borrow();
        (result, progress)
    }

    fn assets_dir(&self) -> PathBuf {
        self.data.path().join("assets")
    }

    fn game_dir(&self) -> PathBuf {
        self.data.path().join("clients").join("main")
    }

    fn remove_from_storage(&self, content: &[u8]) {
        let path = self.storage.path().join(object_key(&hash_bytes(content)));
        fs::remove_file(path).unwrap();
    }
}

fn object_at(assets_dir: &Path, sha1: &str) -> PathBuf {
    assets_dir.join("objects").join(&sha1[..2]).join(sha1)
}

#[tokio::test]
async fn installs_objects_and_the_index() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, "", &[]).await;
    let (result, progress) = env.sync(&assets_ref, &env.game_dir()).await;
    let info = result.unwrap().info;

    assert_eq!(info.index_id, INDEX_ID);
    assert_eq!(info.assets_dir, env.assets_dir());
    assert_eq!(info.game_assets, env.assets_dir());
    for a in &assets {
        assert_eq!(
            fs::read(object_at(&env.assets_dir(), &a.sha1)).unwrap(),
            a.content
        );
    }
    let index_file = env.assets_dir().join("indexes").join("1.8.json");
    assert_eq!(hash_bytes(&fs::read(index_file).unwrap()), env.index.hash);
    // Two distinct objects are downloaded; the duplicate sha1 only once.
    assert_eq!(progress.total_bytes, 8);
    assert!(!env.assets_dir().join("virtual").exists());
    assert!(!env.game_dir().join("resources").exists());
}

#[tokio::test]
async fn second_run_downloads_nothing() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, "", &[]).await;
    env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();

    // Without the objects in storage, only a download could fail.
    env.remove_from_storage(b"icon");
    env.remove_from_storage(b"lang");
    let (result, progress) = env.sync(&assets_ref, &env.game_dir()).await;
    result.unwrap();
    assert_eq!(progress.total_bytes, 0);
}

#[tokio::test]
async fn missing_objects_are_restored() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, "", &[]).await;
    env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    let gone = object_at(&env.assets_dir(), &assets[0].sha1);
    fs::remove_file(&gone).unwrap();

    let (result, progress) = env.sync(&assets_ref, &env.game_dir()).await;
    result.unwrap();
    assert_eq!(fs::read(gone).unwrap(), b"icon");
    assert_eq!(progress.total_bytes, 4);
}

#[tokio::test]
async fn virtual_index_copies_names_under_virtual() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, r#""virtual": true,"#, &[]).await;
    let info = env.sync(&assets_ref, &env.game_dir()).await.0.unwrap().info;

    let virt = env.assets_dir().join("virtual").join(INDEX_ID);
    assert_eq!(info.game_assets, virt);
    assert_eq!(fs::read(virt.join("icons/icon.png")).unwrap(), b"icon");
    assert_eq!(
        fs::read(virt.join("minecraft/lang/en_US.lang")).unwrap(),
        b"lang"
    );
    assert_eq!(
        fs::read(virt.join("minecraft/lang/en_GB.lang")).unwrap(),
        b"lang"
    );
    assert!(!env.game_dir().join("resources").exists());

    // A deleted copy comes back; an existing one is left alone.
    fs::remove_file(virt.join("icons/icon.png")).unwrap();
    fs::write(virt.join("minecraft/lang/en_US.lang"), b"edited").unwrap();
    env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    assert_eq!(fs::read(virt.join("icons/icon.png")).unwrap(), b"icon");
    assert_eq!(
        fs::read(virt.join("minecraft/lang/en_US.lang")).unwrap(),
        b"edited"
    );
}

#[tokio::test]
async fn map_to_resources_copies_names_into_the_game_dir() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, r#""map_to_resources": true,"#, &[]).await;
    let synced = env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    let info = synced.info;

    let resources = env.game_dir().join("resources");
    assert_eq!(info.game_assets, resources);
    let mut copies = synced.resource_copies;
    copies.sort();
    assert_eq!(
        copies,
        [
            resources.join("icons/icon.png"),
            resources.join("minecraft/lang/en_GB.lang"),
            resources.join("minecraft/lang/en_US.lang"),
        ]
    );
    assert_eq!(fs::read(resources.join("icons/icon.png")).unwrap(), b"icon");
    assert_eq!(
        fs::read(resources.join("minecraft/lang/en_US.lang")).unwrap(),
        b"lang"
    );
    assert!(!env.assets_dir().join("virtual").exists());
}

#[tokio::test]
async fn resource_copies_are_listed_again_when_they_exist() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, r#""map_to_resources": true,"#, &[]).await;
    let first = env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    let second = env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    assert_eq!(first.resource_copies.len(), 3);
    assert_eq!(second.resource_copies, first.resource_copies);
}

#[tokio::test]
async fn only_map_to_resources_lists_copies() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, r#""virtual": true,"#, &[]).await;
    let synced = env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    assert!(synced.resource_copies.is_empty());

    let (env, assets_ref) = Env::new(&assets, "", &[]).await;
    let synced = env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    assert!(synced.resource_copies.is_empty());
}

#[tokio::test]
async fn invalid_names_are_not_listed_as_copies() {
    let mut assets = assets();
    assets.push(Asset {
        name: "../escape.txt",
        sha1: format!("{:040x}", 0xcc03),
        content: b"escape",
    });
    let (env, assets_ref) = Env::new(&assets, r#""map_to_resources": true,"#, &[]).await;
    let synced = env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    assert_eq!(synced.resource_copies.len(), 3);
    let resources = env.game_dir().join("resources");
    assert!(
        synced
            .resource_copies
            .iter()
            .all(|p| p.starts_with(&resources))
    );
}

#[tokio::test]
async fn invalid_names_are_skipped() {
    let mut assets = assets();
    assets.push(Asset {
        name: "../escape.txt",
        sha1: format!("{:040x}", 0xcc03),
        content: b"escape",
    });
    let (env, assets_ref) = Env::new(&assets, r#""virtual": true,"#, &[]).await;
    env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();

    let virt = env.assets_dir().join("virtual").join(INDEX_ID);
    assert!(virt.join("icons/icon.png").is_file());
    assert!(!env.assets_dir().join("virtual").join("escape.txt").exists());
    // The object itself is still installed under its hash.
    assert!(object_at(&env.assets_dir(), &assets[3].sha1).is_file());
}

#[tokio::test]
async fn corrupted_local_index_is_replaced() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, "", &[]).await;
    env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    let index_file = env.assets_dir().join("indexes").join("1.8.json");
    fs::write(&index_file, b"{ not the index").unwrap();

    env.sync(&assets_ref, &env.game_dir()).await.0.unwrap();
    assert_eq!(hash_bytes(&fs::read(index_file).unwrap()), env.index.hash);
}

#[tokio::test]
async fn object_missing_from_the_list_is_an_error() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, "", &[&assets[0].sha1]).await;
    let (result, _) = env.sync(&assets_ref, &env.game_dir()).await;
    match result {
        Err(SyncError::AssetMissing { sha1 }) => assert_eq!(sha1, assets[0].sha1),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn two_profiles_share_one_assets_dir() {
    let assets = assets();
    let (env, assets_ref) = Env::new(&assets, "", &[]).await;
    let first = env.sync(&assets_ref, &env.game_dir()).await.0.unwrap().info;

    env.remove_from_storage(b"icon");
    env.remove_from_storage(b"lang");
    let other = env.data.path().join("clients").join("other");
    let (result, progress) = env.sync(&assets_ref, &other).await;
    let second = result.unwrap().info;
    assert_eq!(first.assets_dir, second.assets_dir);
    assert_eq!(progress.total_bytes, 0);
}

#[tokio::test]
async fn an_unsafe_index_id_is_refused() {
    let assets = assets();
    let (env, mut assets_ref) = Env::new(&assets, "", &[]).await;
    assets_ref.index_id = "../x".to_owned();
    let (result, _) = env.sync(&assets_ref, &env.game_dir()).await;
    assert!(matches!(result, Err(SyncError::AssetIndex { .. })));
}
