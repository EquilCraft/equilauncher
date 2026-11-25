//! Reading a server's manifest for its mod list: a conditional ref fetch, an
//! offline copy, and no change of the sync state.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use equil_core::accounts::{Accounts, ActiveAccount, MemoryStore};
use equil_core::config::CoreConfig;
use equil_core::data_dir::Layout;
use equil_core::download::{Conditional, Downloader};
use equil_core::instance::{Instance, InstanceError};
use equil_core::sync::{SyncError, cached_view, fetch_manifest, view_manifest};
use equil_format::manifest::Manifest;
use equil_format::paths::ProfileId;
use equil_format::platform::Platform;
use equil_format::sign::{PublicKey, SecretKey};
use equil_publisher::publish::{PublishOptions, publish};
use equil_publisher::serve::RunningServer;
use equil_publisher::storage::open_store;
use support::{FixtureRepo, publish_fixture, start_backend};
use tempfile::TempDir;
use url::Url;

const PROFILE: &str = r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]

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
files = ["mods/extra.jar"]
"#;

struct Env {
    repo: FixtureRepo,
    storage: TempDir,
    key: SecretKey,
    server: Option<RunningServer>,
    data: TempDir,
    accounts: Accounts,
    config: CoreConfig,
}

impl Env {
    async fn new() -> Self {
        Self::build(PROFILE, |_| ()).await
    }

    /// `main` is a test server that only Steve sees; its ref keys live 1 s.
    async fn test_server() -> Self {
        let profile = format!("test = true\n{PROFILE}");
        Self::build(&profile, |options| {
            options.testers = ["Steve".to_owned()].into();
            options.ref_key_ttl = Duration::from_secs(1);
        })
        .await
    }

    async fn build(
        profile: &str,
        adjust: impl FnOnce(&mut equil_publisher::serve::ServeOptions),
    ) -> Self {
        let repo = FixtureRepo::new();
        repo.write("main/profile.toml", profile.as_bytes());
        repo.write("main/client/mods/fun.jar", b"fun");
        repo.write("main/client/mods/extra.jar", b"extra");
        let (storage, key) = publish_fixture(&repo).await;
        let (server, api) = start_backend(&storage, adjust).await;
        let data = tempfile::tempdir().unwrap();
        let accounts = Accounts::new(
            api.clone(),
            data.path().to_owned(),
            Arc::new(MemoryStore::new()),
            3,
        );
        let config = CoreConfig::new(
            "demo".to_owned(),
            server.base_url.clone(),
            vec![key.public_key()],
        );
        Self {
            repo,
            storage,
            key,
            server: Some(server),
            data,
            accounts,
            config,
        }
    }

    async fn republish(&self) {
        let store = open_store(self.storage.path().to_str().unwrap()).unwrap();
        publish(
            store,
            &PublishOptions::new(self.repo.root.clone(), self.key.clone()),
        )
        .await
        .unwrap();
    }

    async fn stop_server(&mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
    }

    fn layout(&self) -> Layout {
        Layout::new(self.data.path())
    }

    fn instance(&self) -> Instance {
        let platform = Platform::current().unwrap();
        Instance::open(self.config.clone(), self.layout(), platform).unwrap()
    }

    fn keys(&self) -> Vec<PublicKey> {
        vec![self.key.public_key()]
    }

    fn state_dir(&self) -> std::path::PathBuf {
        self.data.path().join("state")
    }

    async fn log_in(&self, username: &str) -> ActiveAccount {
        support::log_in(&self.accounts, username).await
    }

    fn base_url(&self) -> &Url {
        &self.server.as_ref().unwrap().base_url
    }

    /// The public ref of `main` and a downloader of the storage.
    fn storage_dl(&self) -> (Downloader, Url) {
        let storage = self.base_url().join("storage/").unwrap();
        let url = storage.join("profiles/main/current.json").unwrap();
        let dl = Downloader::new(vec![storage], 2)
            .unwrap()
            .with_backoff(Duration::from_millis(1));
        (dl, url)
    }
}

fn group_ids(manifest: &Manifest) -> Vec<&str> {
    manifest.mod_groups.iter().map(|g| g.id.as_str()).collect()
}

fn main_id() -> ProfileId {
    "main".parse().unwrap()
}

#[tokio::test]
async fn the_first_view_shows_the_mod_groups_and_caches_them() {
    let env = Env::new().await;
    let account = env.log_in("Steve").await;
    let view = env
        .instance()
        .view_manifest(&account, "main")
        .await
        .unwrap();
    assert!(!view.offline);
    assert_eq!(group_ids(&view.manifest), ["fun", "extra"]);
    let state = env.state_dir();
    assert!(state.join("views/main/ref.json").is_file());
    assert!(state.join("views/main/manifest.json").is_file());
    let cache: serde_json::Value =
        serde_json::from_slice(&fs::read(state.join("views/main/ref.json")).unwrap()).unwrap();
    assert!(cache["etag"].is_string());
    assert!(cache["ref"]["hash"].is_string());
    // A view is no sync: the rollback state and the contacts stay untouched.
    assert!(!state.join("main.json").exists());
    assert!(!env.data.path().join("contacts.json").exists());
    assert!(!env.data.path().join("clients").exists());
}

#[tokio::test]
async fn a_view_changes_neither_the_state_nor_the_contacts() {
    let env = Env::new().await;
    let account = env.log_in("Steve").await;
    let (dl, url) = env.storage_dl();
    fetch_manifest(&dl, &url, &main_id(), &env.keys(), &env.layout())
        .await
        .unwrap();
    let state = fs::read(env.state_dir().join("main.json")).unwrap();
    let contacts = fs::read(env.data.path().join("contacts.json")).ok();
    env.repo.write("main/client/mods/fun.jar", b"fun 2");
    env.republish().await;
    let instance = env.instance();
    instance.view_manifest(&account, "main").await.unwrap();
    instance.view_manifest(&account, "main").await.unwrap();
    assert_eq!(fs::read(env.state_dir().join("main.json")).unwrap(), state);
    assert_eq!(
        fs::read(env.data.path().join("contacts.json")).ok(),
        contacts
    );
}

#[tokio::test]
async fn a_ref_fetch_with_the_stored_etag_is_not_modified() {
    let env = Env::new().await;
    let (dl, url) = env.storage_dl();
    let Conditional::Fetched { etag, .. } =
        dl.fetch_url_conditional(&url, 65536, None).await.unwrap()
    else {
        panic!("a fetch without an etag must return the body");
    };
    let etag = etag.expect("the storage sends an ETag");
    assert!(matches!(
        dl.fetch_url_conditional(&url, 65536, Some(&etag))
            .await
            .unwrap(),
        Conditional::NotModified
    ));
    assert!(matches!(
        dl.fetch_url_conditional(&url, 65536, Some("\"other\""))
            .await
            .unwrap(),
        Conditional::Fetched { .. }
    ));
}

#[tokio::test]
async fn a_view_follows_a_new_publication() {
    let mut env = Env::new().await;
    let account = env.log_in("Steve").await;
    let instance = env.instance();
    let first = instance.view_manifest(&account, "main").await.unwrap();
    env.repo.write(
        "main/profile.toml",
        format!("{PROFILE}\n[[mod_groups]]\nid = \"more\"\nname = \"More\"\nfiles = []\n")
            .as_bytes(),
    );
    env.republish().await;
    let second = instance.view_manifest(&account, "main").await.unwrap();
    assert!(!second.offline);
    assert_eq!(group_ids(&second.manifest), ["fun", "extra", "more"]);
    assert!(second.manifest.sequence > first.manifest.sequence);
    // The new copy is what an offline view shows now.
    env.stop_server().await;
    let offline = instance.view_manifest(&account, "main").await.unwrap();
    assert!(offline.offline);
    assert_eq!(offline.manifest, second.manifest);
}

#[tokio::test]
async fn without_the_server_the_view_is_the_cached_one() {
    let mut env = Env::new().await;
    let account = env.log_in("Steve").await;
    let instance = env.instance();
    let online = instance.view_manifest(&account, "main").await.unwrap();
    env.stop_server().await;
    let offline = instance.view_manifest(&account, "main").await.unwrap();
    assert!(offline.offline);
    assert_eq!(offline.manifest, online.manifest);
    let cached = cached_view(&env.layout(), &main_id(), &env.keys())
        .unwrap()
        .unwrap();
    assert_eq!(cached, online.manifest);
}

#[tokio::test]
async fn a_tampered_cached_manifest_is_an_error() {
    let mut env = Env::new().await;
    let account = env.log_in("Steve").await;
    let instance = env.instance();
    instance.view_manifest(&account, "main").await.unwrap();
    let path = env.state_dir().join("views/main/manifest.json");
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes.iter().position(|b| *b == b'F').unwrap();
    bytes[at] = b'G';
    fs::write(&path, bytes).unwrap();
    assert!(matches!(
        cached_view(&env.layout(), &main_id(), &env.keys()),
        Err(SyncError::Verify(_))
    ));
    env.stop_server().await;
    assert!(matches!(
        instance.view_manifest(&account, "main").await,
        Err(InstanceError::Sync(SyncError::Verify(_)))
    ));
}

#[tokio::test]
async fn a_cached_manifest_signed_by_an_unknown_key_is_an_error() {
    let env = Env::new().await;
    let account = env.log_in("Steve").await;
    env.instance()
        .view_manifest(&account, "main")
        .await
        .unwrap();
    let other = SecretKey::from_base64("CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=")
        .unwrap()
        .public_key();
    assert!(matches!(
        cached_view(&env.layout(), &main_id(), &[other]),
        Err(SyncError::Verify(_))
    ));
}

#[tokio::test]
async fn a_cached_sequence_below_the_stored_maximum_is_an_error() {
    let mut env = Env::new().await;
    let account = env.log_in("Steve").await;
    let instance = env.instance();
    let view = instance.view_manifest(&account, "main").await.unwrap();
    let max = view.manifest.sequence + 5;
    fs::write(
        env.state_dir().join("main.json"),
        format!("{{\"max_sequence\":{max}}}"),
    )
    .unwrap();
    assert!(matches!(
        cached_view(&env.layout(), &main_id(), &env.keys()),
        Err(SyncError::Rollback { .. })
    ));
    env.stop_server().await;
    assert!(matches!(
        instance.view_manifest(&account, "main").await,
        Err(InstanceError::Sync(SyncError::Rollback { .. }))
    ));
}

#[tokio::test]
async fn without_a_cache_and_a_server_the_view_fails() {
    let mut env = Env::new().await;
    let account = env.log_in("Steve").await;
    assert!(
        cached_view(&env.layout(), &main_id(), &env.keys())
            .unwrap()
            .is_none()
    );
    env.stop_server().await;
    assert!(
        env.instance()
            .view_manifest(&account, "main")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn an_unknown_profile_is_unavailable_and_never_falls_back() {
    let env = Env::new().await;
    let account = env.log_in("Steve").await;
    let instance = env.instance();
    instance.view_manifest(&account, "main").await.unwrap();
    assert!(matches!(
        instance.view_manifest(&account, "nope").await,
        Err(InstanceError::ProfileUnavailable)
    ));
}

#[tokio::test]
async fn view_manifest_of_the_sync_layer_checks_the_profile_id() {
    let env = Env::new().await;
    let (dl, url) = env.storage_dl();
    let other: ProfileId = "other".parse().unwrap();
    assert!(matches!(
        view_manifest(&dl, &url, &other, &env.keys(), &env.layout()).await,
        Err(SyncError::WrongProfile { .. })
    ));
    assert!(!env.state_dir().join("views/other/ref.json").exists());
}

#[tokio::test]
async fn a_test_profiles_keyed_ref_can_be_viewed_again_after_its_key_expired() {
    let env = Env::test_server().await;
    let account = env.log_in("Steve").await;
    let instance = env.instance();
    let first = instance.view_manifest(&account, "main").await.unwrap();
    assert_eq!(group_ids(&first.manifest), ["fun", "extra"]);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let second = instance.view_manifest(&account, "main").await.unwrap();
    assert!(!second.offline);
    assert_eq!(second.manifest, first.manifest);
}

#[tokio::test]
async fn a_view_cache_never_shares_a_file_with_another_profiles_state() {
    let env = Env::new().await;
    for id in ["main.view", "main.manifest"] {
        env.repo
            .write(&format!("{id}/profile.toml"), PROFILE.as_bytes());
    }
    env.republish().await;
    let account = env.log_in("Steve").await;
    let (dl, _) = env.storage_dl();
    let state = env.state_dir();
    let sync = |id: &'static str| {
        let url = env
            .base_url()
            .join(&format!("storage/profiles/{id}/current.json"))
            .unwrap();
        let (dl, layout, keys) = (dl.clone(), env.layout(), env.keys());
        async move {
            let id: ProfileId = id.parse().unwrap();
            fetch_manifest(&dl, &url, &id, &keys, &layout)
                .await
                .unwrap();
        }
    };
    sync("main.view").await;
    let own = fs::read(state.join("main.view.json")).unwrap();
    let instance = env.instance();
    instance.view_manifest(&account, "main").await.unwrap();
    assert_eq!(fs::read(state.join("main.view.json")).unwrap(), own);
    // A sync of `main.manifest` neither reads nor writes the cache of `main`.
    sync("main.manifest").await;
    assert!(state.join("main.manifest.json").is_file());
    let mut env = env;
    env.stop_server().await;
    let offline = instance.view_manifest(&account, "main").await.unwrap();
    assert!(offline.offline);
    assert_eq!(group_ids(&offline.manifest), ["fun", "extra"]);
}
