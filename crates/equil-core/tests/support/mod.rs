//! Shared test support: a fixture client repository, its publication and a
//! demo backend on a free port. No test touches the real network.

// Each test binary uses a subset of these helpers.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use equil_api::client::ApiClient;
use equil_api::wire::StepKind;
use equil_core::accounts::{Accounts, ActiveAccount, LoginProgress};
use equil_format::platform::Platform;
use equil_format::sign::SecretKey;
use equil_publisher::publish::{PublishOptions, publish};
use equil_publisher::serve::{RunningServer, ServeOptions, spawn};
use equil_publisher::storage::open_store;
use tempfile::TempDir;

const MAIN_TOML: &str = r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]

[java]
dir = "runtimes/java17"
executable = "bin/java"
"#;

/// A client repository on disk: one profile `main` with a library, a config
/// and an executable script, plus the Java runtime `runtimes/java17` of
/// linux-x86_64. There is no `minecraft_version`, so Mojang is never contacted.
pub struct FixtureRepo {
    _dir: TempDir,
    pub root: PathBuf,
}

impl FixtureRepo {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let repo = Self { _dir: dir, root };
        repo.write("main/profile.toml", MAIN_TOML.as_bytes());
        repo.write("main/client/libraries/lib.jar", b"library");
        repo.write("main/client/config/options.txt", b"fov=70");
        repo.write("main/client/run.sh", b"#!/bin/sh\n");
        repo.write("runtimes/java17-linux-x86_64/bin/java", b"#!java17");
        repo.write("runtimes/java17-linux-x86_64/lib/modules", b"java modules");
        #[cfg(unix)]
        {
            repo.set_mode("main/client/run.sh", 0o755);
            repo.set_mode("runtimes/java17-linux-x86_64/bin/java", 0o755);
        }
        repo
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        let mut out = self.root.clone();
        out.extend(rel.split('/'));
        out
    }

    pub fn write(&self, rel: &str, content: &[u8]) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[cfg(unix)]
    pub fn set_mode(&self, rel: &str, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(self.path(rel), fs::Permissions::from_mode(mode)).unwrap();
    }
}

/// The signing key of every fixture publication.
pub fn signing_key() -> SecretKey {
    SecretKey::from_base64("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=").unwrap()
}

/// Publishes `repo` into a new storage directory.
pub async fn publish_fixture(repo: &FixtureRepo) -> (TempDir, SecretKey) {
    let storage = tempfile::tempdir().unwrap();
    let store = open_store(storage.path().to_str().unwrap()).unwrap();
    let key = signing_key();
    publish(store, &PublishOptions::new(repo.root.clone(), key.clone()))
        .await
        .unwrap();
    (storage, key)
}

/// Starts the demo backend over `storage` on a free port. `adjust` edits the
/// default options (no extra step, 900 s access tokens, 300 s sessions, no
/// testers, 300 s ref keys).
pub async fn start_backend(
    storage: &TempDir,
    adjust: impl FnOnce(&mut ServeOptions),
) -> (RunningServer, ApiClient) {
    let mut options = ServeOptions {
        storage_dir: storage.path().to_owned(),
        bind: "127.0.0.1:0".parse().unwrap(),
        extra_step: None,
        access_ttl: Duration::from_secs(900),
        session_ttl: Duration::from_secs(300),
        testers: BTreeSet::new(),
        ref_key_ttl: Duration::from_secs(300),
    };
    adjust(&mut options);
    let server = spawn(options).await.unwrap();
    let client = ApiClient::new(server.base_url.clone()).unwrap();
    (server, client)
}

pub const PROFILE: &str = r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]
strict = ["libraries", "mods"]
jvm_args = ["-Xmx${max_memory}M", "-Dauth=${auth_url}"]
game_args = ["--username", "${username}", "--accessToken", "${access_token}"]

[java]
dir = "runtimes/java17"
executable = "bin/java"
"#;

/// The repo-relative Java runtime of the platform the test runs on.
pub fn runtime_dir() -> String {
    format!("runtimes/java17-{}", Platform::current().unwrap())
}

/// Records its arguments one per line in `args.txt`, the variable
/// `EQUIL_HOOK_TEST` in `env.txt` (empty when unset) and then `started`. When
/// `wait` exists in the working directory it keeps running until `stop` does
/// (at most 20 s).
pub const STUB_JAVA: &str = r#"#!/bin/sh
printf '%s\n' "$@" > args.txt
printf '%s' "$EQUIL_HOOK_TEST" > env.txt
echo out-line
echo err-line >&2
: > started
if [ -f wait ]; then
  i=0
  while [ ! -f stop ] && [ $i -lt 200 ]; do
    sleep 0.1
    i=$((i + 1))
  done
fi
exit 0
"#;

/// [`FixtureRepo`] whose profile `main` is `profile` and whose Java runtime is
/// the [`STUB_JAVA`] script of this platform.
pub fn stub_repo(profile: &str) -> FixtureRepo {
    let repo = FixtureRepo::new();
    repo.write("main/profile.toml", profile.as_bytes());
    let runtime = runtime_dir();
    repo.write(&format!("{runtime}/bin/java"), STUB_JAVA.as_bytes());
    repo.write(&format!("{runtime}/lib/modules"), b"java modules");
    #[cfg(unix)]
    repo.set_mode(&format!("{runtime}/bin/java"), 0o755);
    repo
}

/// Logs `username` in through the demo backend's form step.
pub async fn log_in(accounts: &Accounts, username: &str) -> ActiveAccount {
    let mut flow = accounts.begin_login();
    let LoginProgress::Step(step) = flow.start().await.unwrap() else {
        panic!("the first call must return a step");
    };
    assert_eq!(step.kind, StepKind::Form);
    let values: BTreeMap<String, String> = [("username", username), ("password", "pw")]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    match flow.submit(values).await.unwrap() {
        LoginProgress::Done(account) => account,
        LoginProgress::Step(step) => panic!("unexpected step {step:?}"),
    }
}
