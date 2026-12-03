//! Play end to end against `serve --memory`'s backend, with a stub `java`: a
//! shell script that records its arguments in its working directory.
#![cfg(unix)]
// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE, HOST};
use axum::http::{Method, Response, StatusCode, Uri};
use equil_api::client::{ApiClient, ClientError};
use equil_api::wire::ProfileInfo;
use equil_core::accounts::{Accounts, ActiveAccount, MemoryStore};
use equil_core::alt::AltWarning;
use equil_core::cancel::CancelToken;
use equil_core::config::CoreConfig;
use equil_core::data_dir::Layout;
use equil_core::download::Progress;
use equil_core::game::{GameEvent, GameOutputLine, OutputStream};
use equil_core::game_log::GameLog;
use equil_core::hooks::{LaunchHook, LaunchInfo};
use equil_core::instance::{
    Instance, InstanceError, PlayEvents, PlayOutcome, PlayPhase, PlayRequest,
};
use equil_core::launch::CommandSpec;
use equil_core::locks::{lock_named, lock_sync, try_lock_play};
use equil_core::sync::{SyncError, SyncReport};
use equil_format::paths::ProfileId;
use equil_format::platform::Platform;
use equil_format::sign::SecretKey;
use equil_publisher::publish::{MojangUrls, PublishOptions, publish};
use equil_publisher::serve::{RunningServer, ServeOptions};
use equil_publisher::storage::open_store;
use support::{
    FixtureRepo, PROFILE, STUB_JAVA, log_in, runtime_dir, signing_key, start_backend, stub_repo,
};
use tempfile::TempDir;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use url::Url;

struct ProxyState {
    target: Url,
    http: reqwest::Client,
    session_ids: Mutex<Vec<String>>,
    /// How long `/auth/refresh` answers are held back after the backend
    /// processed them.
    refresh_delay: Mutex<Duration>,
    /// How long session revoke answers are held back after the backend
    /// processed them.
    revoke_delay: Mutex<Duration>,
    /// When the proxy released the last revoke answer.
    revoke_answered_at: Mutex<Option<SystemTime>>,
    /// How many `/auth/refresh` calls the backend has processed.
    refreshes: AtomicUsize,
    /// While set, `/profiles` requests wait; then they answer 500.
    profiles_held: AtomicBool,
    /// How many `/profiles` requests the proxy has received while holding them.
    profiles_requests: AtomicUsize,
}

/// A transparent proxy in front of the backend that notes the ids of the
/// sessions it creates; the core does not hand the id out.
struct Proxy {
    url: Url,
    state: Arc<ProxyState>,
    task: JoinHandle<()>,
}

impl Proxy {
    async fn start(target: Url) -> Self {
        let state = Arc::new(ProxyState {
            target,
            http: reqwest::Client::new(),
            session_ids: Mutex::new(Vec::new()),
            refresh_delay: Mutex::new(Duration::ZERO),
            revoke_delay: Mutex::new(Duration::ZERO),
            revoke_answered_at: Mutex::new(None),
            refreshes: AtomicUsize::new(0),
            profiles_held: AtomicBool::new(false),
            profiles_requests: AtomicUsize::new(0),
        });
        let app = Router::new()
            .fallback(forward)
            .with_state(Arc::clone(&state));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self { url, state, task }
    }

    fn session_ids(&self) -> Vec<String> {
        self.state.session_ids.lock().unwrap().clone()
    }

    fn hold_refresh_answers(&self, delay: Duration) {
        *self.state.refresh_delay.lock().unwrap() = delay;
    }

    fn hold_revoke_answers(&self, delay: Duration) {
        *self.state.revoke_delay.lock().unwrap() = delay;
    }

    fn revoke_answered_at(&self) -> Option<SystemTime> {
        *self.state.revoke_answered_at.lock().unwrap()
    }

    fn refreshes(&self) -> usize {
        self.state.refreshes.load(Ordering::SeqCst)
    }

    /// Holds every `/profiles` request, then fails it with 500 once
    /// released.
    fn hold_profiles_then_fail(&self) {
        self.state.profiles_held.store(true, Ordering::SeqCst);
    }

    fn release_profiles(&self) {
        self.state.profiles_held.store(false, Ordering::SeqCst);
    }

    fn profiles_requests(&self) -> usize {
        self.state.profiles_requests.load(Ordering::SeqCst)
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn forward(State(state): State<Arc<ProxyState>>, request: Request) -> Response<Body> {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    if parts.uri.path() == "/profiles" && state.profiles_held.load(Ordering::SeqCst) {
        state.profiles_requests.fetch_add(1, Ordering::SeqCst);
        while state.profiles_held.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        return Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::empty())
            .unwrap();
    }
    let target = state
        .target
        .join(
            parts
                .uri
                .path_and_query()
                .unwrap()
                .as_str()
                .trim_start_matches('/'),
        )
        .unwrap();
    let mut forwarded = state.http.request(parts.method.clone(), target).body(body);
    for (name, value) in &parts.headers {
        if name != HOST && name != CONTENT_LENGTH {
            forwarded = forwarded.header(name, value);
        }
    }
    let answer = forwarded.send().await.unwrap();
    if parts.uri.path() == "/auth/refresh" {
        state.refreshes.fetch_add(1, Ordering::SeqCst);
        let delay = *state.refresh_delay.lock().unwrap();
        tokio::time::sleep(delay).await;
    }
    if parts.method == Method::DELETE && parts.uri.path().starts_with("/sessions/") {
        let delay = *state.revoke_delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        *state.revoke_answered_at.lock().unwrap() = Some(SystemTime::now());
    }
    let status = answer.status();
    let content_type = answer.headers().get(CONTENT_TYPE).cloned();
    let bytes = answer.bytes().await.unwrap();
    if parts.method == Method::POST && parts.uri.path() == "/sessions" {
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let id = json["id"].as_str().unwrap().to_owned();
        state.session_ids.lock().unwrap().push(id);
    }
    let mut response = Response::builder().status(status);
    if let Some(content_type) = content_type {
        response = response.header(CONTENT_TYPE, content_type);
    }
    response.body(Body::from(bytes)).unwrap()
}

async fn publish_repo(
    repo: &FixtureRepo,
    key: &SecretKey,
    mojang: Option<&MojangUrls>,
    storage: &TempDir,
) {
    let store = open_store(storage.path().to_str().unwrap()).unwrap();
    let mut options = PublishOptions::new(repo.root.clone(), key.clone());
    if let Some(mojang) = mojang {
        options.mojang = mojang.clone();
    }
    publish(store, &options).await.unwrap();
}

/// A local stand-in for Mojang: the version manifest `1.8` with the asset
/// index `5` and the objects, which map to resources.
async fn fake_mojang() -> MojangUrls {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let url = |path: &str| base.join(path).unwrap().to_string();
    let mut routes: HashMap<String, Vec<u8>> = HashMap::new();
    routes.insert(
        "/manifest.json".into(),
        format!(
            r#"{{"versions":[{{"id":"1.8","type":"release","url":"{}"}}]}}"#,
            url("v/1.8.json")
        )
        .into_bytes(),
    );
    routes.insert(
        "/v/1.8.json".into(),
        format!(
            r#"{{"assetIndex":{{"id":"5","url":"{}"}}}}"#,
            url("indexes/5.json")
        )
        .into_bytes(),
    );
    let mut objects = Vec::new();
    for (name, sha1, content) in MOJANG_ASSETS {
        objects.push(format!(
            r#""{name}":{{"hash":"{sha1}","size":{}}}"#,
            content.len()
        ));
        routes.insert(
            format!("/res/{}/{sha1}", &sha1[..2]),
            content.as_bytes().to_vec(),
        );
    }
    routes.insert(
        "/indexes/5.json".into(),
        format!(
            r#"{{"map_to_resources":true,"objects":{{{}}}}}"#,
            objects.join(",")
        )
        .into_bytes(),
    );
    let routes = Arc::new(routes);
    let app = Router::new()
        .fallback(
            |State(routes): State<Arc<HashMap<String, Vec<u8>>>>, uri: Uri| async move {
                match routes.get(uri.path()) {
                    Some(body) => (StatusCode::OK, body.clone()),
                    None => (StatusCode::NOT_FOUND, Vec::new()),
                }
            },
        )
        .with_state(routes);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    MojangUrls {
        version_manifest: base.join("manifest.json").unwrap(),
        resources: base.join("res/").unwrap(),
    }
}

/// Name, fake sha1 and content of the assets of the fake Mojang.
const MOJANG_ASSETS: [(&str, &str, &str); 2] = [
    (
        "icons/icon.png",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "icon bytes",
    ),
    (
        "minecraft/lang/en_US.lang",
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "lang bytes",
    ),
];

struct Env {
    // Kept alive for the server's storage and the player's data directory.
    storage: TempDir,
    repo: FixtureRepo,
    key: SecretKey,
    mojang: Option<MojangUrls>,
    data: TempDir,
    server: RunningServer,
    proxy: Proxy,
    api: ApiClient,
    accounts: Accounts,
    config: CoreConfig,
}

impl Env {
    async fn new() -> Self {
        Self::with_profile(PROFILE).await
    }

    async fn with_profile(profile: &str) -> Self {
        Self::with_mojang(profile, None).await
    }

    /// `mojang` is where every publish of this env fetches the assets from;
    /// without it the default URLs are used, which a profile without a
    /// `minecraft_version` never contacts.
    async fn with_mojang(profile: &str, mojang: Option<MojangUrls>) -> Self {
        Self::build(profile, mojang, false, |_| ()).await
    }

    /// `main` is a test server that only Steve sees; its ref keys live 1 s.
    async fn test_server() -> Self {
        let profile = format!("test = true\n{PROFILE}");
        Self::build(&profile, None, false, |options| {
            options.testers = ["Steve".to_owned()].into();
            options.ref_key_ttl = Duration::from_secs(1);
        })
        .await
    }

    /// Two profiles, `main` and `second`, on the same runtime `java17`.
    async fn two_profiles() -> Self {
        Self::build(PROFILE, None, true, |_| ()).await
    }

    async fn build(
        profile: &str,
        mojang: Option<MojangUrls>,
        second: bool,
        adjust: impl FnOnce(&mut ServeOptions),
    ) -> Self {
        let repo = stub_repo(profile);
        if second {
            repo.write("second/profile.toml", profile.as_bytes());
            repo.write("second/client/libraries/lib.jar", b"library");
        }
        let storage = tempfile::tempdir().unwrap();
        let key = signing_key();
        publish_repo(&repo, &key, mojang.as_ref(), &storage).await;
        // Sessions live 3 s, so they are extended every second.
        let (server, api) = start_backend(&storage, |o| {
            o.session_ttl = Duration::from_secs(3);
            adjust(o);
        })
        .await;
        let proxy = Proxy::start(server.base_url.clone()).await;
        let data = tempfile::tempdir().unwrap();
        // The accounts go through the proxy too, to hold back refreshes.
        let accounts = Accounts::new(
            ApiClient::new(proxy.url.clone()).unwrap(),
            data.path().to_owned(),
            Arc::new(MemoryStore::new()),
            3,
        );
        let config = CoreConfig::new("demo".to_owned(), proxy.url.clone(), vec![key.public_key()]);
        Self {
            storage,
            repo,
            key,
            mojang,
            data,
            server,
            proxy,
            api,
            accounts,
            config,
        }
    }

    /// Publishes the repo again, e.g. after a file of it changed.
    async fn republish(&self) {
        publish_repo(&self.repo, &self.key, self.mojang.as_ref(), &self.storage).await;
    }

    fn instance(&self) -> Instance {
        let platform = Platform::current().unwrap();
        Instance::open(self.config.clone(), Layout::new(self.data.path()), platform).unwrap()
    }

    fn game_dir(&self) -> PathBuf {
        self.data.path().join("clients/main")
    }

    fn java_dir(&self) -> PathBuf {
        self.data.path().join("java")
    }

    fn modules(&self) -> PathBuf {
        self.java_dir().join(runtime_dir()).join("lib/modules")
    }

    /// Publishes a changed Java runtime file.
    async fn republish_java(&self, content: &[u8]) {
        self.repo
            .write(&format!("{}/lib/modules", runtime_dir()), content);
        self.republish().await;
    }

    /// Makes the stub keep running until `stop` is written to the game dir.
    fn set_wait_mode(&self) {
        fs::create_dir_all(self.game_dir()).unwrap();
        fs::write(self.game_dir().join("wait"), b"").unwrap();
    }

    async fn log_in(&self, username: &str) -> ActiveAccount {
        log_in(&self.accounts, username).await
    }

    async fn profile(&self, account: &ActiveAccount) -> ProfileInfo {
        let token = account.access_token().await.unwrap();
        let mut profiles = self.api.profiles(&token).await.unwrap();
        assert_eq!(profiles.len(), 1);
        profiles.remove(0)
    }

    /// The profile `id` among several.
    async fn profile_by_id(&self, account: &ActiveAccount, id: &str) -> ProfileInfo {
        let token = account.access_token().await.unwrap();
        let profiles = self.api.profiles(&token).await.unwrap();
        profiles.into_iter().find(|p| p.id == id).unwrap()
    }
}

fn request(profile: &ProfileInfo) -> PlayRequest {
    PlayRequest {
        profile_id: profile.id.clone(),
        mods: BTreeMap::new(),
        max_memory_mib: 512,
    }
}

fn events() -> PlayEvents {
    PlayEvents {
        progress: watch::channel(Progress::default()).0,
        phase: watch::channel(PlayPhase::default()).0,
        cancel: CancelToken::new(),
        log: None,
        stop: CancelToken::new(),
        alt_warnings: None,
    }
}

type PlayHandle = JoinHandle<Result<PlayOutcome, InstanceError>>;

fn spawn_play(
    instance: &Arc<Instance>,
    account: &ActiveAccount,
    profile: &ProfileInfo,
) -> PlayHandle {
    let instance = Arc::clone(instance);
    let account = account.clone();
    let request = request(profile);
    tokio::spawn(async move { instance.play(&account, request, events()).await })
}

fn spawn_play_with(
    instance: &Arc<Instance>,
    account: &ActiveAccount,
    profile: &ProfileInfo,
    events: PlayEvents,
) -> PlayHandle {
    let instance = Arc::clone(instance);
    let account = account.clone();
    let request = request(profile);
    tokio::spawn(async move { instance.play(&account, request, events).await })
}

/// The kept console lines that are launcher events.
fn console_events(log: &GameLog) -> Vec<GameEvent> {
    log.lines()
        .iter()
        .filter_map(|l| match l.stream {
            OutputStream::Event(event) => Some(event),
            _ => None,
        })
        .collect()
}

/// A revoked session is gone: extending it finds nothing.
async fn assert_session_revoked(env: &Env, account: &ActiveAccount) {
    let ids = env.proxy.session_ids();
    assert_eq!(ids.len(), 1);
    let token = account.access_token().await.unwrap();
    let err = env.api.extend_session(&token, &ids[0]).await.unwrap_err();
    assert!(
        matches!(err, ClientError::Api { status: 404, .. }),
        "{err:?}"
    );
}

async fn wait_for(path: &Path) {
    for _ in 0..500 {
        if path.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{} did not appear", path.display());
}

fn args_of(env: &Env) -> Vec<String> {
    fs::read_to_string(env.game_dir().join("args.txt"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn play_runs_the_game_and_ends_the_session() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = env.instance();

    let log = GameLog::new();
    let with_output = PlayEvents {
        log: Some(log.clone()),
        ..events()
    };
    let outcome = instance
        .play(&steve, request(&profile), with_output)
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(outcome.exit.tampered, None);
    assert!(outcome.exit.session_ok);
    assert!(outcome.sync.downloaded > 0);

    let auth_url = env.server.base_url.join("yggdrasil").unwrap();
    let args = args_of(&env);
    assert_eq!(
        args[..6],
        [
            "-Xmx512M".to_owned(),
            format!("-Dauth={auth_url}"),
            "net.minecraft.Main".to_owned(),
            "--username".to_owned(),
            "Steve".to_owned(),
            "--accessToken".to_owned(),
        ]
    );
    assert_eq!(args.len(), 7);
    assert!(args[6].starts_with("g-"), "{}", args[6]);

    let lines = log.lines();
    let line = |stream, text: &str| GameOutputLine {
        stream,
        line: text.to_owned(),
    };
    assert!(lines.contains(&line(OutputStream::Stdout, "out-line")));
    assert!(lines.contains(&line(OutputStream::Stderr, "err-line")));
    assert!(!outcome.exit.stopped);
    // The console starts with `Started` and ends with `Exited`.
    let [
        GameEvent::Started { at: started },
        GameEvent::Exited { at: exited, .. },
    ] = console_events(&log)[..]
    else {
        panic!("unexpected events {:?}", console_events(&log));
    };
    assert!(exited >= started);
    assert_eq!(
        lines.first().map(|l| l.stream),
        Some(OutputStream::Event(GameEvent::Started { at: started }))
    );
    assert_eq!(
        lines.last(),
        Some(&GameOutputLine {
            stream: OutputStream::Event(GameEvent::Exited {
                at: exited,
                code: Some(0),
                stopped: false,
                tampered: false,
            }),
            line: String::new(),
        })
    );

    // The session is revoked: extending it now finds nothing.
    let ids = env.proxy.session_ids();
    assert_eq!(ids.len(), 1);
    let token = steve.access_token().await.unwrap();
    let err = env.api.extend_session(&token, &ids[0]).await.unwrap_err();
    assert!(
        matches!(err, ClientError::Api { status: 404, .. }),
        "{err:?}"
    );

    // Nothing changed, so the next Play only looks for missing files.
    let again = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(again.sync.hashed, 0);
    assert_eq!(again.sync.downloaded, 0);
    assert_eq!(again.exit.code, Some(0));
}

#[tokio::test]
async fn play_waits_briefly_for_a_play_lock_being_released() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = env.instance();

    let held = try_lock_play(
        &Layout::new(env.data.path()),
        &ProfileId::new(&profile.id).unwrap(),
        steve.info().uuid,
    )
    .await
    .unwrap();
    assert!(held.is_some());
    let play = instance.play(&steve, request(&profile), events());
    let mut play = std::pin::pin!(play);
    // The first poll gets as far as the first try for the play lock, which
    // fails while `held` is held. No clock decides the order.
    tokio::select! {
        biased;
        _ = &mut play => panic!("Play must wait for the play lock"),
        () = std::future::ready(()) => {}
    }
    drop(held);
    let outcome = play.await.unwrap();
    assert_eq!(outcome.exit.code, Some(0));
}

#[tokio::test]
async fn switching_accounts_does_not_end_a_running_game() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let alex = env.log_in("Alex").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let instance = Arc::new(env.instance());
    let play = spawn_play(&instance, &steve, &profile);
    wait_for(&env.game_dir().join("started")).await;

    env.accounts.activate(alex.info().uuid).await.unwrap();
    // Longer than the 3 s session lifetime: only extends keep it alive.
    tokio::time::sleep(Duration::from_secs(4)).await;
    fs::write(env.game_dir().join("stop"), b"").unwrap();

    let outcome = play.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert!(outcome.exit.session_ok);
}

#[tokio::test]
async fn editing_a_strict_file_kills_the_game_and_the_next_play_restores_it() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let instance = Arc::new(env.instance());
    let play = spawn_play(&instance, &steve, &profile);
    wait_for(&env.game_dir().join("started")).await;

    let lib = env.game_dir().join("libraries/lib.jar");
    fs::write(&lib, b"patched").unwrap();

    let outcome = play.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, None, "the game must be killed");
    let tampered = outcome.exit.tampered.unwrap();
    assert!(tampered.ends_with("libraries/lib.jar"), "{tampered:?}");
    assert!(outcome.exit.session_ok);

    fs::remove_file(env.game_dir().join("wait")).unwrap();
    let again = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert!(again.sync.hashed > 0);
    assert_eq!(again.sync.downloaded, 1);
    assert_eq!(fs::read(&lib).unwrap(), b"library");
    assert_eq!(again.exit.tampered, None);
    assert_eq!(again.exit.code, Some(0));
}

#[tokio::test]
async fn the_exit_is_stamped_before_the_session_is_revoked() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    env.proxy.hold_revoke_answers(Duration::from_millis(600));

    let log = GameLog::new();
    let outcome = env
        .instance()
        .play(
            &steve,
            request(&profile),
            PlayEvents {
                log: Some(log.clone()),
                ..events()
            },
        )
        .await
        .unwrap();
    assert!(outcome.exit.session_ok);
    let [_, GameEvent::Exited { at: exited, .. }] = console_events(&log)[..] else {
        panic!("unexpected events {:?}", console_events(&log));
    };
    let revoked = env.proxy.revoke_answered_at().unwrap();
    // The revoke's wait is no part of the game's run.
    assert!(
        revoked.duration_since(exited).unwrap() >= Duration::from_millis(400),
        "exited {exited:?}, revoked {revoked:?}"
    );
}

#[tokio::test]
async fn a_stop_kills_a_running_game_and_revokes_its_session() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let instance = Arc::new(env.instance());
    let stop = CancelToken::new();
    let play = spawn_play_with(
        &instance,
        &steve,
        &profile,
        PlayEvents {
            stop: stop.clone(),
            ..events()
        },
    );
    wait_for(&env.game_dir().join("started")).await;
    stop.cancel();

    let outcome = play.await.unwrap().unwrap();
    assert!(outcome.exit.stopped);
    assert_eq!(outcome.exit.code, None, "the game must be killed");
    assert_eq!(outcome.exit.tampered, None);
    assert!(outcome.exit.session_ok);
    assert_session_revoked(&env, &steve).await;
}

#[tokio::test]
async fn a_stop_set_before_the_spawn_kills_the_game_at_once() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let stop = CancelToken::new();
    stop.cancel();
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        env.instance()
            .play(&steve, request(&profile), PlayEvents { stop, ..events() }),
    )
    .await
    .expect("the game must not run for its 20 s")
    .unwrap();
    assert!(outcome.exit.stopped);
    assert_eq!(outcome.exit.code, None);
    assert!(outcome.exit.session_ok);
    assert_session_revoked(&env, &steve).await;
}

#[tokio::test]
async fn the_console_of_a_stopped_game_ends_with_a_stopped_exit() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let instance = Arc::new(env.instance());
    let (log, stop) = (GameLog::new(), CancelToken::new());
    let play = spawn_play_with(
        &instance,
        &steve,
        &profile,
        PlayEvents {
            log: Some(log.clone()),
            stop: stop.clone(),
            ..events()
        },
    );
    wait_for(&env.game_dir().join("started")).await;
    stop.cancel();
    let outcome = play.await.unwrap().unwrap();
    assert!(outcome.exit.stopped);

    let lines = log.lines();
    let Some(OutputStream::Event(GameEvent::Started { at: started })) =
        lines.first().map(|l| l.stream)
    else {
        panic!("the console must start with Started: {lines:?}");
    };
    let Some(OutputStream::Event(GameEvent::Exited {
        at: exited,
        code,
        stopped,
        tampered,
    })) = lines.last().map(|l| l.stream)
    else {
        panic!("the console must end with Exited: {lines:?}");
    };
    assert!(exited >= started);
    assert_eq!((code, stopped, tampered), (None, true, false));
    // The game's lines are kept exactly as printed, in between.
    let game_lines: Vec<_> = lines[1..lines.len() - 1].iter().collect();
    let line = |stream, text: &str| GameOutputLine {
        stream,
        line: text.to_owned(),
    };
    assert_eq!(game_lines.len(), 2, "{game_lines:?}");
    assert!(game_lines.contains(&&line(OutputStream::Stdout, "out-line")));
    assert!(game_lines.contains(&&line(OutputStream::Stderr, "err-line")));
}

#[tokio::test]
async fn the_exit_event_of_a_tampered_game_says_so() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let instance = Arc::new(env.instance());
    let log = GameLog::new();
    let play = spawn_play_with(
        &instance,
        &steve,
        &profile,
        PlayEvents {
            log: Some(log.clone()),
            ..events()
        },
    );
    wait_for(&env.game_dir().join("started")).await;
    fs::write(env.game_dir().join("libraries/lib.jar"), b"patched").unwrap();
    let outcome = play.await.unwrap().unwrap();
    assert!(outcome.exit.tampered.is_some());
    assert!(!outcome.exit.stopped);

    let events = console_events(&log);
    assert!(
        matches!(
            events.last(),
            Some(GameEvent::Exited {
                code: None,
                stopped: false,
                tampered: true,
                ..
            })
        ),
        "{events:?}"
    );
}

#[tokio::test]
async fn the_same_account_cannot_play_a_profile_twice() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let instance = Arc::new(env.instance());
    let play = spawn_play(&instance, &steve, &profile);
    wait_for(&env.game_dir().join("started")).await;
    let before = snapshot(&env.game_dir());

    let err = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap_err();
    assert!(matches!(err, InstanceError::AlreadyPlaying), "{err:?}");
    let other = env.instance();
    let err = other
        .play(&steve, request(&profile), events())
        .await
        .unwrap_err();
    assert!(matches!(err, InstanceError::AlreadyPlaying), "{err:?}");
    assert_eq!(snapshot(&env.game_dir()), before);
    assert_eq!(alt_dir(&env), None);

    fs::write(env.game_dir().join("stop"), b"").unwrap();
    assert!(play.await.unwrap().unwrap().exit.session_ok);

    fs::remove_file(env.game_dir().join("wait")).unwrap();
    let again = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(again.exit.code, Some(0));
}

#[tokio::test]
async fn one_launcher_runs_several_games() {
    let env = Env::two_profiles().await;
    let steve = env.log_in("Steve").await;
    let alex = env.log_in("Alex").await;
    let main = env.profile_by_id(&steve, "main").await;
    let second = env.profile_by_id(&steve, "second").await;
    env.set_wait_mode();
    let second_dir = env.data.path().join("clients/second");
    fs::create_dir_all(&second_dir).unwrap();
    fs::write(second_dir.join("wait"), b"").unwrap();

    let instance = Arc::new(env.instance());
    let steve_main = spawn_play(&instance, &steve, &main);
    wait_for(&env.game_dir().join("started")).await;
    let alex_main = spawn_play(&instance, &alex, &main);
    let alt = wait_for_alt_of(&env, "Alex").await;
    let steve_second = spawn_play(&instance, &steve, &second);
    wait_for(&second_dir.join("started")).await;

    // All three games run at the same time.
    assert!(!steve_main.is_finished());
    assert!(!alex_main.is_finished());
    assert!(!steve_second.is_finished());

    fs::write(alt.join("stop"), b"").unwrap();
    fs::write(second_dir.join("stop"), b"").unwrap();
    fs::write(env.game_dir().join("stop"), b"").unwrap();
    for play in [steve_main, alex_main, steve_second] {
        let outcome = play.await.unwrap().unwrap();
        assert_eq!(outcome.exit.code, Some(0));
        assert!(outcome.exit.session_ok);
    }
    assert_eq!(alt_dir(&env), None);
}

/// Every file under `dir` as relative path and content.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in walkdir::WalkDir::new(dir) {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let rel = entry.path().strip_prefix(dir).unwrap();
            out.insert(
                rel.to_string_lossy().into_owned(),
                fs::read(entry.path()).unwrap(),
            );
        }
    }
    out
}

/// The only alt copy directory under `alts/`.
fn alt_dir(env: &Env) -> Option<PathBuf> {
    let alts = env.data.path().join("alts");
    let mut dirs: Vec<_> = fs::read_dir(alts)
        .ok()?
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    assert!(dirs.len() <= 1, "{dirs:?}");
    dirs.pop()
}

#[tokio::test]
async fn a_second_account_in_another_instance_plays_in_an_alt_copy() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let alex = env.log_in("Alex").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let first = Arc::new(env.instance());
    let play = spawn_play(&first, &steve, &profile);
    wait_for(&env.game_dir().join("started")).await;
    let real_before = snapshot(&env.game_dir());

    let second = Arc::new(env.instance());
    let (warnings_tx, mut warnings_rx) = tokio::sync::mpsc::unbounded_channel();
    let alt_play = spawn_play_with(
        &second,
        &alex,
        &profile,
        PlayEvents {
            alt_warnings: Some(warnings_tx),
            ..events()
        },
    );
    // The copy starts with the real args.txt (Steve); wait for Alex's.
    let alt = wait_for_alt_of(&env, "Alex").await;
    assert!(
        alt.join("config")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink(),
        "config is linked"
    );
    // The real game still runs for Steve.
    assert!(
        fs::read_to_string(env.game_dir().join("args.txt"))
            .unwrap()
            .lines()
            .any(|l| l == "Steve")
    );

    fs::write(alt.join("stop"), b"").unwrap();
    let outcome = alt_play.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert!(outcome.exit.session_ok);
    assert!(outcome.alt_warnings.is_empty());
    // Links work here, so the channel got nothing and is closed by now.
    assert_eq!(warnings_rx.recv().await, None);
    // The manifest is what the real client has: nothing is synced.
    assert_eq!(outcome.sync, SyncReport::default());

    assert!(!alt.exists(), "the copy is deleted after the game");
    assert_eq!(alt_dir(&env), None);
    assert!(
        !env.data
            .path()
            .join("alts")
            .read_dir()
            .unwrap()
            .any(|_| true)
    );
    assert_eq!(snapshot(&env.game_dir()), real_before);

    fs::write(env.game_dir().join("stop"), b"").unwrap();
    let first_outcome = play.await.unwrap().unwrap();
    assert!(first_outcome.alt_warnings.is_empty());
    assert!(first_outcome.exit.session_ok);
}

#[tokio::test]
async fn an_alt_copy_without_links_warns_while_its_game_runs() {
    let profile = format!("linked = [\"config\"]\n{PROFILE}");
    let env = Env::with_profile(&profile).await;
    let steve = env.log_in("Steve").await;
    let alex = env.log_in("Alex").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let first = Arc::new(env.instance());
    let play = spawn_play(&first, &steve, &profile);
    wait_for(&env.game_dir().join("started")).await;

    let second = Arc::new(env.instance().copy_linked_folders());
    let (warnings_tx, mut warnings_rx) = tokio::sync::mpsc::unbounded_channel();
    let alt_play = spawn_play_with(
        &second,
        &alex,
        &profile,
        PlayEvents {
            alt_warnings: Some(warnings_tx),
            ..events()
        },
    );
    let alt = wait_for_alt_of(&env, "Alex").await;
    // The game runs, and the warning is already on the channel.
    assert!(!alt_play.is_finished());
    assert_eq!(warnings_rx.try_recv(), Ok(AltWarning::LinksUnsupported));
    // The folder was copied, not linked.
    let config = alt.join("config").symlink_metadata().unwrap();
    assert!(config.is_dir() && !config.file_type().is_symlink());

    fs::write(alt.join("stop"), b"").unwrap();
    let outcome = alt_play.await.unwrap().unwrap();
    assert_eq!(outcome.alt_warnings, [AltWarning::LinksUnsupported]);
    assert_eq!(warnings_rx.recv().await, None);

    fs::write(env.game_dir().join("stop"), b"").unwrap();
    play.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_republish_gives_a_running_game_an_alt_copy_of_its_old_files() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let alex = env.log_in("Alex").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let first = Arc::new(env.instance());
    let play = spawn_play(&first, &steve, &profile);
    wait_for(&env.game_dir().join("started")).await;
    let real_before = snapshot(&env.game_dir());

    // The admin publishes a new library while Steve plays.
    env.repo
        .write("main/client/libraries/lib.jar", b"library v2");
    env.republish().await;

    // Alex asks for a mod group the manifest does not have: it is ignored.
    let second = Arc::new(env.instance());
    let alex_request = PlayRequest {
        mods: BTreeMap::from([("other".to_owned(), true)]),
        ..request(&profile)
    };
    let alt_play = {
        let second = Arc::clone(&second);
        let alex = alex.clone();
        tokio::spawn(async move { second.play(&alex, alex_request, events()).await })
    };
    let alt = wait_for_alt_of(&env, "Alex").await;
    // Nothing is synced into the copy: it has the old library.
    assert_eq!(fs::read(alt.join("libraries/lib.jar")).unwrap(), b"library");
    assert_eq!(snapshot(&env.game_dir()), real_before);

    fs::write(alt.join("stop"), b"").unwrap();
    let outcome = alt_play.await.unwrap().unwrap();
    assert_eq!(outcome.sync, SyncReport::default());
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(outcome.exit.tampered, None);
    assert!(outcome.exit.session_ok);
    assert_eq!(alt_dir(&env), None);
    assert_eq!(snapshot(&env.game_dir()), real_before);

    // Steve's game was not killed: it ends by itself.
    fs::write(env.game_dir().join("stop"), b"").unwrap();
    let outcome = play.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(outcome.exit.tampered, None);
    assert!(outcome.exit.session_ok);

    // Once nobody runs the profile, Alex plays in the real client, which is
    // synced to the new library.
    fs::remove_file(env.game_dir().join("wait")).unwrap();
    let outcome = second
        .play(&alex, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(outcome.sync.downloaded, 1);
    assert_eq!(
        fs::read(env.game_dir().join("libraries/lib.jar")).unwrap(),
        b"library v2"
    );
}

#[tokio::test]
async fn the_working_dir_is_created_before_the_game_starts() {
    let profile_toml = PROFILE.replace("[java]", "working_dir = \"run\"\n\n[java]");
    let env = Env::with_profile(&profile_toml).await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    assert!(!env.game_dir().join("run").exists());

    let outcome = env
        .instance()
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    // The stub records its arguments in its working directory.
    assert!(env.game_dir().join("run/args.txt").is_file());
}

#[tokio::test]
async fn strict_resources_keep_the_map_to_resources_copies() {
    let profile_toml = PROFILE.replace(
        "strict = [\"libraries\", \"mods\"]",
        "strict = [\"libraries\", \"mods\", \"resources\"]\nminecraft_version = \"1.8\"",
    );
    let env = Env::with_mojang(&profile_toml, Some(fake_mojang().await)).await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = env.instance();
    let resources = env.game_dir().join("resources");
    let check_copies = || {
        for (name, _, content) in MOJANG_ASSETS {
            assert_eq!(
                fs::read(resources.join(name)).unwrap(),
                content.as_bytes(),
                "{name}"
            );
        }
    };

    let first = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(first.exit.code, Some(0));
    assert_eq!(first.sync.deleted, 0);
    check_copies();

    let stray = resources.join("stray.txt");
    fs::write(&stray, b"stray").unwrap();
    let second = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(second.exit.code, Some(0));
    assert_eq!(second.sync.deleted, 1);
    assert!(!stray.exists());
    check_copies();
}

/// Waits until the alt copy's stub of `username` wrote its arguments.
async fn wait_for_alt_of(env: &Env, username: &str) -> PathBuf {
    let args_in_alt = || {
        alt_dir(env)
            .and_then(|dir| fs::read_to_string(dir.join("args.txt")).ok())
            .unwrap_or_default()
    };
    for _ in 0..500 {
        if args_in_alt().lines().any(|l| l == username) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        args_in_alt().lines().any(|l| l == username),
        "{}",
        args_in_alt()
    );
    alt_dir(env).unwrap()
}

#[tokio::test]
async fn a_runtime_used_by_another_profile_is_not_changed() {
    let env = Env::two_profiles().await;
    let steve = env.log_in("Steve").await;
    let alex = env.log_in("Alex").await;
    let main = env.profile_by_id(&steve, "main").await;
    let second = env.profile_by_id(&alex, "second").await;
    env.set_wait_mode();

    let first = Arc::new(env.instance());
    let play = spawn_play(&first, &steve, &main);
    wait_for(&env.game_dir().join("started")).await;

    // The same runtime, unchanged: both profiles play at the same time.
    let other = env.instance();
    let outcome = other.play(&alex, request(&second), events()).await.unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(outcome.exit.tampered, None);

    env.republish_java(b"java modules v2").await;
    let java_before = snapshot(&env.java_dir());
    let err = other
        .play(&alex, request(&second), events())
        .await
        .unwrap_err();
    assert!(
        matches!(err, InstanceError::Sync(SyncError::RuntimeBusy { .. })),
        "{err:?}"
    );
    assert_eq!(snapshot(&env.java_dir()), java_before);

    fs::write(env.game_dir().join("stop"), b"").unwrap();
    let outcome = play.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(outcome.exit.tampered, None);

    let outcome = other.play(&alex, request(&second), events()).await.unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(fs::read(env.modules()).unwrap(), b"java modules v2");
}

#[tokio::test]
async fn a_runtime_used_by_an_alt_copy_is_not_changed() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let alex = env.log_in("Alex").await;
    let profile = env.profile(&steve).await;
    env.set_wait_mode();

    let first = Arc::new(env.instance());
    let play = spawn_play(&first, &steve, &profile);
    wait_for(&env.game_dir().join("started")).await;
    let second = Arc::new(env.instance());
    let alt_play = spawn_play(&second, &alex, &profile);
    let alt = wait_for_alt_of(&env, "Alex").await;

    // Steve's game ends; only Alex's alt copy still uses the runtime.
    fs::write(env.game_dir().join("stop"), b"").unwrap();
    let outcome = play.await.unwrap().unwrap();
    assert_eq!(outcome.exit.tampered, None);

    env.republish_java(b"java modules v2").await;
    let java_before = snapshot(&env.java_dir());
    let err = first
        .play(&steve, request(&profile), events())
        .await
        .unwrap_err();
    assert!(
        matches!(err, InstanceError::Sync(SyncError::RuntimeBusy { .. })),
        "{err:?}"
    );
    assert_eq!(snapshot(&env.java_dir()), java_before);

    fs::write(alt.join("stop"), b"").unwrap();
    let outcome = alt_play.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(outcome.exit.tampered, None);
    assert_eq!(alt_dir(&env), None);

    let outcome = first
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert_eq!(fs::read(env.modules()).unwrap(), b"java modules v2");
}

const OTHER_EDITION_PROFILE: &str = r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]
strict = ["libraries"]

[java]
dir = "runtimes/other"
executable = "bin/java"
"#;

#[tokio::test]
async fn play_without_a_runtime_for_this_platform_shows_the_contacts() {
    let env = Env::with_profile(OTHER_EDITION_PROFILE).await;
    // The edition exists for another platform only.
    let other = Platform::ALL
        .into_iter()
        .find(|p| Some(*p) != Platform::current())
        .unwrap();
    env.repo.write(
        &format!("runtimes/other-{other}/bin/java"),
        STUB_JAVA.as_bytes(),
    );
    env.repo.write(
        "publisher.toml",
        br#"contacts = ["Discord: [our server](https://discord.gg/x)"]"#,
    );
    env.republish().await;

    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = env.instance();
    let err = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap_err();
    let current = Platform::current().unwrap();
    let InstanceError::NoJava {
        platform,
        ref contacts,
    } = err
    else {
        panic!("{err:?}");
    };
    assert_eq!(platform, current);
    assert_eq!(contacts.0, ["Discord: [our server](https://discord.gg/x)"]);
    assert_eq!(
        err.to_string(),
        format!(
            "this profile has no Java for {current}, contact the administrator: \
             Discord: our server (https://discord.gg/x)"
        )
    );
    // Nothing was synced and no session started.
    assert!(!env.game_dir().join("libraries/lib.jar").exists());
    assert!(env.proxy.session_ids().is_empty());

    // Once the platform's runtime is published, Play works.
    let runtime = format!("runtimes/other-{current}");
    env.repo
        .write(&format!("{runtime}/bin/java"), STUB_JAVA.as_bytes());
    env.repo.set_mode(&format!("{runtime}/bin/java"), 0o755);
    env.republish().await;
    let outcome = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert!(env.game_dir().join("libraries/lib.jar").exists());
}

#[tokio::test]
async fn play_without_a_java_section_has_no_contacts_in_the_message() {
    let env = Env::with_profile(
        r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]
strict = ["libraries"]
"#,
    )
    .await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let err = env
        .instance()
        .play(&steve, request(&profile), events())
        .await
        .unwrap_err();
    let InstanceError::NoJava { contacts, .. } = &err else {
        panic!("{err:?}");
    };
    assert!(contacts.is_empty());
    assert_eq!(
        err.to_string(),
        format!(
            "this profile has no Java for {}, contact the administrator",
            Platform::current().unwrap()
        )
    );
    assert!(env.proxy.session_ids().is_empty());
}

/// A Play on its own task, with the receiver of its phases and its token.
struct Cancellable {
    handle: PlayHandle,
    phase: watch::Receiver<PlayPhase>,
    cancel: CancelToken,
}

fn spawn_cancellable(
    instance: &Arc<Instance>,
    account: &ActiveAccount,
    profile: &ProfileInfo,
) -> Cancellable {
    let (phase_tx, phase) = watch::channel(PlayPhase::default());
    let cancel = CancelToken::new();
    let events = PlayEvents {
        phase: phase_tx,
        cancel: cancel.clone(),
        ..events()
    };
    let instance = Arc::clone(instance);
    let account = account.clone();
    let request = request(profile);
    let handle = tokio::spawn(async move { instance.play(&account, request, events).await });
    Cancellable {
        handle,
        phase,
        cancel,
    }
}

async fn reach(phase: &mut watch::Receiver<PlayPhase>, wanted: PlayPhase) {
    tokio::time::timeout(Duration::from_secs(10), phase.wait_for(|p| *p == wanted))
        .await
        .unwrap_or_else(|_| panic!("the phase {wanted:?} was not reached"))
        .unwrap();
}

#[tokio::test]
async fn a_cancel_while_waiting_for_the_sync_lock_stops_play_cleanly() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = Arc::new(env.instance());
    let layout = Layout::new(env.data.path());
    let id = ProfileId::new(&profile.id).unwrap();

    let held = lock_sync(&layout, &id).await.unwrap();
    let mut play = spawn_cancellable(&instance, &steve, &profile);
    reach(&mut play.phase, PlayPhase::WaitingForLock).await;
    play.cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(2), play.handle)
        .await
        .unwrap_or_else(|_| panic!("the cancel was not honoured fast"))
        .unwrap();
    assert!(
        matches!(result, Err(InstanceError::Cancelled)),
        "{result:?}"
    );
    assert!(env.proxy.session_ids().is_empty());
    // The play lock is free again, and the sync lock was never ours.
    let play_lock = try_lock_play(&layout, &id, steve.info().uuid)
        .await
        .unwrap();
    assert!(play_lock.is_some());
    drop(play_lock);
    drop(held);
    tokio::time::timeout(Duration::from_secs(2), lock_sync(&layout, &id))
        .await
        .unwrap_or_else(|_| panic!("the sync lock is still held"))
        .unwrap();

    // The next Play works.
    let outcome = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
}

#[tokio::test]
async fn a_cancel_during_the_token_refresh_keeps_the_rotated_refresh_token() {
    // Every access token is stale at once, so the profile fetch refreshes.
    let env = Env::build(PROFILE, None, false, |o| {
        o.access_ttl = Duration::from_secs(1);
    })
    .await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = Arc::new(env.instance());
    let before = env.proxy.refreshes();
    // The backend rotates the token, but the answer arrives late.
    env.proxy.hold_refresh_answers(Duration::from_millis(400));

    let play = spawn_cancellable(&instance, &steve, &profile);
    for _ in 0..500 {
        if env.proxy.refreshes() > before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(env.proxy.refreshes() > before, "no refresh during Play");
    play.cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(10), play.handle)
        .await
        .unwrap_or_else(|_| panic!("Play did not end"))
        .unwrap();
    assert!(
        matches!(result, Err(InstanceError::Cancelled)),
        "{result:?}"
    );
    assert!(env.proxy.session_ids().is_empty());

    // The rotated refresh token was stored: the account refreshes again.
    env.proxy.hold_refresh_answers(Duration::ZERO);
    steve.access_token().await.unwrap();
}

#[tokio::test]
async fn a_cancel_wins_over_a_profile_fetch_that_then_fails() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = Arc::new(env.instance());
    env.proxy.hold_profiles_then_fail();

    let play = spawn_cancellable(&instance, &steve, &profile);
    for _ in 0..500 {
        if env.proxy.profiles_requests() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(env.proxy.profiles_requests() > 0, "no profile fetch");
    play.cancel.cancel();
    env.proxy.release_profiles();
    let result = tokio::time::timeout(Duration::from_secs(10), play.handle)
        .await
        .unwrap_or_else(|_| panic!("Play did not end"))
        .unwrap();
    assert!(
        matches!(result, Err(InstanceError::Cancelled)),
        "{result:?}"
    );
    assert!(env.proxy.session_ids().is_empty());
}

#[tokio::test]
async fn play_reports_checking_while_the_sync_waits_for_the_java_lock() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = Arc::new(env.instance());
    let layout = Layout::new(env.data.path());

    let held = lock_named(&layout, "java").await.unwrap();
    let mut play = spawn_cancellable(&instance, &steve, &profile);
    reach(&mut play.phase, PlayPhase::Checking).await;
    drop(held);
    let outcome = tokio::time::timeout(Duration::from_secs(20), play.handle)
        .await
        .unwrap_or_else(|_| panic!("Play did not end"))
        .unwrap()
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
}

/// The phases of one Play, in the order a watcher sees them.
async fn record_phases(mut phase: watch::Receiver<PlayPhase>) -> Vec<PlayPhase> {
    let mut seen = vec![*phase.borrow_and_update()];
    // Ends when the sender is dropped with the end of Play.
    while phase.changed().await.is_ok() {
        let now = *phase.borrow_and_update();
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    seen
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_play_goes_through_the_phases_in_order() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let (phase_tx, phase_rx) = watch::channel(PlayPhase::default());
    let recorder = tokio::spawn(record_phases(phase_rx));
    let with_phase = PlayEvents {
        phase: phase_tx,
        ..events()
    };

    let outcome = env
        .instance()
        .play(&steve, request(&profile), with_phase)
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    let seen = recorder.await.unwrap();

    let rank = |phase: &PlayPhase| match phase {
        PlayPhase::Preparing | PlayPhase::WaitingForLock => 0,
        PlayPhase::Checking | PlayPhase::Downloading => 1,
        PlayPhase::Starting => 2,
        PlayPhase::Running => 3,
    };
    assert_eq!(seen.first(), Some(&PlayPhase::Preparing), "{seen:?}");
    assert_eq!(seen.last(), Some(&PlayPhase::Running), "{seen:?}");
    assert!(
        seen.windows(2).all(|pair| rank(&pair[0]) <= rank(&pair[1])),
        "{seen:?}"
    );
    for wanted in [
        PlayPhase::Checking,
        PlayPhase::Downloading,
        PlayPhase::Starting,
    ] {
        assert!(seen.contains(&wanted), "{wanted:?} missing in {seen:?}");
    }
}

#[tokio::test]
async fn a_cancel_of_an_alt_play_removes_its_copy_and_creates_no_session() {
    let profile_toml = PROFILE.replace(
        "strict = [\"libraries\", \"mods\"]",
        "strict = [\"libraries\", \"mods\"]\nminecraft_version = \"1.8\"",
    );
    let env = Env::with_mojang(&profile_toml, Some(fake_mojang().await)).await;
    env.set_wait_mode();
    let steve = env.log_in("Steve").await;
    let alex = env.log_in("Alex").await;
    let profile = env.profile(&steve).await;
    let layout = Layout::new(env.data.path());

    let first = Arc::new(env.instance());
    let mut steve_play = spawn_cancellable(&first, &steve, &profile);
    reach(&mut steve_play.phase, PlayPhase::Running).await;

    // Alex's alt copy gets as far as the assets, which Steve's test holds.
    let assets = lock_named(&layout, "assets").await.unwrap();
    let second = Arc::new(env.instance());
    let alex_play = spawn_cancellable(&second, &alex, &profile);
    for _ in 0..500 {
        if alt_dir(&env).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(alt_dir(&env).is_some(), "no alt copy was created");

    alex_play.cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(5), alex_play.handle)
        .await
        .unwrap_or_else(|_| panic!("the cancel was not honoured"))
        .unwrap();
    assert!(
        matches!(result, Err(InstanceError::Cancelled)),
        "{result:?}"
    );
    assert_eq!(alt_dir(&env), None);
    assert_eq!(env.proxy.session_ids().len(), 1, "only Steve's session");
    drop(assets);

    // Steve's game is untouched.
    assert!(!steve_play.handle.is_finished());
    fs::write(env.game_dir().join("stop"), b"").unwrap();
    let outcome = steve_play.handle.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, Some(0));
}

#[tokio::test]
async fn a_token_cancelled_before_play_stops_it_at_once() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let cancel = CancelToken::new();
    cancel.cancel();
    let with_token = PlayEvents { cancel, ..events() };
    let result = env
        .instance()
        .play(&steve, request(&profile), with_token)
        .await;
    assert!(
        matches!(result, Err(InstanceError::Cancelled)),
        "{result:?}"
    );
    assert!(env.proxy.session_ids().is_empty());
    assert!(!env.game_dir().join("libraries").exists());
}

#[tokio::test]
async fn play_reports_running_before_the_game_exits() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = Arc::new(env.instance());

    let mut play = spawn_cancellable(&instance, &steve, &profile);
    reach(&mut play.phase, PlayPhase::Running).await;
    assert!(!play.handle.is_finished());
    fs::write(env.game_dir().join("stop"), b"").unwrap();
    let outcome = play.handle.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, Some(0));
}

#[tokio::test]
async fn a_cancel_after_running_leaves_the_game_to_exit_normally() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let instance = Arc::new(env.instance());

    let mut play = spawn_cancellable(&instance, &steve, &profile);
    reach(&mut play.phase, PlayPhase::Running).await;
    play.cancel.cancel();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!play.handle.is_finished(), "the cancel stopped the game");
    fs::write(env.game_dir().join("stop"), b"").unwrap();
    let outcome = play.handle.await.unwrap().unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert!(outcome.exit.session_ok);
    assert_eq!(env.proxy.session_ids().len(), 1);
}

#[tokio::test]
async fn a_tester_plays_a_test_server_after_the_listed_key_expired() {
    let env = Env::test_server().await;
    let steve = env.log_in("Steve").await;
    let listed = env.profile(&steve).await;
    assert!(listed.test);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // The URL of the old listing is dead, so Play must list again.
    let old = reqwest::get(listed.manifest_url.clone()).await.unwrap();
    assert_eq!(old.status(), StatusCode::FORBIDDEN);

    let outcome = env
        .instance()
        .play(&steve, request(&listed), events())
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));
    assert!(outcome.exit.session_ok);
    assert_eq!(env.proxy.session_ids().len(), 1);
}

#[tokio::test]
async fn a_player_without_the_right_cannot_play_a_test_server() {
    let env = Env::test_server().await;
    let alex = env.log_in("Alex").await;
    let instance = env.instance();
    let play_request = PlayRequest {
        profile_id: "main".to_owned(),
        mods: BTreeMap::new(),
        max_memory_mib: 512,
    };

    let error = instance.profile(&alex, "main").await.unwrap_err();
    assert!(matches!(error, InstanceError::ProfileUnavailable));
    assert_eq!(
        error.to_string(),
        "this server is not available to this account"
    );
    let result = instance.play(&alex, play_request, events()).await;
    assert!(matches!(result, Err(InstanceError::ProfileUnavailable)));
    assert!(env.proxy.session_ids().is_empty());
    assert!(!env.game_dir().join("started").exists());
}

/// Adds a game argument and an environment variable, and records what it saw.
struct TestHook {
    seen: Mutex<Vec<(String, String, PathBuf, String)>>,
}

impl LaunchHook for TestHook {
    fn pre_launch(&self, info: &LaunchInfo<'_>, command: &mut CommandSpec) {
        self.seen.lock().unwrap().push((
            info.profile_id.to_owned(),
            info.account.username.clone(),
            info.game_dir.to_path_buf(),
            info.manifest.launch.main_class.clone(),
        ));
        command.args.push("--from-hook".to_owned());
        command
            .env
            .push(("EQUIL_HOOK_TEST".to_owned(), "hooked".to_owned()));
    }
}

#[tokio::test]
async fn a_launch_hook_changes_the_command_the_game_is_spawned_with() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;
    let hook = Arc::new(TestHook {
        seen: Mutex::new(Vec::new()),
    });
    let instance = env.instance().with_launch_hooks(vec![hook.clone()]);

    let outcome = instance
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(outcome.exit.code, Some(0));

    let args = args_of(&env);
    assert_eq!(args.len(), 8);
    assert_eq!(args[7], "--from-hook");
    assert_eq!(
        fs::read_to_string(env.game_dir().join("env.txt")).unwrap(),
        "hooked"
    );
    let seen = hook.seen.lock().unwrap();
    assert_eq!(
        *seen,
        [(
            "main".to_owned(),
            "Steve".to_owned(),
            env.game_dir(),
            "net.minecraft.Main".to_owned()
        )]
    );
}

#[tokio::test]
async fn without_launch_hooks_the_command_is_unchanged() {
    let env = Env::new().await;
    let steve = env.log_in("Steve").await;
    let profile = env.profile(&steve).await;

    env.instance()
        .play(&steve, request(&profile), events())
        .await
        .unwrap();
    assert_eq!(args_of(&env).len(), 7);
    assert_eq!(
        fs::read_to_string(env.game_dir().join("env.txt")).unwrap(),
        ""
    );
}
