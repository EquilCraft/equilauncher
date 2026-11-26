//! The games registry against `serve --memory`'s backend, with the stub `java`
//! of the e2e tests: a shell script that keeps running while a `wait` file
//! exists in its working directory.
#![cfg(unix)]
// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use equil_api::client::ApiClient;
use equil_core::accounts::{Accounts, ActiveAccount, MemoryStore};
use equil_core::alt::AltWarning;
use equil_core::config::CoreConfig;
use equil_core::data_dir::Layout;
use equil_core::game::{GameEvent, OutputStream};
use equil_core::games::{GameEnd, GameKey, GameView, Games, GamesError, GamesNotice};
use equil_core::instance::{Instance, InstanceError, PlayPhase, PlayRequest};
use equil_format::platform::Platform;
use equil_publisher::serve::RunningServer;
use support::{PROFILE, log_in, publish_fixture, start_backend, stub_repo};
use tempfile::TempDir;
use tokio::runtime::Handle;

const WAIT: Duration = Duration::from_secs(20);

struct Env {
    _storage: TempDir,
    data: TempDir,
    _server: RunningServer,
    accounts: Accounts,
    games: Games,
}

impl Env {
    async fn new() -> Self {
        Self::with_instance(PROFILE, |instance| instance).await
    }

    async fn with_instance(profile: &str, adjust: impl FnOnce(Instance) -> Instance) -> Self {
        let repo = stub_repo(profile);
        let (storage, key) = publish_fixture(&repo).await;
        let (server, _) = start_backend(&storage, |o| o.session_ttl = Duration::from_secs(3)).await;
        let data = tempfile::tempdir().unwrap();
        let accounts = Accounts::new(
            ApiClient::new(server.base_url.clone()).unwrap(),
            data.path().to_owned(),
            Arc::new(MemoryStore::new()),
            3,
        );
        let config = CoreConfig::new(
            "demo".to_owned(),
            server.base_url.clone(),
            vec![key.public_key()],
        );
        let instance = Instance::open(
            config,
            Layout::new(data.path()),
            Platform::current().unwrap(),
        )
        .unwrap();
        Self {
            _storage: storage,
            data,
            _server: server,
            accounts,
            games: Games::new(Arc::new(adjust(instance))),
        }
    }

    /// Makes the stub keep running until a `stop` file shows up; a game that
    /// is killed ends anyway.
    fn set_wait_mode(&self) {
        let dir = self.data.path().join("clients/main");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("wait"), b"").unwrap();
    }

    async fn account(&self, username: &str) -> ActiveAccount {
        log_in(&self.accounts, username).await
    }

    fn start(&self, account: &ActiveAccount, debug: bool) -> Result<(), GamesError> {
        self.start_on(&Handle::current(), account, debug)
    }

    fn start_on(
        &self,
        rt: &Handle,
        account: &ActiveAccount,
        debug: bool,
    ) -> Result<(), GamesError> {
        self.games.start(
            rt,
            account.clone(),
            PlayRequest {
                profile_id: "main".to_owned(),
                mods: BTreeMap::new(),
                max_memory_mib: 512,
            },
            "Main".to_owned(),
            debug,
        )
    }
}

fn key_of(account: &ActiveAccount) -> GameKey {
    GameKey {
        profile_id: "main".to_owned(),
        account: account.info().uuid,
    }
}

/// Waits until `check` holds for the snapshot, woken by the registry.
async fn wait_until(games: &Games, check: impl Fn(&[GameView]) -> bool) -> Vec<GameView> {
    let mut changes = games.subscribe();
    let wait = async {
        loop {
            let snapshot = games.snapshot();
            if check(&snapshot) {
                return snapshot;
            }
            changes.changed().await.unwrap();
        }
    };
    match tokio::time::timeout(WAIT, wait).await {
        Ok(snapshot) => snapshot,
        Err(_) => panic!("the registry never reached the state: {}", describe(games)),
    }
}

fn describe(games: &Games) -> String {
    games
        .snapshot()
        .iter()
        .map(|g| format!("{} {:?} ended={}", g.username, g.phase, g.end.is_some()))
        .collect::<Vec<_>>()
        .join("; ")
}

fn is_running(views: &[GameView], key: &GameKey) -> bool {
    views
        .iter()
        .any(|g| g.key == *key && g.end.is_none() && g.phase == PlayPhase::Running)
}

fn ended<'a>(views: &'a [GameView], key: &GameKey) -> Option<&'a GameEnd> {
    views
        .iter()
        .find(|g| g.key == *key)
        .and_then(|g| g.end.as_ref())
}

#[tokio::test]
async fn a_started_game_runs_and_stops() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.account("Steve").await;
    let key = key_of(&steve);
    env.start(&steve, true).unwrap();

    let first = env.games.snapshot();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].key, key);
    assert_eq!(first[0].profile_name, "Main");
    assert_eq!(first[0].username, "Steve");
    assert!(first[0].end.is_none());

    let views = wait_until(&env.games, |v| is_running(v, &key)).await;
    assert!(views[0].log.is_some());
    assert!(env.games.take_notices().is_empty());

    env.games.stop(&key);
    let views = wait_until(&env.games, |v| ended(v, &key).is_some()).await;
    let Some(GameEnd::Exited(exit)) = ended(&views, &key) else {
        panic!("unexpected end: {}", describe(&env.games));
    };
    assert!(exit.stopped);
    assert!(exit.session_ok);

    // The console has the start and the exit marker around the game's lines.
    let lines = views[0].log.as_ref().unwrap().lines();
    assert!(matches!(
        lines.first().map(|l| l.stream),
        Some(OutputStream::Event(GameEvent::Started { .. }))
    ));
    assert!(matches!(
        lines.last().map(|l| l.stream),
        Some(OutputStream::Event(GameEvent::Exited { stopped: true, .. }))
    ));

    // The result is queued exactly once.
    let notices = env.games.take_notices();
    assert_eq!(notices.len(), 1);
    assert!(matches!(
        &notices[0],
        GamesNotice::Ended { key: k, end: GameEnd::Exited(e) } if *k == key && e.stopped
    ));
    assert!(env.games.take_notices().is_empty());
}

#[tokio::test]
async fn a_game_starts_from_a_thread_without_a_runtime() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.account("Steve").await;
    let key = key_of(&steve);
    let rt = Handle::current();
    // The GUI thread has no tokio context: `start` must not need one.
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                assert!(Handle::try_current().is_err());
                env.start_on(&rt, &steve, true)
            })
            .join()
            .unwrap()
    })
    .unwrap();
    wait_until(&env.games, |v| is_running(v, &key)).await;
    env.games.stop(&key);
    wait_until(&env.games, |v| ended(v, &key).is_some()).await;
}

#[tokio::test]
async fn a_running_key_cannot_be_started_again() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.account("Steve").await;
    let key = key_of(&steve);
    env.start(&steve, false).unwrap();
    assert!(matches!(
        env.start(&steve, false),
        Err(GamesError::AlreadyStarted)
    ));
    wait_until(&env.games, |v| is_running(v, &key)).await;
    assert!(matches!(
        env.start(&steve, true),
        Err(GamesError::AlreadyStarted)
    ));
    env.games.stop_all().await;
}

#[tokio::test]
async fn two_accounts_play_one_profile_together() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.account("Steve").await;
    let alex = env.account("Alex").await;
    env.start(&steve, false).unwrap();
    let steve_key = key_of(&steve);
    wait_until(&env.games, |v| is_running(v, &steve_key)).await;
    env.start(&alex, false).unwrap();
    let alex_key = key_of(&alex);
    let views = wait_until(&env.games, |v| {
        is_running(v, &steve_key) && is_running(v, &alex_key)
    })
    .await;
    assert_eq!(views.len(), 2);
    assert_eq!(views[0].username, "Steve");
    assert_eq!(views[1].username, "Alex");

    // Stopping one leaves the other.
    env.games.stop(&alex_key);
    wait_until(&env.games, |v| v.len() == 1).await;
    assert!(is_running(&env.games.snapshot(), &steve_key));
    env.games.stop_all().await;
    assert!(env.games.snapshot().is_empty());
}

#[tokio::test]
async fn a_cancel_right_after_start_ends_as_cancelled() {
    let env = Env::new().await;
    let steve = env.account("Steve").await;
    let key = key_of(&steve);
    env.start(&steve, true).unwrap();
    env.games.cancel(&key);
    let views = wait_until(&env.games, |v| ended(v, &key).is_some()).await;
    assert!(matches!(ended(&views, &key), Some(GameEnd::Cancelled)));
    let notices = env.games.take_notices();
    assert_eq!(notices.len(), 1);
    assert!(matches!(
        &notices[0],
        GamesNotice::Ended {
            end: GameEnd::Cancelled,
            ..
        }
    ));
}

#[tokio::test]
async fn a_failed_play_reports_its_error() {
    let env = Env::new().await;
    let steve = env.account("Steve").await;
    let key = GameKey {
        profile_id: "nope".to_owned(),
        account: steve.info().uuid,
    };
    env.games
        .start(
            &Handle::current(),
            steve,
            PlayRequest {
                profile_id: "nope".to_owned(),
                mods: BTreeMap::new(),
                max_memory_mib: 512,
            },
            "Nope".to_owned(),
            true,
        )
        .unwrap();
    let views = wait_until(&env.games, |v| ended(v, &key).is_some()).await;
    let Some(GameEnd::Failed(error)) = ended(&views, &key) else {
        panic!("unexpected end: {}", describe(&env.games));
    };
    assert!(matches!(**error, InstanceError::ProfileUnavailable));
}

#[tokio::test]
async fn a_debug_entry_stays_until_forgotten_and_a_plain_one_goes() {
    let env = Env::new().await;
    let steve = env.account("Steve").await;
    let alex = env.account("Alex").await;
    let (steve_key, alex_key) = (key_of(&steve), key_of(&alex));
    // Without the wait file the stub exits at once.
    env.start(&steve, true).unwrap();
    wait_until(&env.games, |v| ended(v, &steve_key).is_some()).await;
    env.start(&alex, false).unwrap();
    wait_until(&env.games, |v| v.iter().all(|g| g.key != alex_key)).await;

    // Only the debug entry is left, with its console and its exit.
    let views = env.games.snapshot();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].key, steve_key);
    assert!(matches!(
        ended(&views, &steve_key),
        Some(GameEnd::Exited(e)) if !e.stopped
    ));
    let lines = views[0].log.as_ref().unwrap().lines();
    assert!(lines.iter().any(|l| l.line == "out-line"));
    assert_eq!(env.games.take_notices().len(), 2);

    // Starting the ended key again gives it a fresh console.
    env.start(&steve, true).unwrap();
    let views = wait_until(&env.games, |v| ended(v, &steve_key).is_some()).await;
    let lines = views[0].log.as_ref().unwrap().lines();
    let starts = lines
        .iter()
        .filter(|l| matches!(l.stream, OutputStream::Event(GameEvent::Started { .. })))
        .count();
    assert_eq!(starts, 1);

    env.games.forget(&steve_key);
    assert!(env.games.snapshot().is_empty());
}

#[tokio::test]
async fn forgetting_a_running_game_does_nothing() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.account("Steve").await;
    let key = key_of(&steve);
    env.start(&steve, true).unwrap();
    wait_until(&env.games, |v| is_running(v, &key)).await;
    env.games.forget(&key);
    assert_eq!(env.games.snapshot().len(), 1);
    env.games.stop_all().await;
}

#[tokio::test]
async fn stop_all_returns_after_every_play_has_returned() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.account("Steve").await;
    let alex = env.account("Alex").await;
    env.start(&steve, true).unwrap();
    let steve_key = key_of(&steve);
    wait_until(&env.games, |v| is_running(v, &steve_key)).await;
    env.start(&alex, true).unwrap();
    env.games.stop_all().await;
    let views = env.games.snapshot();
    assert_eq!(views.len(), 2);
    assert!(views.iter().all(|g| g.end.is_some()));
    // The game that ran was stopped with its session revoked; the other one
    // either never started or was stopped right after its spawn.
    assert!(matches!(
        &views[0].end,
        Some(GameEnd::Exited(e)) if e.stopped && e.session_ok
    ));
    assert!(
        matches!(
            &views[1].end,
            Some(GameEnd::Exited(e)) if e.stopped
        ) || matches!(&views[1].end, Some(GameEnd::Cancelled))
    );
    assert_eq!(env.games.take_notices().len(), 2);
}

#[tokio::test]
async fn a_running_game_without_output_wakes_nothing() {
    let env = Env::new().await;
    env.set_wait_mode();
    let steve = env.account("Steve").await;
    let key = key_of(&steve);
    env.start(&steve, true).unwrap();
    wait_until(&env.games, |v| is_running(v, &key)).await;
    // Let a held-back progress wakeup of the download go first.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut changes = env.games.subscribe();
    changes.borrow_and_update();
    // Longer than the session extend interval of the 3 s sessions.
    let quiet = tokio::time::timeout(Duration::from_millis(2500), changes.changed()).await;
    assert!(quiet.is_err(), "the registry woke up for nothing");
    env.games.stop_all().await;
}

#[tokio::test]
async fn an_alt_warning_is_noticed_while_the_game_runs_and_before_its_end() {
    let profile = format!("linked = [\"config\"]\n{PROFILE}");
    let env = Env::with_instance(&profile, Instance::copy_linked_folders).await;
    env.set_wait_mode();
    let steve = env.account("Steve").await;
    let alex = env.account("Alex").await;
    let (steve_key, alex_key) = (key_of(&steve), key_of(&alex));
    env.start(&steve, false).unwrap();
    wait_until(&env.games, |v| is_running(v, &steve_key)).await;
    // The real game is running, so Alex plays in an alt copy.
    env.start(&alex, false).unwrap();
    wait_until(&env.games, |v| is_running(v, &alex_key)).await;

    // The notice comes while the alt game still runs; the registry may hand
    // it over a moment after the phase.
    let mut notices = env.games.take_notices();
    for _ in 0..100 {
        if !notices.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        notices = env.games.take_notices();
    }
    assert!(is_running(&env.games.snapshot(), &alex_key));
    assert!(
        matches!(
            notices.as_slice(),
            [GamesNotice::AltWarning { key, warning: AltWarning::LinksUnsupported }]
                if *key == alex_key
        ),
        "{notices:?}"
    );

    env.games.stop(&alex_key);
    wait_until(&env.games, |v| v.iter().all(|g| g.key != alex_key)).await;
    let notices = env.games.take_notices();
    assert!(
        matches!(
            notices.as_slice(),
            [GamesNotice::Ended { key, .. }] if *key == alex_key
        ),
        "{notices:?}"
    );
    env.games.stop_all().await;
}
