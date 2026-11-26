//! Where refresh tokens live: the OS secret store, or a private file.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use equil_api::Secret;

use super::local_config::{self, SecretStorePref};
use crate::atomic::write_atomic;
use crate::locks::{FileLock, LockError, lock_path};

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("the OS secret store failed: {0}")]
    Keyring(#[from] keyring::Error),
    #[error("the OS secret store cannot be started: {0}")]
    Unavailable(String),
    #[error("the secrets file failed: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error("a stored secret is unreadable: {0}")]
    Corrupt(String),
}

pub type Result<T> = std::result::Result<T, SecretError>;

/// A key-value store for secrets. Keys are `refresh:<uuid>`.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Secret>>;
    fn set(&self, key: &str, secret: &Secret) -> Result<()>;
    /// Deleting a missing key is not an error.
    fn delete(&self, key: &str) -> Result<()>;
}

/// Which store [`open_secret_store`] ended up with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretBackend {
    /// The OS secret store.
    Os,
    /// A plain file in the data directory: tell the player.
    File,
}

mod windows_value;

/// The OS secret store through `keyring`; one entry per key under `service`.
#[derive(Debug, Clone)]
pub struct KeyringStore {
    service: String,
    encoding: ValueEncoding,
}

/// How a value is handed to keyring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueEncoding {
    /// `get_password`/`set_password`: macOS and the Secret Service store UTF-8.
    Text,
    /// Marked UTF-8 through the byte API; see `windows_value`.
    MarkedUtf8,
}

impl KeyringStore {
    pub fn new(service: &str) -> Self {
        Self {
            service: service.to_owned(),
            encoding: if cfg!(windows) {
                ValueEncoding::MarkedUtf8
            } else {
                ValueEncoding::Text
            },
        }
    }

    fn entry(&self, key: &str) -> Result<keyring::Entry> {
        match keyring::Entry::new(&self.service, key) {
            Ok(entry) => Ok(entry),
            // `keyring` hides why its store could not start behind
            // "no default store"; the status keeps the real cause.
            Err(keyring::Error::NoDefaultStore) => {
                Err(start_failure(keyring::Entry::store_status())
                    .unwrap_or(SecretError::Keyring(keyring::Error::NoDefaultStore)))
            }
            Err(e) => Err(e.into()),
        }
    }
}

/// The error of a store that failed to start, if `status` says so.
fn start_failure(status: &keyring::Result<()>) -> Option<SecretError> {
    status
        .as_ref()
        .err()
        .map(|cause| SecretError::Unavailable(cause.to_string()))
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<Secret>> {
        let entry = self.entry(key)?;
        let value = match self.encoding {
            ValueEncoding::Text => entry.get_password(),
            ValueEncoding::MarkedUtf8 => match entry.get_secret() {
                Ok(bytes) => windows_value::decode(&bytes).map(Ok)?,
                Err(e) => Err(e),
            },
        };
        match value {
            Ok(value) => Ok(Some(Secret::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn set(&self, key: &str, secret: &Secret) -> Result<()> {
        let entry = self.entry(key)?;
        match self.encoding {
            ValueEncoding::Text => entry.set_password(secret.expose())?,
            ValueEncoding::MarkedUtf8 => {
                entry.set_secret(&windows_value::encode(secret.expose()))?
            }
        }
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<()> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// A JSON map in a file, replaced atomically; unix mode 0600. Mutations take
/// a lock file next to it, so several processes can share one file.
#[derive(Debug, Clone)]
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Result<BTreeMap<String, Secret>> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| SecretError::Corrupt(format!("{}: {e}", self.path.display()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn write(&self, map: &BTreeMap<String, Secret>) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(map)
            .map_err(|e| SecretError::Corrupt(format!("{}: {e}", self.path.display())))?;
        Ok(write_atomic(&self.path, &bytes, true)?)
    }

    fn lock(&self) -> Result<FileLock> {
        let mut name = self.path.as_os_str().to_owned();
        name.push(".lock");
        Ok(lock_path(Path::new(&name))?)
    }
}

impl SecretStore for FileStore {
    fn get(&self, key: &str) -> Result<Option<Secret>> {
        Ok(self.read()?.remove(key))
    }

    fn set(&self, key: &str, secret: &Secret) -> Result<()> {
        let _lock = self.lock()?;
        let mut map = self.read()?;
        map.insert(key.to_owned(), secret.clone());
        self.write(&map)
    }

    fn delete(&self, key: &str) -> Result<()> {
        let _lock = self.lock()?;
        let mut map = self.read()?;
        if map.remove(key).is_some() {
            self.write(&map)?;
        }
        Ok(())
    }
}

/// Secrets in memory only; for tests and short-lived tools.
#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<HashMap<String, Secret>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Secret>> {
        self.map.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore")
            .field("keys", &self.map().len())
            .finish()
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<Secret>> {
        Ok(self.map().get(key).cloned())
    }

    fn set(&self, key: &str, secret: &Secret) -> Result<()> {
        self.map().insert(key.to_owned(), secret.clone());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<()> {
        self.map().remove(key);
        Ok(())
    }
}

mod fallback;

const PROBE_KEY: &str = "probe";

/// Writes, reads and deletes a probe key; any failure means the store is not
/// usable here (no Secret Service daemon, a locked keychain, ...).
fn probe(store: &dyn SecretStore) -> Result<()> {
    let probe = Secret::new("probe");
    store.set(PROBE_KEY, &probe)?;
    let read = store.get(PROBE_KEY);
    store.delete(PROBE_KEY)?;
    match read? {
        Some(value) if value == probe => Ok(()),
        _ => Err(SecretError::Corrupt(
            "the OS secret store did not return the probe".to_owned(),
        )),
    }
}

/// The OS secret store when it works, else `<dir>/secrets.json` and a warning.
/// The first working probe and any failed probe are remembered in
/// `<dir>/launcher.toml`. A working OS store keeps `<dir>/secrets.json` behind
/// it for the values it refuses.
pub fn open_secret_store(project_name: &str, dir: &Path) -> (Arc<dyn SecretStore>, SecretBackend) {
    let keyring = KeyringStore::new(&format!("equilauncher {project_name}"));
    open_secret_store_with(Arc::new(keyring), dir)
}

/// [`open_secret_store`] with the OS store given. The `secret_store` key of
/// `<dir>/launcher.toml` decides:
/// - no file or no key: probe `os`, and write the result: `"os"` when it
///   works, `"file"` (and use the file) when it fails. Other keys are kept and
///   a failed write only warns;
/// - `"file"`: `os` is never called;
/// - `"os"`: probe `os` at every start; when it works the file stays
///   byte-identical, when it fails `"file"` replaces the value and the file is
///   used from then on;
/// - an invalid value (`"keychain"`, `5`): a warning, then probe as for
///   `"os"`; a working probe leaves the file alone, a failed one writes
///   `"file"` over the value;
/// - a file that cannot be read or is not TOML: a warning, then probe as for
///   `"os"`; the file is never rewritten, so the probe repeats at every start.
///
/// After a good probe the result is [`SecretBackend::Os`], and a value the OS
/// store refuses (over the Windows limit, or any `set` error) lands in
/// `<dir>/secrets.json` instead of failing. That never writes `launcher.toml`:
/// only a failed probe switches the machine to the file.
pub fn open_secret_store_with(
    os: Arc<dyn SecretStore>,
    dir: &Path,
) -> (Arc<dyn SecretStore>, SecretBackend) {
    let pref = local_config::read_pref(dir);
    let file = || -> (Arc<dyn SecretStore>, SecretBackend) {
        (
            Arc::new(FileStore::new(dir.join("secrets.json"))),
            SecretBackend::File,
        )
    };
    if pref == SecretStorePref::File {
        return file();
    }
    match probe(os.as_ref()) {
        Ok(()) => {
            if pref == SecretStorePref::Unset {
                local_config::remember(dir, SecretStorePref::Os);
            }
            (
                Arc::new(fallback::FallbackStore::new(
                    os,
                    FileStore::new(dir.join("secrets.json")),
                )),
                SecretBackend::Os,
            )
        }
        Err(error) => {
            tracing::warn!(
                "the OS secret store is unavailable ({error}); \
                 refresh tokens go to a private file in the data directory instead"
            );
            // Every pref that reached the probe: a failure switches the
            // machine to the file for good. `remember` leaves a file it
            // cannot read or parse alone.
            local_config::remember(dir, SecretStorePref::File);
            file()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyring_store_encodes_marked_utf8_only_on_windows() {
        assert_eq!(
            KeyringStore::new("x").encoding == ValueEncoding::MarkedUtf8,
            cfg!(windows)
        );
    }

    fn exercise(store: &dyn SecretStore) {
        assert!(store.get("refresh:a").unwrap().is_none());
        store.set("refresh:a", &Secret::new("one")).unwrap();
        store.set("refresh:b", &Secret::new("two")).unwrap();
        store.set("refresh:a", &Secret::new("three")).unwrap();
        assert_eq!(store.get("refresh:a").unwrap().unwrap().expose(), "three");
        assert_eq!(store.get("refresh:b").unwrap().unwrap().expose(), "two");
        store.delete("refresh:a").unwrap();
        store.delete("refresh:a").unwrap();
        assert!(store.get("refresh:a").unwrap().is_none());
        assert_eq!(store.get("refresh:b").unwrap().unwrap().expose(), "two");
    }

    #[test]
    fn memory_store() {
        let store = MemoryStore::new();
        exercise(&store);
        store.set("k", &Secret::new("hunter2")).unwrap();
        assert!(!format!("{store:?}").contains("hunter2"));
    }

    #[test]
    fn file_store_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.json");
        exercise(&FileStore::new(&path));

        FileStore::new(&path)
            .set("refresh:c", &Secret::new("kept"))
            .unwrap();
        let fresh = FileStore::new(&path);
        assert_eq!(fresh.get("refresh:c").unwrap().unwrap().expose(), "kept");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("refresh:c"));

        // No temp files are left behind.
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".tmp")), "{names:?}");
    }

    #[cfg(unix)]
    #[test]
    fn file_store_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.json");
        let store = FileStore::new(&path);
        store.set("k", &Secret::new("v")).unwrap();
        store.set("k", &Secret::new("w")).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_corrupt_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.json");
        fs::write(&path, "{not json").unwrap();
        let store = FileStore::new(&path);
        assert!(matches!(store.get("k"), Err(SecretError::Corrupt(_))));
    }

    #[test]
    fn a_failed_start_reports_its_cause() {
        assert!(start_failure(&Ok(())).is_none());
        let failed = Err(keyring::Error::Invalid("bus".to_owned(), "gone".to_owned()));
        let message = start_failure(&failed).unwrap().to_string();
        assert!(
            message.contains("bus") && message.contains("gone"),
            "{message}"
        );
    }

    struct Broken;

    impl SecretStore for Broken {
        fn get(&self, _: &str) -> Result<Option<Secret>> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &Secret) -> Result<()> {
            Err(SecretError::Corrupt("no daemon".to_owned()))
        }
        fn delete(&self, _: &str) -> Result<()> {
            Ok(())
        }
    }

    /// Takes every write and returns nothing.
    struct Forgetful;

    impl SecretStore for Forgetful {
        fn get(&self, _: &str) -> Result<Option<Secret>> {
            Ok(None)
        }
        fn set(&self, _: &str, _: &Secret) -> Result<()> {
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_probe_mismatch_names_the_os_store() {
        let error = probe(&Forgetful).unwrap_err();
        assert!(matches!(error, SecretError::Corrupt(_)));
        let message = error.to_string();
        assert!(message.contains("the OS secret store"), "{message}");
        assert!(!message.contains("secrets file"), "{message}");
    }

    #[test]
    fn the_probe_accepts_a_working_store_and_rejects_a_broken_one() {
        let memory = MemoryStore::new();
        probe(&memory).unwrap();
        assert!(memory.get(PROBE_KEY).unwrap().is_none());
        assert!(probe(&Broken).is_err());
    }
}
