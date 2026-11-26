//! Everything the demo backend remembers: login flows, accounts and tokens.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use equil_api::Secret;
use equil_api::wire::{Account, Tokens};
use equil_format::paths::ProfileId;
use url::Url;
use uuid::Uuid;

use super::ExtraStep;
use super::sessions::Sessions;

pub(crate) struct AppState {
    pub base_url: Url,
    pub storage_dir: PathBuf,
    pub extra_step: Option<ExtraStep>,
    pub sessions: Sessions,
    access_ttl: Duration,
    /// Usernames that may list and play test servers.
    testers: BTreeSet<String>,
    ref_key_ttl: Duration,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// The users that logged in; a username always maps to the UUID of
    /// `uuid_of`.
    users: HashMap<String, Uuid>,
    flows: HashMap<String, Flow>,
    access: HashMap<String, Access>,
    /// Refresh token -> username.
    refresh: HashMap<String, String>,
    /// Key -> the test profile it opens, until it expires.
    ref_keys: HashMap<String, RefKey>,
}

struct RefKey {
    id: ProfileId,
    expires_at: Instant,
}

enum Flow {
    /// Waiting for the username and password.
    Credentials,
    /// Waiting for the extra step; `confirmed` is for the external step.
    Extra { username: String, confirmed: bool },
}

struct Access {
    username: String,
    expires_at: Instant,
    /// The refresh token this access token was issued with.
    refresh: String,
}

/// What the login flow wants next.
pub(crate) enum Next {
    Extra(ExtraStep),
    Done(Account),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FlowError {
    UnknownFlow,
    MissingUsername,
    MissingField(&'static str),
}

impl AppState {
    pub fn new(
        base_url: Url,
        storage_dir: PathBuf,
        extra_step: Option<ExtraStep>,
        access_ttl: Duration,
        session_ttl: Duration,
        testers: BTreeSet<String>,
        ref_key_ttl: Duration,
    ) -> Self {
        Self {
            base_url,
            storage_dir,
            extra_step,
            sessions: Sessions::new(session_ttl),
            access_ttl,
            testers,
            ref_key_ttl,
            inner: Mutex::default(),
        }
    }

    // No code path panics while holding the lock; a poisoned lock still holds
    // consistent data.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_tester(&self, username: &str) -> bool {
        self.testers.contains(username)
    }

    /// A new key for the ref of test profile `id`; expired keys are dropped.
    pub fn issue_ref_key(&self, id: &ProfileId) -> String {
        let key = random_hex();
        let now = Instant::now();
        let mut inner = self.lock();
        inner.ref_keys.retain(|_, known| known.expires_at > now);
        inner.ref_keys.insert(
            key.clone(),
            RefKey {
                id: id.clone(),
                expires_at: now + self.ref_key_ttl,
            },
        );
        key
    }

    /// Whether `key` is live and opens the ref of `id`.
    pub fn ref_key_opens(&self, key: &str, id: &ProfileId) -> bool {
        self.lock()
            .ref_keys
            .get(key)
            .is_some_and(|known| known.id == *id && known.expires_at > Instant::now())
    }

    pub fn new_flow(&self) -> String {
        let id = format!("f-{}", random_hex());
        self.lock().flows.insert(id.clone(), Flow::Credentials);
        id
    }

    /// Feeds one login call into a flow.
    pub fn advance(
        &self,
        flow_id: &str,
        values: &BTreeMap<String, String>,
    ) -> Result<Next, FlowError> {
        let mut inner = self.lock();
        let flow = inner.flows.get_mut(flow_id).ok_or(FlowError::UnknownFlow)?;
        let username = match flow {
            Flow::Credentials => {
                let username = values
                    .get("username")
                    .map(|name| name.trim())
                    .filter(|name| !name.is_empty())
                    .ok_or(FlowError::MissingUsername)?
                    .to_owned();
                match self.extra_step {
                    Some(step) => {
                        *flow = Flow::Extra {
                            username,
                            confirmed: false,
                        };
                        return Ok(Next::Extra(step));
                    }
                    None => username,
                }
            }
            Flow::Extra {
                username,
                confirmed,
            } => match self.extra_step {
                Some(ExtraStep::Form) => {
                    require_field(values, "code")?;
                    username.clone()
                }
                Some(ExtraStep::External) if *confirmed => username.clone(),
                // Still pending: the same step again.
                Some(ExtraStep::External) => return Ok(Next::Extra(ExtraStep::External)),
                // Not reachable: an extra flow exists only with an extra step.
                None => username.clone(),
            },
        };
        inner.flows.remove(flow_id);
        Ok(Next::Done(inner.account(&username)))
    }

    /// Marks an external step as confirmed; false when there is no such step.
    pub fn confirm_external(&self, flow_id: &str) -> bool {
        if self.extra_step != Some(ExtraStep::External) {
            return false;
        }
        match self.lock().flows.get_mut(flow_id) {
            Some(Flow::Extra { confirmed, .. }) => {
                *confirmed = true;
                true
            }
            _ => false,
        }
    }

    pub fn issue_tokens(&self, username: &str) -> Tokens {
        let refresh = format!("r-{}", random_hex());
        let mut inner = self.lock();
        inner.refresh.insert(refresh.clone(), username.to_owned());
        inner.new_access(username, refresh, self.access_ttl)
    }

    /// Rotates a refresh token; the old one stops working.
    pub fn refresh(&self, refresh_token: &str) -> Option<Tokens> {
        let mut inner = self.lock();
        let username = inner.refresh.remove(refresh_token)?;
        let fresh = format!("r-{}", random_hex());
        inner.refresh.insert(fresh.clone(), username.clone());
        // Access tokens issued under the old token now belong to the new one,
        // so a logout with the new token still kills them.
        for access in inner.access.values_mut() {
            if access.refresh == refresh_token {
                access.refresh.clone_from(&fresh);
            }
        }
        Some(inner.new_access(&username, fresh, self.access_ttl))
    }

    /// The account an unexpired access token belongs to.
    pub fn authenticate(&self, access_token: &str) -> Option<Account> {
        let mut inner = self.lock();
        let now = Instant::now();
        inner.access.retain(|_, access| access.expires_at > now);
        let username = inner.access.get(access_token)?.username.clone();
        Some(inner.account(&username))
    }

    /// A user that has logged in, by exact username.
    pub fn user_by_name(&self, username: &str) -> Option<Account> {
        let mut inner = self.lock();
        let known = inner.users.contains_key(username);
        known.then(|| inner.account(username))
    }

    /// A user that has logged in, by UUID.
    pub fn user_by_uuid(&self, uuid: Uuid) -> Option<Account> {
        let mut inner = self.lock();
        let username = inner
            .users
            .iter()
            .find_map(|(name, known)| (*known == uuid).then(|| name.clone()))?;
        Some(inner.account(&username))
    }

    /// Kills the access token and the refresh token, and every access token
    /// issued under that refresh token. A refresh token of another account is
    /// left alone.
    pub fn logout(&self, access_token: &str, refresh_token: &str) {
        let mut inner = self.lock();
        let owner = inner.access.remove(access_token).map(|a| a.username);
        if inner.refresh.get(refresh_token) == owner.as_ref() {
            inner.refresh.remove(refresh_token);
            inner
                .access
                .retain(|_, access| access.refresh != refresh_token);
        }
    }
}

impl Inner {
    fn account(&mut self, username: &str) -> Account {
        let uuid = *self
            .users
            .entry(username.to_owned())
            .or_insert_with(|| uuid_of(username));
        Account {
            uuid,
            username: username.to_owned(),
            skin_url: None,
        }
    }

    fn new_access(&mut self, username: &str, refresh: String, ttl: Duration) -> Tokens {
        let token = format!("a-{}", random_hex());
        self.access.insert(
            token.clone(),
            Access {
                username: username.to_owned(),
                expires_at: Instant::now() + ttl,
                refresh: refresh.clone(),
            },
        );
        Tokens {
            access_token: Secret::new(token),
            expires_in: ttl.as_secs(),
            refresh_token: Secret::new(refresh),
        }
    }
}

fn require_field(values: &BTreeMap<String, String>, id: &'static str) -> Result<(), FlowError> {
    if values.contains_key(id) {
        Ok(())
    } else {
        Err(FlowError::MissingField(id))
    }
}

/// The UUID of `username`, the same in every process, so a login after a
/// restart of the demo backend is the same account. Tokens stay random.
fn uuid_of(username: &str) -> Uuid {
    let hash = blake3::hash(format!("equil serve --memory:{username}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.as_bytes()[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

/// 256 random bits, as hex.
pub(super) fn random_hex() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
