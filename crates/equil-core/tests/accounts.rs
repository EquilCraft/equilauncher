// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use equil_api::Secret;
use equil_api::client::ApiClient;
use equil_api::wire::StepKind;
use equil_core::accounts::{
    AccountInfo, Accounts, AccountsError, ActiveAccount, FileStore, LoginProgress, MemoryStore,
    SecretBackend, SecretError, SecretStore, open_secret_store_with,
};
use equil_publisher::serve::{ExtraStep, RunningServer};
use support::{FixtureRepo, publish_fixture, start_backend};
use tempfile::TempDir;
use uuid::Uuid;

struct Env {
    // Kept alive for the server's storage and the data directory.
    _storage: TempDir,
    data: TempDir,
    server: RunningServer,
    api: ApiClient,
    secrets: Arc<MemoryStore>,
}

impl Env {
    async fn new(adjust: impl FnOnce(&mut equil_publisher::serve::ServeOptions)) -> Self {
        let repo = FixtureRepo::new();
        let (storage, _) = publish_fixture(&repo).await;
        let (server, api) = start_backend(&storage, adjust).await;
        Self {
            _storage: storage,
            data: tempfile::tempdir().unwrap(),
            server,
            api,
            secrets: Arc::new(MemoryStore::new()),
        }
    }

    fn accounts(&self, max: usize) -> Accounts {
        Accounts::new(
            self.api.clone(),
            self.data.path().to_owned(),
            self.secrets.clone(),
            max,
        )
    }
}

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// A full login with the demo credentials form and no extra step.
async fn log_in(accounts: &Accounts, username: &str) -> Result<ActiveAccount, AccountsError> {
    let mut flow = accounts.begin_login();
    let LoginProgress::Step(step) = flow.start().await? else {
        panic!("the first call must return a step");
    };
    assert_eq!(step.kind, StepKind::Form);
    match flow
        .submit(values(&[("username", username), ("password", "pw")]))
        .await?
    {
        LoginProgress::Done(account) => Ok(account),
        LoginProgress::Step(step) => panic!("unexpected step {step:?}"),
    }
}

fn refresh_token(env: &Env, uuid: Uuid) -> Secret {
    env.secrets
        .get(&format!("refresh:{uuid}"))
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn login_persists_across_a_fresh_accounts() {
    let env = Env::new(|_| {}).await;
    let accounts = env.accounts(3);
    assert!(accounts.list().unwrap().is_empty());

    let active = log_in(&accounts, "Steve").await.unwrap();
    assert_eq!(active.info().username, "Steve");

    let fresh = env.accounts(3);
    let list = fresh.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(&list[0], active.info());

    let again = fresh.activate(list[0].uuid).await.unwrap();
    assert_eq!(again.info(), active.info());
    let token = again.access_token().await.unwrap();
    let account = env.api.account(&token).await.unwrap();
    assert_eq!(account.uuid, active.info().uuid);
}

#[tokio::test]
async fn an_extra_form_step_is_relayed() {
    let env = Env::new(|o| o.extra_step = Some(ExtraStep::Form)).await;
    let accounts = env.accounts(3);
    let mut flow = accounts.begin_login();
    flow.start().await.unwrap();
    let LoginProgress::Step(step) = flow
        .submit(values(&[("username", "Alex"), ("password", "x")]))
        .await
        .unwrap()
    else {
        panic!("expected the extra step");
    };
    assert_eq!(step.fields[0].id, "code");
    assert!(accounts.list().unwrap().is_empty());

    // A wrong answer is the backend's error; the flow stays usable.
    let error = flow.submit(BTreeMap::new()).await.unwrap_err();
    assert!(matches!(error, AccountsError::Api(_)), "{error:?}");

    let LoginProgress::Done(active) = flow.submit(values(&[("code", "123456")])).await.unwrap()
    else {
        panic!("expected done");
    };
    assert_eq!(active.info().username, "Alex");
    assert_eq!(accounts.list().unwrap().len(), 1);
}

#[tokio::test]
async fn an_external_step_is_polled_until_confirmed() {
    let env = Env::new(|o| o.extra_step = Some(ExtraStep::External)).await;
    let accounts = env.accounts(3);
    let mut flow = accounts.begin_login();
    flow.start().await.unwrap();
    let LoginProgress::Step(step) = flow
        .submit(values(&[("username", "Alex"), ("password", "x")]))
        .await
        .unwrap()
    else {
        panic!("expected the external step");
    };
    assert_eq!(step.kind, StepKind::External);
    let url = step.url.clone().unwrap();

    assert!(matches!(
        flow.poll().await.unwrap(),
        LoginProgress::Step(s) if s.kind == StepKind::External
    ));
    // The player opens the URL in the browser.
    reqwest::get(url).await.unwrap().error_for_status().unwrap();
    let LoginProgress::Done(active) = flow.poll().await.unwrap() else {
        panic!("expected done");
    };
    assert_eq!(active.info().username, "Alex");
}

#[tokio::test]
async fn submit_before_start_is_an_error() {
    let env = Env::new(|_| {}).await;
    let mut flow = env.accounts(3).begin_login();
    let error = flow.submit(BTreeMap::new()).await.unwrap_err();
    assert!(matches!(error, AccountsError::NotStarted), "{error:?}");
}

#[tokio::test]
async fn max_accounts_rejects_a_new_account() {
    let env = Env::new(|_| {}).await;
    let accounts = env.accounts(1);
    let steve = log_in(&accounts, "Steve").await.unwrap();
    let before = accounts.list().unwrap();

    let error = log_in(&accounts, "Alex").await.unwrap_err();
    assert!(
        matches!(error, AccountsError::TooManyAccounts { max: 1 }),
        "{error:?}"
    );
    assert_eq!(accounts.list().unwrap(), before);
    // Only Steve's refresh token is stored.
    assert!(
        env.secrets
            .get(&format!("refresh:{}", steve.info().uuid))
            .unwrap()
            .is_some()
    );

    // A known account may log in again at the limit.
    log_in(&accounts, "Steve").await.unwrap();
    assert_eq!(accounts.list().unwrap(), before);
}

#[tokio::test]
async fn the_same_username_twice_is_one_account() {
    let env = Env::new(|_| {}).await;
    let accounts = env.accounts(3);
    let first = log_in(&accounts, "Steve").await.unwrap();
    let old_refresh = refresh_token(&env, first.info().uuid);
    let second = log_in(&accounts, "Steve").await.unwrap();

    assert_eq!(first.info().uuid, second.info().uuid);
    assert_eq!(accounts.list().unwrap().len(), 1);
    assert_ne!(refresh_token(&env, first.info().uuid), old_refresh);
}

#[tokio::test]
async fn accounts_keep_insertion_order_and_switch_independently() {
    let env = Env::new(|_| {}).await;
    let accounts = env.accounts(3);
    let steve = log_in(&accounts, "Steve").await.unwrap();
    let alex = log_in(&accounts, "Alex").await.unwrap();
    let names: Vec<_> = accounts
        .list()
        .unwrap()
        .into_iter()
        .map(|a| a.username)
        .collect();
    assert_eq!(names, ["Steve", "Alex"]);

    // Switching to Alex does not touch the handle a running game holds.
    let game = accounts.activate(steve.info().uuid).await.unwrap();
    let _alex = accounts.activate(alex.info().uuid).await.unwrap();
    let token = game.access_token().await.unwrap();
    assert_eq!(
        env.api.account(&token).await.unwrap().username,
        "Steve",
        "the old handle keeps its account"
    );
}

#[tokio::test]
async fn a_short_lived_access_token_is_refreshed_and_the_rotation_stored() {
    let env = Env::new(|o| o.access_ttl = Duration::from_secs(1)).await;
    let accounts = env.accounts(3);
    let active = log_in(&accounts, "Steve").await.unwrap();
    let uuid = active.info().uuid;
    let stored = refresh_token(&env, uuid);

    // The token expires within the 30 s margin, so every call refreshes.
    let first = active.access_token().await.unwrap();
    let after_first = refresh_token(&env, uuid);
    assert_ne!(after_first, stored);
    let second = active.access_token().await.unwrap();
    assert_ne!(first, second);
    assert_ne!(refresh_token(&env, uuid), after_first);
    env.api.account(&second).await.unwrap();
}

#[tokio::test]
async fn a_fresh_access_token_is_cached() {
    let env = Env::new(|_| {}).await;
    let active = log_in(&env.accounts(3), "Steve").await.unwrap();
    let stored = refresh_token(&env, active.info().uuid);
    let a = active.access_token().await.unwrap();
    let b = active.clone().access_token().await.unwrap();
    assert_eq!(a, b);
    assert_eq!(refresh_token(&env, active.info().uuid), stored);
}

#[tokio::test]
async fn authorized_refreshes_once_on_401_and_retries() {
    let env = Env::new(|_| {}).await;
    let active = log_in(&env.accounts(3), "Steve").await.unwrap();
    let calls = AtomicUsize::new(0);
    let api = env.api.clone();

    let profiles = active
        .authorized(|token| {
            let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
            let api = api.clone();
            async move {
                // The first attempt is made with a token the backend rejects.
                let token = if first { Secret::new("expired") } else { token };
                api.profiles(&token).await
            }
        })
        .await
        .unwrap();
    assert_eq!(profiles[0].id, "main");
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // A second 401 is not retried again.
    let calls = AtomicUsize::new(0);
    let error = active
        .authorized(|_| {
            calls.fetch_add(1, Ordering::SeqCst);
            let api = api.clone();
            async move { api.profiles(&Secret::new("expired")).await }
        })
        .await
        .unwrap_err();
    assert!(matches!(error, AccountsError::Api(e) if e.is_unauthorized()));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn two_accounts_on_one_dir_refresh_in_turn() {
    let env = Env::new(|o| o.access_ttl = Duration::from_secs(1)).await;
    let first = env.accounts(3);
    let second = env.accounts(3);
    let a = log_in(&first, "Steve").await.unwrap();
    let b = second.activate(a.info().uuid).await.unwrap();

    for _ in 0..3 {
        let token = a.access_token().await.unwrap();
        env.api.account(&token).await.unwrap();
        let token = b.access_token().await.unwrap();
        env.api.account(&token).await.unwrap();
    }
    // Concurrently as well.
    let (x, y) = tokio::join!(a.access_token(), b.access_token());
    env.api.account(&x.unwrap()).await.unwrap();
    env.api.account(&y.unwrap()).await.unwrap();
}

#[tokio::test]
async fn a_rejected_refresh_token_means_log_in_again() {
    let env = Env::new(|_| {}).await;
    let accounts = env.accounts(3);
    let active = log_in(&accounts, "Steve").await.unwrap();
    let uuid = active.info().uuid;

    env.secrets
        .set(&format!("refresh:{uuid}"), &Secret::new("revoked"))
        .unwrap();
    let error = accounts.activate(uuid).await.unwrap_err();
    assert!(matches!(error, AccountsError::SessionExpired), "{error:?}");

    env.secrets.delete(&format!("refresh:{uuid}")).unwrap();
    let error = accounts.activate(uuid).await.unwrap_err();
    assert!(matches!(error, AccountsError::SessionExpired), "{error:?}");

    let unknown = accounts.activate(Uuid::new_v4()).await.unwrap_err();
    assert!(matches!(unknown, AccountsError::UnknownAccount(_)));
}

#[tokio::test]
async fn remove_logs_out_and_deletes_the_secret() {
    let env = Env::new(|_| {}).await;
    let accounts = env.accounts(3);
    let steve = log_in(&accounts, "Steve").await.unwrap();
    let alex = log_in(&accounts, "Alex").await.unwrap();
    let uuid = steve.info().uuid;
    let refresh = refresh_token(&env, uuid);

    accounts.remove(uuid).await.unwrap();
    assert!(
        env.secrets
            .get(&format!("refresh:{uuid}"))
            .unwrap()
            .is_none()
    );
    let list = accounts.list().unwrap();
    assert_eq!(
        list.iter().map(|a| &a.username[..]).collect::<Vec<_>>(),
        ["Alex"]
    );
    assert!(
        refresh_token(&env, alex.info().uuid)
            .expose()
            .starts_with("r-")
    );

    // The backend forgot the account's refresh tokens, even the rotated one.
    assert!(env.api.refresh(&refresh).await.is_err());
    let error = accounts.remove(uuid).await.unwrap_err();
    assert!(matches!(error, AccountsError::UnknownAccount(_)));

    // Removing frees a slot.
    let full = env.accounts(2);
    log_in(&full, "Steve").await.unwrap();
}

#[tokio::test]
async fn remove_works_when_the_backend_is_gone() {
    let env = Env::new(|_| {}).await;
    let accounts = env.accounts(3);
    let steve = log_in(&accounts, "Steve").await.unwrap();
    let uuid = steve.info().uuid;
    env.server.shutdown().await;

    accounts.remove(uuid).await.unwrap();
    assert!(accounts.list().unwrap().is_empty());
    assert!(
        env.secrets
            .get(&format!("refresh:{uuid}"))
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn tokens_never_show_in_debug_output() {
    let env = Env::new(|_| {}).await;
    let accounts = env.accounts(3);
    let active = log_in(&accounts, "Steve").await.unwrap();
    let access = active.access_token().await.unwrap();
    let refresh = refresh_token(&env, active.info().uuid);

    let dump = format!(
        "{active:?} {accounts:?} {:?} {access:?} {refresh:?}",
        accounts.begin_login()
    );
    for secret in [&access, &refresh] {
        assert!(!dump.contains(secret.expose()), "{dump}");
    }
    assert!(dump.contains("Steve"));
}

#[tokio::test]
async fn a_file_store_works_across_accounts_instances() {
    let env = Env::new(|_| {}).await;
    let store: Arc<dyn SecretStore> =
        Arc::new(FileStore::new(env.data.path().join("secrets.json")));
    let make = || {
        Accounts::new(
            env.api.clone(),
            env.data.path().to_owned(),
            store.clone(),
            3,
        )
    };
    let steve = log_in(&make(), "Steve").await.unwrap();
    let alex = log_in(&make(), "Alex").await.unwrap();

    let list: Vec<AccountInfo> = make().list().unwrap();
    assert_eq!(list.len(), 2);
    make().activate(steve.info().uuid).await.unwrap();
    make().activate(alex.info().uuid).await.unwrap();

    let text = std::fs::read_to_string(env.data.path().join("secrets.json")).unwrap();
    assert!(text.contains(&format!("refresh:{}", steve.info().uuid)));
}

/// Starts a runtime inside every call, as the zbus-based OS store does. That
/// panics on an async worker, so the accounts code must call it elsewhere.
struct NestedRuntimeStore(MemoryStore);

fn nested_block_on() -> Result<(), SecretError> {
    tokio::runtime::Runtime::new()?.block_on(async {});
    Ok(())
}

impl SecretStore for NestedRuntimeStore {
    fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        nested_block_on()?;
        self.0.get(key)
    }

    fn set(&self, key: &str, secret: &Secret) -> Result<(), SecretError> {
        nested_block_on()?;
        self.0.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        nested_block_on()?;
        self.0.delete(key)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_that_starts_a_runtime_works_for_login_refresh_and_remove() {
    let env = Env::new(|o| o.access_ttl = Duration::from_secs(1)).await;
    let store: Arc<dyn SecretStore> = Arc::new(NestedRuntimeStore(MemoryStore::new()));
    let accounts = Accounts::new(env.api.clone(), env.data.path().to_owned(), store, 3);
    let active = log_in(&accounts, "Steve").await.unwrap();
    // The short-lived token forces a refresh: a get and a set.
    active.access_token().await.unwrap();
    accounts.remove(active.info().uuid).await.unwrap();
    assert!(accounts.list().unwrap().is_empty());
}

/// An OS store double: counts calls, works or fails as told.
struct CountingStore {
    calls: AtomicUsize,
    works: bool,
    inner: MemoryStore,
}

impl CountingStore {
    fn new(works: bool) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            works,
            inner: MemoryStore::new(),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn enter(&self) -> Result<(), SecretError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.works {
            Ok(())
        } else {
            Err(SecretError::Unavailable("no daemon".to_owned()))
        }
    }
}

impl SecretStore for CountingStore {
    fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        self.enter()?;
        self.inner.get(key)
    }

    fn set(&self, key: &str, secret: &Secret) -> Result<(), SecretError> {
        self.enter()?;
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.enter()?;
        self.inner.delete(key)
    }
}

fn launcher_toml(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("launcher.toml")
}

fn launcher_table(dir: &TempDir) -> toml::Table {
    std::fs::read_to_string(launcher_toml(dir))
        .unwrap()
        .parse()
        .unwrap()
}

fn stored_pref(dir: &TempDir) -> Option<String> {
    launcher_table(dir)
        .get("secret_store")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
}

fn stored_other(dir: &TempDir) -> Option<i64> {
    launcher_table(dir)
        .get("other")
        .and_then(|v| v.as_integer())
}

#[test]
fn a_failing_probe_is_remembered_and_the_next_open_skips_the_os_store() {
    let dir = TempDir::new().unwrap();
    let os = CountingStore::new(false);
    let (_, backend) = open_secret_store_with(os.clone(), dir.path());
    assert_eq!(backend, SecretBackend::File);
    assert!(os.calls() > 0);
    let text = std::fs::read_to_string(launcher_toml(&dir)).unwrap();
    let table: toml::Table = text.parse().unwrap();
    assert_eq!(table["secret_store"].as_str(), Some("file"));

    let again = CountingStore::new(true);
    let (_, backend) = open_secret_store_with(again.clone(), dir.path());
    assert_eq!(backend, SecretBackend::File);
    assert_eq!(again.calls(), 0);
}

#[test]
fn a_first_working_probe_writes_os_and_keeps_other_keys() {
    let dir = TempDir::new().unwrap();
    std::fs::write(launcher_toml(&dir), "other = 7\n").unwrap();
    let os = CountingStore::new(true);
    let (_, backend) = open_secret_store_with(os, dir.path());
    assert_eq!(backend, SecretBackend::Os);
    let text = std::fs::read_to_string(launcher_toml(&dir)).unwrap();
    let table: toml::Table = text.parse().unwrap();
    assert_eq!(table["secret_store"].as_str(), Some("os"));
    assert_eq!(table["other"].as_integer(), Some(7));
}

#[test]
fn after_a_good_probe_a_failing_one_switches_to_the_file_for_good() {
    let dir = TempDir::new().unwrap();
    let (_, backend) = open_secret_store_with(CountingStore::new(true), dir.path());
    assert_eq!(backend, SecretBackend::Os);

    let failing = CountingStore::new(false);
    let (_, backend) = open_secret_store_with(failing.clone(), dir.path());
    assert_eq!(backend, SecretBackend::File);
    assert!(failing.calls() > 0);
    assert_eq!(stored_pref(&dir).as_deref(), Some("file"));

    let working = CountingStore::new(true);
    let (_, backend) = open_secret_store_with(working.clone(), dir.path());
    assert_eq!(backend, SecretBackend::File);
    assert_eq!(working.calls(), 0);
}

#[test]
fn os_in_the_file_with_a_failing_probe_switches_to_the_file_and_keeps_other_keys() {
    let dir = TempDir::new().unwrap();
    std::fs::write(launcher_toml(&dir), "secret_store = \"os\"\nother = 7\n").unwrap();

    let failing = CountingStore::new(false);
    let (_, backend) = open_secret_store_with(failing.clone(), dir.path());
    assert_eq!(backend, SecretBackend::File);
    assert!(failing.calls() > 0);
    assert_eq!(stored_pref(&dir).as_deref(), Some("file"));
    assert_eq!(stored_other(&dir), Some(7));

    let working = CountingStore::new(true);
    let (_, backend) = open_secret_store_with(working.clone(), dir.path());
    assert_eq!(backend, SecretBackend::File);
    assert_eq!(working.calls(), 0);
}

#[test]
fn os_in_the_file_with_a_working_probe_leaves_the_file_byte_identical() {
    let dir = TempDir::new().unwrap();
    let text = "secret_store = \"os\"\n# kept\n";
    std::fs::write(launcher_toml(&dir), text).unwrap();

    let working = CountingStore::new(true);
    let (_, backend) = open_secret_store_with(working.clone(), dir.path());
    assert_eq!(backend, SecretBackend::Os);
    assert!(working.calls() > 0);
    assert_eq!(std::fs::read_to_string(launcher_toml(&dir)).unwrap(), text);
}

#[test]
fn a_hand_written_file_value_leaves_launcher_toml_byte_identical() {
    let dir = TempDir::new().unwrap();
    let text = "# written by hand\nsecret_store = \"file\"\nother = 7\n";
    std::fs::write(launcher_toml(&dir), text).unwrap();

    // A working store would show a probe that was not skipped, a failing one a
    // rewrite, which drops the comment.
    for works in [true, false] {
        let os = CountingStore::new(works);
        let (_, backend) = open_secret_store_with(os.clone(), dir.path());
        assert_eq!(backend, SecretBackend::File, "{works}");
        assert_eq!(os.calls(), 0, "{works}");
        assert_eq!(
            std::fs::read_to_string(launcher_toml(&dir)).unwrap(),
            text,
            "{works}"
        );
    }
}

#[test]
fn another_key_in_the_file_survives_the_write() {
    let dir = TempDir::new().unwrap();
    std::fs::write(launcher_toml(&dir), "other = 7\n").unwrap();
    let (_, backend) = open_secret_store_with(CountingStore::new(false), dir.path());
    assert_eq!(backend, SecretBackend::File);
    let text = std::fs::read_to_string(launcher_toml(&dir)).unwrap();
    let table: toml::Table = text.parse().unwrap();
    assert_eq!(table["other"].as_integer(), Some(7));
    assert_eq!(table["secret_store"].as_str(), Some("file"));
}

#[test]
fn a_file_that_cannot_be_read_as_toml_is_never_rewritten() {
    let cases: [&[u8]; 2] = [b"this is = = not toml", &[0xff, 0xfe, 0xfd, b'\n']];
    for bytes in cases {
        let dir = TempDir::new().unwrap();
        std::fs::write(launcher_toml(&dir), bytes).unwrap();

        // A failing probe uses the file, and the next start probes again.
        for _ in 0..2 {
            let failing = CountingStore::new(false);
            let (_, backend) = open_secret_store_with(failing.clone(), dir.path());
            assert_eq!(backend, SecretBackend::File, "{bytes:?}");
            assert!(failing.calls() > 0, "{bytes:?}");
            assert_eq!(std::fs::read(launcher_toml(&dir)).unwrap(), bytes);
        }

        // Acts as "os": a working store is used.
        let working = CountingStore::new(true);
        let (_, backend) = open_secret_store_with(working.clone(), dir.path());
        assert_eq!(backend, SecretBackend::Os, "{bytes:?}");
        assert!(working.calls() > 0, "{bytes:?}");
        assert_eq!(std::fs::read(launcher_toml(&dir)).unwrap(), bytes);
    }
}

#[test]
fn an_invalid_value_is_kept_while_the_probe_works_and_replaced_when_it_fails() {
    for value in ["\"keychain\"", "5"] {
        let dir = TempDir::new().unwrap();
        let text = format!("secret_store = {value}\nother = 7\n");
        std::fs::write(launcher_toml(&dir), &text).unwrap();

        let working = CountingStore::new(true);
        let (_, backend) = open_secret_store_with(working.clone(), dir.path());
        assert_eq!(backend, SecretBackend::Os, "{value}");
        assert!(working.calls() > 0, "{value}");
        assert_eq!(std::fs::read_to_string(launcher_toml(&dir)).unwrap(), text);

        let failing = CountingStore::new(false);
        let (_, backend) = open_secret_store_with(failing.clone(), dir.path());
        assert_eq!(backend, SecretBackend::File, "{value}");
        assert!(failing.calls() > 0, "{value}");
        assert_eq!(stored_pref(&dir).as_deref(), Some("file"), "{value}");
        assert_eq!(stored_other(&dir), Some(7), "{value}");

        let again = CountingStore::new(true);
        let (_, backend) = open_secret_store_with(again.clone(), dir.path());
        assert_eq!(backend, SecretBackend::File, "{value}");
        assert_eq!(again.calls(), 0, "{value}");
    }
}

/// An OS store double that passes the probe, then refuses every `set` once
/// `refuse` is raised.
struct RefusingStore {
    refuse: AtomicBool,
    inner: MemoryStore,
}

impl SecretStore for RefusingStore {
    fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        self.inner.get(key)
    }

    fn set(&self, key: &str, secret: &Secret) -> Result<(), SecretError> {
        if self.refuse.load(Ordering::SeqCst) {
            return Err(SecretError::Unavailable("refused".to_owned()));
        }
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.inner.delete(key)
    }
}

#[test]
fn a_set_refused_after_a_good_probe_lands_in_the_file_and_leaves_launcher_toml_alone() {
    let dir = TempDir::new().unwrap();
    let os = Arc::new(RefusingStore {
        refuse: AtomicBool::new(false),
        inner: MemoryStore::new(),
    });
    let (store, backend) = open_secret_store_with(os.clone(), dir.path());
    assert_eq!(backend, SecretBackend::Os);
    let before = std::fs::read(launcher_toml(&dir)).unwrap();
    os.refuse.store(true, Ordering::SeqCst);

    let key = format!("refresh:{}", Uuid::new_v4());
    store.set(&key, &Secret::new("token")).unwrap();
    let file = FileStore::new(dir.path().join("secrets.json"));
    assert_eq!(file.get(&key).unwrap().unwrap().expose(), "token");
    assert_eq!(std::fs::read(launcher_toml(&dir)).unwrap(), before);

    let working = CountingStore::new(true);
    let (_, backend) = open_secret_store_with(working.clone(), dir.path());
    assert_eq!(backend, SecretBackend::Os);
    assert!(working.calls() > 0);
}

/// An OS store double that refuses values over `limit` bytes, like Windows.
struct LimitedStore {
    limit: usize,
    inner: MemoryStore,
}

impl SecretStore for LimitedStore {
    fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        self.inner.get(key)
    }

    fn set(&self, key: &str, secret: &Secret) -> Result<(), SecretError> {
        if secret.expose().len() > self.limit {
            return Err(SecretError::Unavailable("value too long".to_owned()));
        }
        self.inner.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.inner.delete(key)
    }
}

#[tokio::test]
async fn a_value_the_os_store_refuses_lands_in_secrets_json() {
    let env = Env::new(|_| {}).await;
    // The 5-byte probe passes; a refresh token does not.
    let os = Arc::new(LimitedStore {
        limit: 16,
        inner: MemoryStore::new(),
    });
    let (store, backend) = open_secret_store_with(os.clone(), env.data.path());
    assert_eq!(backend, SecretBackend::Os);
    let accounts = Accounts::new(env.api.clone(), env.data.path().to_owned(), store, 3);

    let active = log_in(&accounts, "Steve").await.unwrap();
    let uuid = active.info().uuid;
    let key = format!("refresh:{uuid}");
    accounts.activate(uuid).await.unwrap();

    let file = FileStore::new(env.data.path().join("secrets.json"));
    let kept = file.get(&key).unwrap().unwrap();
    assert!(kept.expose().len() > 16);
    assert!(os.get(&key).unwrap().is_none());
    // Only the first probe wrote launcher.toml; the overflow did not touch it.
    let text = std::fs::read_to_string(env.data.path().join("launcher.toml")).unwrap();
    let table: toml::Table = text.parse().unwrap();
    assert_eq!(table["secret_store"].as_str(), Some("os"));

    accounts.remove(uuid).await.unwrap();
    assert!(file.get(&key).unwrap().is_none());
    assert!(os.get(&key).unwrap().is_none());
}
