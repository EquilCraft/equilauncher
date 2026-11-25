// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::routing::post;
use equil_format::assets::AssetList;
use equil_format::hash::hash_bytes;
use equil_format::manifest::ObjectRef;
use equil_format::signed_ref::verify_object;
use equil_format::storage::object_key;
use equil_publisher::publish::{MojangUrls, PublishError, PublishOptions, publish};
use support::{Fixture, key, profile_id};
use url::Url;

/// A 40-digit lowercase hex string made of one digit.
fn sha(digit: char) -> String {
    digit.to_string().repeat(40)
}

const SOUND: &[u8] = b"sound bytes";
const ICON: &[u8] = b"icon bytes, shared by two names";
const LANG: &[u8] = b"language file";

fn index_json() -> Vec<u8> {
    let (a, b, c) = (sha('a'), sha('b'), sha('c'));
    format!(
        r#"{{"objects":{{
            "sounds/hit.ogg":{{"hash":"{a}","size":{}}},
            "icons/icon.png":{{"hash":"{b}","size":{}}},
            "icons/copy.png":{{"hash":"{b}","size":{}}},
            "lang/en.json":{{"hash":"{c}","size":{}}}
        }}}}"#,
        SOUND.len(),
        ICON.len(),
        ICON.len(),
        LANG.len()
    )
    .into_bytes()
}

/// A local static server that records every requested path.
struct Server {
    base: Url,
    hits: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn hits_for(&self, path: &str) -> usize {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .filter(|p| *p == path)
            .count()
    }
}

type Routes = HashMap<String, Vec<u8>>;

async fn spawn_static(routes: impl FnOnce(&Url) -> Routes) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let routes = Arc::new(routes(&base));
    let hits = Arc::new(Mutex::new(Vec::new()));

    #[derive(Clone)]
    struct St {
        routes: Arc<Routes>,
        hits: Arc<Mutex<Vec<String>>>,
    }
    async fn serve(State(st): State<St>, uri: Uri) -> (StatusCode, Vec<u8>) {
        st.hits.lock().unwrap().push(uri.path().to_owned());
        match st.routes.get(uri.path()) {
            Some(body) => (StatusCode::OK, body.clone()),
            None => (StatusCode::NOT_FOUND, Vec::new()),
        }
    }
    let app = Router::new().fallback(serve).with_state(St {
        routes,
        hits: hits.clone(),
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { base, hits }
}

/// Four versions: `1.0` (a snapshot) uses the index `old`, `1.7.10` and
/// `1.7.2` both use `5`, `broken` has a version JSON without `assetIndex`.
/// `bad_size` serves a truncated object.
async fn fake_mojang(bad_size: bool) -> Server {
    spawn_static(|base| {
        let url = |path: &str| base.join(path).unwrap().to_string();
        let version = |index: &str| {
            format!(
                r#"{{"assetIndex":{{"id":"{index}","url":"{}"}}}}"#,
                url(&format!("indexes/{index}.json"))
            )
            .into_bytes()
        };
        let manifest = format!(
            r#"{{"versions":[
                {{"id":"1.0","type":"snapshot","url":"{}"}},
                {{"id":"1.7.10","type":"release","url":"{}"}},
                {{"id":"1.7.2","type":"release","url":"{}"}},
                {{"id":"broken","type":"release","url":"{}"}}
            ]}}"#,
            url("v/1.0.json"),
            url("v/1.7.10.json"),
            url("v/1.7.2.json"),
            url("v/broken.json")
        );
        let mut routes = Routes::new();
        routes.insert("/manifest.json".into(), manifest.into_bytes());
        routes.insert("/v/1.0.json".into(), version("old"));
        routes.insert("/v/1.7.10.json".into(), version("5"));
        routes.insert("/v/1.7.2.json".into(), version("5"));
        routes.insert("/v/broken.json".into(), br#"{"id":"broken"}"#.to_vec());
        routes.insert("/indexes/5.json".into(), index_json());
        routes.insert("/indexes/old.json".into(), index_json());
        let sound: &[u8] = if bad_size { b"short" } else { SOUND };
        for (digit, body) in [('a', sound), ('b', ICON), ('c', LANG)] {
            let hash = sha(digit);
            routes.insert(format!("/res/{}/{hash}", &hash[..2]), body.to_vec());
        }
        routes
    })
    .await
}

fn mojang_urls(server: &Server) -> MojangUrls {
    MojangUrls {
        version_manifest: server.base.join("manifest.json").unwrap(),
        // No trailing slash on purpose: the publisher must cope.
        resources: server.base.join("res").unwrap(),
    }
}

fn profile_toml(version: &str) -> String {
    format!(
        "main_class = \"net.minecraft.Main\"\nminecraft_version = \"{version}\"\n\
         [java]\ndir = \"runtimes/java17\"\nexecutable = \"bin/java\"\n"
    )
}

/// The fixture with both profiles naming the Minecraft version `version`.
fn fixture(version: &str) -> Fixture {
    let fx = Fixture::new();
    fx.write("alpha/profile.toml", profile_toml(version).as_bytes());
    fx.write("beta/profile.toml", profile_toml(version).as_bytes());
    fx
}

fn options(fx: &Fixture, mojang: &Server) -> PublishOptions {
    let mut options = fx.options();
    options.mojang = mojang_urls(mojang);
    options
}

fn stored(fx: &Fixture, bytes: &[u8]) -> Vec<u8> {
    fs::read(fx.object_path(&object_key(&hash_bytes(bytes)))).unwrap()
}

#[tokio::test]
async fn publishes_the_asset_index_list_and_objects() {
    let mojang = fake_mojang(false).await;
    let fx = fixture("1.7.10");
    let report = publish(fx.store(), &options(&fx, &mojang)).await.unwrap();
    assert!(report.profiles.iter().all(|p| p.changed));

    // The index and the objects are stored under their BLAKE3.
    assert_eq!(stored(&fx, &index_json()), index_json());
    assert_eq!(stored(&fx, SOUND), SOUND);
    assert_eq!(stored(&fx, ICON), ICON);
    assert_eq!(stored(&fx, LANG), LANG);

    // Both profiles share one list; the manifest verifies against it.
    let manifest = fx.manifest("alpha");
    let assets = manifest.assets.clone().unwrap();
    assert_eq!(assets.index_id, "5");
    assert_eq!(manifest.minecraft_version.as_deref(), Some("1.7.10"));
    assert_eq!(fx.manifest("beta").assets, Some(assets.clone()));

    let list_bytes = fs::read(fx.object_path(&object_key(&assets.list.hash))).unwrap();
    verify_object(&list_bytes, &assets.list).unwrap();
    let list = AssetList::from_json(&list_bytes).unwrap();
    assert_eq!(list.index_id, "5");
    assert_eq!(
        list.index,
        ObjectRef {
            hash: hash_bytes(&index_json()),
            size: index_json().len() as u64
        }
    );
    // Three names, two sharing a hash: three distinct objects, sorted.
    let objects: Vec<_> = list
        .objects
        .iter()
        .map(|o| (o.sha1.clone(), o.hash, o.size))
        .collect();
    assert_eq!(
        objects,
        [
            (sha('a'), hash_bytes(SOUND), SOUND.len() as u64),
            (sha('b'), hash_bytes(ICON), ICON.len() as u64),
            (sha('c'), hash_bytes(LANG), LANG.len() as u64),
        ]
    );

    // One index fetch for both profiles; one fetch per distinct object.
    assert_eq!(mojang.hits_for("/indexes/5.json"), 1);
    for digit in ['a', 'b', 'c'] {
        let hash = sha(digit);
        assert_eq!(mojang.hits_for(&format!("/res/{}/{hash}", &hash[..2])), 1);
    }
    assert_eq!(mojang.hits_for("/manifest.json"), 1);
    // Only the named version is looked at.
    assert_eq!(mojang.hits_for("/v/1.7.10.json"), 1);
    assert_eq!(mojang.hits_for("/v/1.0.json"), 0);
}

#[tokio::test]
async fn a_second_run_uploads_nothing() {
    let mojang = fake_mojang(false).await;
    let fx = fixture("1.7.10");
    let options = options(&fx, &mojang);
    publish(fx.store(), &options).await.unwrap();
    let before = fx.objects();

    let report = publish(fx.store(), &options).await.unwrap();
    assert_eq!(report.uploaded, 0);
    assert!(report.skipped > 0);
    assert!(
        report
            .profiles
            .iter()
            .all(|p| !p.changed && p.sequence == 1)
    );
    assert_eq!(fx.objects(), before);
}

#[tokio::test]
async fn a_version_resolves_to_its_own_index() {
    let mojang = fake_mojang(false).await;
    let fx = fixture("1.0");
    publish(fx.store(), &options(&fx, &mojang)).await.unwrap();
    let manifest = fx.manifest("alpha");
    assert_eq!(manifest.assets.unwrap().index_id, "old");
    assert_eq!(manifest.minecraft_version.as_deref(), Some("1.0"));
    // The version is found by its id; no other version JSON is read.
    assert_eq!(mojang.hits_for("/v/1.0.json"), 1);
    assert_eq!(mojang.hits_for("/v/1.7.10.json"), 0);
}

#[tokio::test]
async fn two_versions_with_one_index_share_one_asset_list() {
    let mojang = fake_mojang(false).await;
    let fx = Fixture::new();
    fx.write("alpha/profile.toml", profile_toml("1.7.10").as_bytes());
    fx.write("beta/profile.toml", profile_toml("1.7.2").as_bytes());
    publish(fx.store(), &options(&fx, &mojang)).await.unwrap();

    let (alpha, beta) = (fx.manifest("alpha"), fx.manifest("beta"));
    assert_eq!(alpha.minecraft_version.as_deref(), Some("1.7.10"));
    assert_eq!(beta.minecraft_version.as_deref(), Some("1.7.2"));
    assert_eq!(alpha.assets.as_ref().unwrap().index_id, "5");
    assert_eq!(alpha.assets, beta.assets);
    assert_eq!(mojang.hits_for("/indexes/5.json"), 1);
    for digit in ['a', 'b', 'c'] {
        let hash = sha(digit);
        assert_eq!(mojang.hits_for(&format!("/res/{}/{hash}", &hash[..2])), 1);
    }
}

#[tokio::test]
async fn an_unknown_version_is_an_error() {
    let mojang = fake_mojang(false).await;
    let fx = fixture("nope");
    let err = publish(fx.store(), &options(&fx, &mojang))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, PublishError::MinecraftVersionNotFound(id) if id == "nope"),
        "{err}"
    );
    assert!(!fx.storage.join("profiles").exists());
}

#[tokio::test]
async fn a_version_without_an_asset_index_is_an_error() {
    let mojang = fake_mojang(false).await;
    let fx = fixture("broken");
    let err = publish(fx.store(), &options(&fx, &mojang))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, PublishError::NoAssetIndex(id) if id == "broken"),
        "{err}"
    );
    assert!(!fx.storage.join("profiles").exists());
}

#[tokio::test]
async fn a_wrong_object_size_is_an_error() {
    let mojang = fake_mojang(true).await;
    let fx = fixture("1.7.10");
    let err = publish(fx.store(), &options(&fx, &mojang))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, PublishError::AssetSize { sha1, .. } if *sha1 == sha('a')),
        "{err}"
    );
    assert!(!fx.storage.join("profiles").exists());
}

type Received = Arc<Mutex<Vec<serde_json::Value>>>;

/// A webhook that records JSON bodies and answers with `status`.
async fn spawn_webhook(status: StatusCode) -> (Url, Received) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/hook", listener.local_addr().unwrap())).unwrap();
    let received = Received::default();
    async fn hook(
        State((status, received)): State<(StatusCode, Received)>,
        body: Bytes,
    ) -> StatusCode {
        received
            .lock()
            .unwrap()
            .push(serde_json::from_slice(&body).unwrap());
        status
    }
    let app = Router::new()
        .route("/hook", post(hook))
        .with_state((status, received.clone()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, received)
}

#[tokio::test]
async fn the_webhook_receives_the_published_profiles() {
    let (url, received) = spawn_webhook(StatusCode::OK).await;
    let fx = Fixture::new();
    let mut options = fx.options();
    options.webhook = Some(url);
    publish(fx.store(), &options).await.unwrap();
    // A second, unchanged run reports `changed: false`.
    publish(fx.store(), &options).await.unwrap();

    let received = received.lock().unwrap();
    assert_eq!(received.len(), 2);
    assert_eq!(
        received[0],
        serde_json::json!({"profiles": [
            {"id": "alpha", "sequence": 1, "changed": true, "test": false},
            {"id": "beta", "sequence": 1, "changed": true, "test": false},
        ]})
    );
    assert_eq!(
        received[1],
        serde_json::json!({"profiles": [
            {"id": "alpha", "sequence": 1, "changed": false, "test": false},
            {"id": "beta", "sequence": 1, "changed": false, "test": false},
        ]})
    );
}

#[tokio::test]
async fn the_webhook_reports_test_profiles() {
    let (url, received) = spawn_webhook(StatusCode::OK).await;
    let fx = Fixture::new();
    let beta = fx.path("beta/profile.toml");
    let text = fs::read_to_string(&beta).unwrap();
    fs::write(&beta, format!("test = true\n{text}")).unwrap();
    let mut options = fx.options();
    options.webhook = Some(url);
    publish(fx.store(), &options).await.unwrap();

    assert_eq!(
        received.lock().unwrap()[0],
        serde_json::json!({"profiles": [
            {"id": "alpha", "sequence": 1, "changed": true, "test": false},
            {"id": "beta", "sequence": 1, "changed": true, "test": true},
        ]})
    );
}

#[tokio::test]
async fn a_failing_webhook_is_an_error_after_the_refs_are_switched() {
    let (url, received) = spawn_webhook(StatusCode::INTERNAL_SERVER_ERROR).await;
    let fx = Fixture::new();
    let mut options = fx.options();
    options.webhook = Some(url);
    let err = publish(fx.store(), &options).await.unwrap_err();
    assert!(matches!(err, PublishError::Webhook(_)), "{err}");
    assert_eq!(received.lock().unwrap().len(), 1);

    // The refs are in place and valid.
    for id in ["alpha", "beta"] {
        fx.signed_ref(id)
            .open(&fx.manifest_bytes(id), &[key().public_key()])
            .unwrap();
        assert_eq!(fx.manifest(id).profile, profile_id(id));
    }
}

#[test]
fn the_default_mojang_urls_are_the_real_servers() {
    let urls = MojangUrls::default();
    assert_eq!(
        urls.version_manifest.as_str(),
        "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
    );
    assert_eq!(
        urls.resources.as_str(),
        "https://resources.download.minecraft.net/"
    );
}
