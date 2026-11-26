// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

//! Opens the real OS secret store through `open_secret_store`.
//!
//! Opt-in: `EQUIL_TEST_OS_SECRET_STORE` names the backend the platform must
//! end up with, `os` or `file`. Unset, the test prints `skipped` and passes;
//! any other value fails. `os` mode writes to the real store of the session
//! (under a throwaway service name): run it only in CI or through
//! `.github/scripts/secret-store-keyring.sh`, never on a desktop.
//!
//! It also checks long values: a 2000-character token fits the Windows
//! Credential Manager (2560 bytes) and stays out of `secrets.json`; a
//! 3000-character one does not fit there, so `secrets.json` holds it on
//! Windows and, in `os` mode, nowhere else. In `os` mode it reads back a value
//! written the way 1.0.0 wrote it (`set_password`, UTF-16 on Windows).

use std::fs;
use std::sync::Arc;

use equil_api::Secret;
use equil_core::accounts::{SecretBackend, SecretStore, open_secret_store};
use uuid::Uuid;

const ENV: &str = "EQUIL_TEST_OS_SECRET_STORE";

/// Deletes the key when the test ends, also when an assertion fails.
struct DeleteOnDrop {
    store: Arc<dyn SecretStore>,
    key: String,
}

impl Drop for DeleteOnDrop {
    fn drop(&mut self) {
        // Best effort: the test outcome must not hide behind a cleanup error.
        let _ = self.store.delete(&self.key);
    }
}

fn expected_backend() -> Option<SecretBackend> {
    match std::env::var(ENV) {
        Err(std::env::VarError::NotPresent) => None,
        Ok(value) if value == "os" => Some(SecretBackend::Os),
        Ok(value) if value == "file" => Some(SecretBackend::File),
        other => panic!("{ENV} must be `os` or `file`, got {other:?}"),
    }
}

#[test]
fn the_platform_gets_the_expected_secret_store() {
    let Some(expected) = expected_backend() else {
        println!("skipped: {ENV} is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let project = format!("equil-test-{}", Uuid::new_v4().simple());
    let (store, backend) = open_secret_store(&project, dir.path());
    assert_eq!(backend, expected, "the secret store backend");

    let guard = |key: &str| DeleteOnDrop {
        store: store.clone(),
        key: key.to_owned(),
    };
    let held = || fs::read_to_string(dir.path().join("secrets.json")).unwrap_or_default();

    let key = format!("refresh:{}", Uuid::new_v4());
    let _guard = guard(&key);
    let token = "r".repeat(1024);
    let other = "s".repeat(1024);

    assert!(store.get(&key).unwrap().is_none());
    store.set(&key, &Secret::new(token.clone())).unwrap();
    assert_eq!(store.get(&key).unwrap().unwrap().expose(), token);
    if backend == SecretBackend::File {
        assert!(held().contains(&token), "secrets.json holds the token");
    }
    store.set(&key, &Secret::new(other.clone())).unwrap();
    assert_eq!(store.get(&key).unwrap().unwrap().expose(), other);
    store.delete(&key).unwrap();
    assert!(store.get(&key).unwrap().is_none());

    // 2000 characters fit the Credential Manager; 3000 do not.
    let medium_key = format!("refresh:{}", Uuid::new_v4());
    let _medium_guard = guard(&medium_key);
    let medium = "m".repeat(2000);
    store
        .set(&medium_key, &Secret::new(medium.clone()))
        .unwrap();
    assert_eq!(store.get(&medium_key).unwrap().unwrap().expose(), medium);
    assert_eq!(
        held().contains(&medium),
        backend == SecretBackend::File,
        "secrets.json and the 2000-character token"
    );

    let long_key = format!("refresh:{}", Uuid::new_v4());
    let _long_guard = guard(&long_key);
    let long = "l".repeat(3000);
    store.set(&long_key, &Secret::new(long.clone())).unwrap();
    assert_eq!(store.get(&long_key).unwrap().unwrap().expose(), long);
    assert_eq!(
        held().contains(&long),
        backend == SecretBackend::File || cfg!(windows),
        "secrets.json and the 3000-character token"
    );

    store.delete(&medium_key).unwrap();
    store.delete(&long_key).unwrap();
    assert!(store.get(&medium_key).unwrap().is_none());
    assert!(store.get(&long_key).unwrap().is_none());
    let left = held();
    assert!(
        !left.contains(&medium) && !left.contains(&long),
        "secrets.json holds neither token after the delete"
    );

    if backend == SecretBackend::Os {
        // 1.0.0 wrote the value with `set_password` under this service.
        let legacy_key = format!("refresh:{}", Uuid::new_v4());
        let _legacy_guard = guard(&legacy_key);
        let legacy = "o".repeat(512);
        keyring::Entry::new(&format!("equilauncher {project}"), &legacy_key)
            .unwrap()
            .set_password(&legacy)
            .unwrap();
        assert_eq!(store.get(&legacy_key).unwrap().unwrap().expose(), legacy);
    }

    if backend == SecretBackend::File {
        let config = fs::read_to_string(dir.path().join("launcher.toml")).unwrap();
        assert!(
            config.contains("secret_store = \"file\""),
            "launcher.toml remembers the fallback: {config}"
        );
    }
    println!("secret store: {backend:?} as expected");
}
