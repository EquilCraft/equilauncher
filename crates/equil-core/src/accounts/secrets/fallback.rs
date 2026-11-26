//! The OS secret store with `secrets.json` behind it for the values it refuses.

use std::sync::Arc;

use equil_api::Secret;

use super::{FileStore, Result, SecretStore};

/// The OS store first; a value it refuses (too long for Windows, a locked
/// keychain, ...) is kept in the private file instead of failing the caller.
pub(super) struct FallbackStore {
    os: Arc<dyn SecretStore>,
    file: FileStore,
}

impl FallbackStore {
    pub(super) fn new(os: Arc<dyn SecretStore>, file: FileStore) -> Self {
        Self { os, file }
    }
}

impl SecretStore for FallbackStore {
    /// The file first: it holds the newer copy after an overflow.
    fn get(&self, key: &str) -> Result<Option<Secret>> {
        match self.file.get(key)? {
            Some(secret) => Ok(Some(secret)),
            None => self.os.get(key),
        }
    }

    fn set(&self, key: &str, secret: &Secret) -> Result<()> {
        match self.os.set(key, secret) {
            Ok(()) => {
                // A copy left by an earlier overflow would shadow this one.
                // Checking first keeps an OS-only player free of the file
                // and its lock.
                if self.file.get(key)?.is_some() {
                    self.file.delete(key)?;
                }
                Ok(())
            }
            Err(refusal) => {
                // No silent loss: if the file fails too, the caller hears it,
                // and so does the log, with the refusal that led here.
                if let Err(error) = self.file.set(key, secret) {
                    tracing::warn!(
                        "the OS secret store refused {key} ({refusal}) and \
                         {} failed too ({error})",
                        self.file.path().display()
                    );
                    return Err(error);
                }
                tracing::warn!(
                    "the OS secret store refused {key} ({refusal}); \
                     it is kept in {} instead",
                    self.file.path().display()
                );
                // The stale OS copy would be older than the file's; the file
                // wins on read, so a failure here is only worth a warning.
                if let Err(error) = self.os.delete(key) {
                    tracing::warn!(
                        "the OS secret store kept an older {key} ({error}); \
                         the copy in {} takes precedence",
                        self.file.path().display()
                    );
                }
                Ok(())
            }
        }
    }

    fn delete(&self, key: &str) -> Result<()> {
        let from_file = match self.file.get(key) {
            Ok(Some(_)) => self.file.delete(key),
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        let from_os = self.os.delete(key);
        from_file.and(from_os)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::super::{MemoryStore, SecretError};
    use super::*;

    /// An OS store double: refuses values over `limit` bytes, and can refuse
    /// every `set` or fail every `delete` on demand.
    struct FakeOs {
        inner: MemoryStore,
        limit: usize,
        refuse_all: AtomicBool,
        fail_delete: AtomicBool,
    }

    impl FakeOs {
        fn new(limit: usize) -> Arc<Self> {
            Arc::new(Self {
                inner: MemoryStore::new(),
                limit,
                refuse_all: AtomicBool::new(false),
                fail_delete: AtomicBool::new(false),
            })
        }
    }

    impl SecretStore for FakeOs {
        fn get(&self, key: &str) -> Result<Option<Secret>> {
            self.inner.get(key)
        }

        fn set(&self, key: &str, secret: &Secret) -> Result<()> {
            if self.refuse_all.load(Ordering::SeqCst) {
                return Err(SecretError::Unavailable("keychain locked".to_owned()));
            }
            let len = secret.expose().len();
            if len > self.limit {
                return Err(SecretError::Keyring(keyring::Error::TooLong(
                    "password".to_owned(),
                    u32::try_from(self.limit).unwrap(),
                )));
            }
            self.inner.set(key, secret)
        }

        fn delete(&self, key: &str) -> Result<()> {
            if self.fail_delete.load(Ordering::SeqCst) {
                return Err(SecretError::Unavailable("keychain locked".to_owned()));
            }
            self.inner.delete(key)
        }
    }

    const KEY: &str = "refresh:a";
    const SHORT: &str = "short";
    const LONG: &str = "a value that is longer than the limit";

    struct Setup {
        _dir: tempfile::TempDir,
        path: PathBuf,
        os: Arc<FakeOs>,
        store: FallbackStore,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secrets.json");
        let os = FakeOs::new(16);
        let store = FallbackStore::new(os.clone(), FileStore::new(&path));
        Setup {
            _dir: dir,
            path,
            os,
            store,
        }
    }

    fn file_of(s: &Setup) -> FileStore {
        FileStore::new(&s.path)
    }

    fn text(store: &dyn SecretStore) -> Option<String> {
        store.get(KEY).unwrap().map(|s| s.expose().to_owned())
    }

    #[test]
    fn a_short_value_stays_in_the_os_store_and_makes_no_file() {
        let s = setup();
        s.store.set(KEY, &Secret::new(SHORT)).unwrap();
        assert_eq!(text(s.os.as_ref()).as_deref(), Some(SHORT));
        assert!(!s.path.exists());
        assert!(!s.path.with_file_name("secrets.json.lock").exists());
        assert_eq!(text(&s.store).as_deref(), Some(SHORT));
    }

    #[test]
    fn a_long_value_goes_to_the_file() {
        let s = setup();
        s.store.set(KEY, &Secret::new(LONG)).unwrap();
        assert_eq!(text(&file_of(&s)).as_deref(), Some(LONG));
        assert!(text(s.os.as_ref()).is_none());
        assert_eq!(text(&s.store).as_deref(), Some(LONG));
    }

    #[test]
    fn short_then_long_removes_the_stale_os_copy() {
        let s = setup();
        s.store.set(KEY, &Secret::new(SHORT)).unwrap();
        s.store.set(KEY, &Secret::new(LONG)).unwrap();
        assert!(text(s.os.as_ref()).is_none());
        assert_eq!(text(&s.store).as_deref(), Some(LONG));
    }

    #[test]
    fn long_then_short_removes_the_key_from_the_file() {
        let s = setup();
        s.store.set(KEY, &Secret::new(LONG)).unwrap();
        s.store.set(KEY, &Secret::new(SHORT)).unwrap();
        assert!(text(&file_of(&s)).is_none());
        assert_eq!(text(s.os.as_ref()).as_deref(), Some(SHORT));
        assert_eq!(text(&s.store).as_deref(), Some(SHORT));
    }

    #[test]
    fn a_key_in_both_stores_reads_from_the_file() {
        let s = setup();
        s.os.set(KEY, &Secret::new("from os")).unwrap();
        file_of(&s).set(KEY, &Secret::new("from file")).unwrap();
        assert_eq!(text(&s.store).as_deref(), Some("from file"));
    }

    #[test]
    fn a_refusal_that_is_not_about_size_goes_to_the_file() {
        let s = setup();
        s.os.refuse_all.store(true, Ordering::SeqCst);
        s.store.set(KEY, &Secret::new(SHORT)).unwrap();
        assert_eq!(text(&file_of(&s)).as_deref(), Some(SHORT));
        assert_eq!(text(&s.store).as_deref(), Some(SHORT));
    }

    #[test]
    fn a_failed_delete_of_the_stale_os_copy_is_not_an_error() {
        let s = setup();
        s.store.set(KEY, &Secret::new(SHORT)).unwrap();
        s.os.fail_delete.store(true, Ordering::SeqCst);
        s.store.set(KEY, &Secret::new(LONG)).unwrap();
        // The stale OS copy remains, but the file wins.
        assert_eq!(text(s.os.as_ref()).as_deref(), Some(SHORT));
        assert_eq!(text(&s.store).as_deref(), Some(LONG));
    }

    #[test]
    fn when_the_file_cannot_be_written_set_fails_and_the_old_value_stays() {
        let dir = tempfile::tempdir().unwrap();
        let os = FakeOs::new(16);
        // The lock creates a missing directory, so a missing directory does
        // not stop a write. A directory in the lock file's place does, while
        // reading the file still finds nothing.
        let path = dir.path().join("secrets.json");
        fs::create_dir(dir.path().join("secrets.json.lock")).unwrap();
        let store = FallbackStore::new(os.clone(), FileStore::new(path));
        store.set(KEY, &Secret::new(SHORT)).unwrap();
        assert!(store.set(KEY, &Secret::new(LONG)).is_err());
        assert_eq!(text(&store).as_deref(), Some(SHORT));
    }

    #[test]
    fn when_both_stores_refuse_the_file_error_is_returned() {
        let dir = tempfile::tempdir().unwrap();
        let os = FakeOs::new(16);
        os.refuse_all.store(true, Ordering::SeqCst);
        fs::create_dir(dir.path().join("secrets.json.lock")).unwrap();
        let store = FallbackStore::new(os, FileStore::new(dir.path().join("secrets.json")));
        let error = store.set(KEY, &Secret::new(SHORT)).unwrap_err();
        assert!(
            matches!(error, SecretError::Io(_) | SecretError::Lock(_)),
            "{error:?}"
        );
        assert!(!error.to_string().contains("keychain locked"), "{error}");
    }

    #[test]
    fn delete_removes_from_both_stores_and_twice_is_fine() {
        let s = setup();
        s.os.set(KEY, &Secret::new(SHORT)).unwrap();
        file_of(&s).set(KEY, &Secret::new(LONG)).unwrap();
        s.store.delete(KEY).unwrap();
        s.store.delete(KEY).unwrap();
        assert!(text(s.os.as_ref()).is_none());
        assert!(text(&file_of(&s)).is_none());
        assert!(text(&s.store).is_none());
    }

    #[test]
    fn deleting_a_missing_key_makes_no_file() {
        let s = setup();
        s.store.delete(KEY).unwrap();
        assert!(!s.path.exists());
        assert!(!s.path.with_file_name("secrets.json.lock").exists());
    }

    #[test]
    fn a_failing_os_delete_is_returned_after_the_file_is_cleaned() {
        let s = setup();
        file_of(&s).set(KEY, &Secret::new(LONG)).unwrap();
        s.os.fail_delete.store(true, Ordering::SeqCst);
        assert!(s.store.delete(KEY).is_err());
        assert!(text(&file_of(&s)).is_none());
    }

    #[test]
    fn a_corrupt_file_is_an_error_that_names_the_path() {
        let s = setup();
        fs::write(&s.path, "{not json").unwrap();
        let Err(SecretError::Corrupt(message)) = s.store.get(KEY) else {
            panic!("expected Corrupt");
        };
        assert!(
            message.starts_with(&s.path.display().to_string()),
            "{message}"
        );
    }
}
