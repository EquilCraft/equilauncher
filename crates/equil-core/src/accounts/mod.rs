//! Accounts: server-driven login, refresh tokens in a secret store, short
//! access tokens and switching between accounts.
//!
//! Switching is [`Accounts::activate`] of another uuid. Every
//! [`ActiveAccount`] is an independent handle, so a running game keeps the
//! one it started with.

mod local_config;
mod login;
pub mod secrets;
mod store;

use std::fmt;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use equil_api::Secret;
use equil_api::client::{ApiClient, ClientError};
use equil_api::wire::Tokens;
use url::Url;
use uuid::Uuid;

pub use login::{LoginFlow, LoginProgress};
pub use secrets::{
    FileStore, KeyringStore, MemoryStore, SecretBackend, SecretError, SecretStore,
    open_secret_store, open_secret_store_with,
};
pub use store::AccountInfo;

use crate::locks::{FileLock, LockError, lock_path_async};

/// An access token is refreshed this long before it expires.
const EXPIRY_MARGIN: Duration = Duration::from_secs(30);

const LOCK_FILE: &str = "accounts.lock";
const ACCOUNTS_FILE: &str = "accounts.json";

#[derive(Debug, thiserror::Error)]
pub enum AccountsError {
    /// A backend error; its message is for the player.
    #[error("{0}")]
    Api(#[from] ClientError),
    #[error("at most {max} accounts are allowed; remove one first")]
    TooManyAccounts { max: usize },
    /// The backend rejected the refresh token, or it is gone: log in again.
    #[error("the session has expired, log in again")]
    SessionExpired,
    #[error("unknown account {0}")]
    UnknownAccount(Uuid),
    #[error("the login flow is not waiting for input: call start first")]
    NotStarted,
    #[error(transparent)]
    Secrets(#[from] SecretError),
    #[error("accounts storage failed: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error("accounts.json is unreadable: {0}")]
    Corrupt(String),
}

fn refresh_key(uuid: Uuid) -> String {
    format!("refresh:{uuid}")
}

pub(crate) struct Shared {
    api: ApiClient,
    dir: PathBuf,
    secrets: Arc<dyn SecretStore>,
    max_accounts: usize,
}

impl Shared {
    fn accounts_path(&self) -> PathBuf {
        self.dir.join(ACCOUNTS_FILE)
    }

    /// The secret store may block, and the OS one starts its own runtime, so
    /// it never runs on an async worker.
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dyn SecretStore) -> Result<T, SecretError> + Send + 'static,
    ) -> Result<T, AccountsError> {
        let store = Arc::clone(&self.secrets);
        tokio::task::spawn_blocking(move || f(store.as_ref()))
            .await
            .map_err(|e| AccountsError::Io(io::Error::other(e)))?
            .map_err(AccountsError::from)
    }

    async fn secret_get(&self, key: &str) -> Result<Option<Secret>, AccountsError> {
        let key = key.to_owned();
        self.blocking(move |s| s.get(&key)).await
    }

    async fn secret_set(&self, key: &str, secret: &Secret) -> Result<(), AccountsError> {
        let (key, secret) = (key.to_owned(), secret.clone());
        self.blocking(move |s| s.set(&key, &secret)).await
    }

    async fn secret_delete(&self, key: &str) -> Result<(), AccountsError> {
        let key = key.to_owned();
        self.blocking(move |s| s.delete(&key)).await
    }

    async fn lock(&self) -> Result<FileLock, AccountsError> {
        Ok(lock_path_async(&self.dir.join(LOCK_FILE)).await?)
    }

    fn list(&self) -> Result<Vec<AccountInfo>, AccountsError> {
        store::load(&self.accounts_path())
    }

    async fn save_skin_url(
        &self,
        info: &mut AccountInfo,
        skin_url: Option<Url>,
    ) -> Result<(), AccountsError> {
        let _lock = self.lock().await?;
        let mut accounts = self.list()?;
        let saved = accounts
            .iter_mut()
            .find(|row| row.uuid == info.uuid)
            .ok_or(AccountsError::UnknownAccount(info.uuid))?;
        // A login or another activation may have saved a newer URL.
        let changed = saved.skin_url == info.skin_url;
        if changed {
            saved.skin_url = skin_url;
        }
        info.skin_url.clone_from(&saved.skin_url);
        if changed {
            store::save(&self.accounts_path(), &accounts)?;
        }
        Ok(())
    }

    /// A handle for `info`, with an access token already in hand or not.
    fn active(self: &Arc<Self>, info: AccountInfo, tokens: Option<&Tokens>) -> ActiveAccount {
        ActiveAccount {
            info,
            inner: Arc::new(ActiveInner {
                shared: Arc::clone(self),
                cached: tokio::sync::Mutex::new(tokens.map(Cached::new)),
            }),
        }
    }

    /// Best-effort logout: failures are only logged, never tokens.
    async fn logout_quietly(&self, access: &Secret, refresh: &Secret) {
        if let Err(error) = self.api.logout(access, refresh).await {
            tracing::debug!("logout at the backend failed: {error}");
        }
    }
}

/// The accounts of one data directory.
#[derive(Clone)]
pub struct Accounts {
    shared: Arc<Shared>,
}

impl fmt::Debug for Accounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Accounts")
            .field("dir", &self.shared.dir)
            .field("max_accounts", &self.shared.max_accounts)
            .finish()
    }
}

impl Accounts {
    pub fn new(
        api: ApiClient,
        dir: PathBuf,
        secrets: Arc<dyn SecretStore>,
        max_accounts: usize,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                api,
                dir,
                secrets,
                max_accounts,
            }),
        }
    }

    /// The known accounts in the order they were added.
    pub fn list(&self) -> Result<Vec<AccountInfo>, AccountsError> {
        self.shared.list()
    }

    /// Starts a login; nothing is sent until [`LoginFlow::start`].
    pub fn begin_login(&self) -> LoginFlow {
        LoginFlow::new(Arc::clone(&self.shared))
    }

    /// Makes `uuid` the account to use: refreshes its tokens now, so an
    /// expired session shows up here as [`AccountsError::SessionExpired`].
    /// Also updates the saved skin URL when the backend returns it.
    /// Handles given out earlier are not affected.
    pub async fn activate(&self, uuid: Uuid) -> Result<ActiveAccount, AccountsError> {
        let info = self
            .shared
            .list()?
            .into_iter()
            .find(|a| a.uuid == uuid)
            .ok_or(AccountsError::UnknownAccount(uuid))?;
        let mut account = self.shared.active(info, None);
        let token = account.access_token().await?;
        match self.shared.api.account(&token).await {
            Ok(fresh) if fresh.uuid == uuid => {
                if fresh.skin_url != account.info.skin_url {
                    self.shared
                        .save_skin_url(&mut account.info, fresh.skin_url)
                        .await?;
                }
            }
            Ok(_) => tracing::warn!("the backend returned a different account for {uuid}"),
            // A failed lookup leaves the saved skin available.
            Err(_) => tracing::debug!("cannot refresh the skin URL of {uuid}"),
        }
        Ok(account)
    }

    /// Logs `uuid` out at the backend (best effort) and forgets it.
    pub async fn remove(&self, uuid: Uuid) -> Result<(), AccountsError> {
        let info = self
            .shared
            .list()?
            .into_iter()
            .find(|a| a.uuid == uuid)
            .ok_or(AccountsError::UnknownAccount(uuid))?;
        let account = self.shared.active(info, None);
        if let Err(error) = account.logout_at_backend().await {
            tracing::debug!("logout at the backend failed: {error}");
        }

        let _lock = self.shared.lock().await?;
        self.shared.secret_delete(&refresh_key(uuid)).await?;
        let mut accounts = self.shared.list()?;
        accounts.retain(|a| a.uuid != uuid);
        store::save(&self.shared.accounts_path(), &accounts)
    }
}

struct Cached {
    token: Secret,
    expires_at: Instant,
}

impl Cached {
    fn new(tokens: &Tokens) -> Self {
        let now = Instant::now();
        Self {
            token: tokens.access_token.clone(),
            // An unrepresentable expiry counts as already expired.
            expires_at: now
                .checked_add(Duration::from_secs(tokens.expires_in))
                .unwrap_or(now),
        }
    }

    fn fresh(&self) -> bool {
        Instant::now() + EXPIRY_MARGIN < self.expires_at
    }
}

struct ActiveInner {
    shared: Arc<Shared>,
    cached: tokio::sync::Mutex<Option<Cached>>,
}

/// A signed-in account. Cloning shares the cached access token.
#[derive(Clone)]
pub struct ActiveAccount {
    info: AccountInfo,
    inner: Arc<ActiveInner>,
}

impl fmt::Debug for ActiveAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveAccount")
            .field("uuid", &self.info.uuid)
            .field("username", &self.info.username)
            .finish_non_exhaustive()
    }
}

impl ActiveAccount {
    pub fn info(&self) -> &AccountInfo {
        &self.info
    }

    /// The cached access token, or a refreshed one when it expires within 30
    /// seconds.
    pub async fn access_token(&self) -> Result<Secret, AccountsError> {
        let mut cached = self.inner.cached.lock().await;
        match cached.as_ref() {
            Some(c) if c.fresh() => Ok(c.token.clone()),
            _ => self.refresh(&mut cached).await,
        }
    }

    /// Runs `f` with the access token. When the backend answers 401 the token
    /// is refreshed once and `f` runs again.
    pub async fn authorized<T, F, Fut>(&self, f: F) -> Result<T, AccountsError>
    where
        F: Fn(Secret) -> Fut,
        Fut: Future<Output = Result<T, ClientError>>,
    {
        let token = self.access_token().await?;
        match f(token.clone()).await {
            Err(error) if error.is_unauthorized() => {
                let token = {
                    let mut cached = self.inner.cached.lock().await;
                    match cached.as_ref() {
                        // Another task already replaced the rejected token.
                        Some(c) if c.token != token => c.token.clone(),
                        _ => self.refresh(&mut cached).await?,
                    }
                };
                Ok(f(token).await?)
            }
            other => Ok(other?),
        }
    }

    /// Refreshes under the directory lock with the current stored refresh
    /// token (another process may have rotated it), then stores the new one.
    async fn refresh(&self, cached: &mut Option<Cached>) -> Result<Secret, AccountsError> {
        let shared = &self.inner.shared;
        let key = refresh_key(self.info.uuid);
        let _lock = shared.lock().await?;
        let current = shared
            .secret_get(&key)
            .await?
            .ok_or(AccountsError::SessionExpired)?;
        let tokens = match shared.api.refresh(&current).await {
            Ok(tokens) => tokens,
            Err(ClientError::Api { status, .. } | ClientError::Status { status })
                if matches!(status, 400 | 401 | 403) =>
            {
                return Err(AccountsError::SessionExpired);
            }
            Err(error) => return Err(error.into()),
        };
        shared.secret_set(&key, &tokens.refresh_token).await?;
        let fresh = Cached::new(&tokens);
        let token = fresh.token.clone();
        *cached = Some(fresh);
        Ok(token)
    }

    /// Refreshes, then logs out with the rotated refresh token.
    async fn logout_at_backend(&self) -> Result<(), AccountsError> {
        let access = {
            let mut cached = self.inner.cached.lock().await;
            self.refresh(&mut cached).await?
        };
        let shared = &self.inner.shared;
        let refresh = shared
            .secret_get(&refresh_key(self.info.uuid))
            .await?
            .ok_or(AccountsError::SessionExpired)?;
        shared.logout_quietly(&access, &refresh).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Panicking;

    impl SecretStore for Panicking {
        fn get(&self, _: &str) -> Result<Option<Secret>, SecretError> {
            panic!("the store broke");
        }
        fn set(&self, _: &str, _: &Secret) -> Result<(), SecretError> {
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), SecretError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_secret_store_that_panics_is_an_accounts_storage_error() {
        let api = ApiClient::new(url::Url::parse("http://127.0.0.1:1/").unwrap()).unwrap();
        let shared = Shared {
            api,
            dir: PathBuf::new(),
            secrets: Arc::new(Panicking),
            max_accounts: 3,
        };
        let error = shared.secret_get("k").await.unwrap_err();
        assert!(matches!(error, AccountsError::Io(_)), "{error:?}");
    }
}
