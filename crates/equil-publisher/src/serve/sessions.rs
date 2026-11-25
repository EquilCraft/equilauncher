//! Game sessions: the store, the join records the Yggdrasil section needs,
//! and the `/sessions` routes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use equil_api::Secret;
use equil_api::wire::{CreateSession, ExtendedSession, GameSession};
use equil_format::paths::ProfileId;
use uuid::Uuid;

use super::ApiError;
use super::auth::{Authed, parse_body};
use super::profiles::{Kind, kind_of};
use super::state::{AppState, random_hex};

struct Session {
    game_token: String,
    owner: Uuid,
    expires_at: Instant,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Session>,
    /// The server id of the latest `join` of each player.
    joins: HashMap<Uuid, String>,
}

impl Inner {
    /// Expired sessions are dropped here, whenever the store is touched.
    fn prune(&mut self) {
        let now = Instant::now();
        self.sessions.retain(|_, session| session.expires_at > now);
    }

    /// A live session of `owner`.
    fn owned(&mut self, id: &str, owner: Uuid) -> Option<&mut Session> {
        self.prune();
        self.sessions
            .get_mut(id)
            .filter(|session| session.owner == owner)
    }
}

pub(crate) struct Sessions {
    ttl: Duration,
    inner: Mutex<Inner>,
}

/// A created session; the id and token are random.
pub(crate) struct Created {
    pub id: String,
    pub game_token: String,
}

impl Sessions {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            inner: Mutex::default(),
        }
    }

    // No code path panics while holding the lock; a poisoned lock still holds
    // consistent data.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    pub fn create(&self, owner: Uuid) -> Created {
        let id = format!("s-{}", random_hex());
        let game_token = format!("g-{}", random_hex());
        let mut inner = self.lock();
        inner.prune();
        inner.sessions.insert(
            id.clone(),
            Session {
                game_token: game_token.clone(),
                owner,
                expires_at: Instant::now() + self.ttl,
            },
        );
        Created { id, game_token }
    }

    /// Resets the expiry; false when `owner` has no such live session.
    pub fn extend(&self, id: &str, owner: Uuid) -> bool {
        let ttl = self.ttl;
        match self.lock().owned(id, owner) {
            Some(session) => {
                session.expires_at = Instant::now() + ttl;
                true
            }
            None => false,
        }
    }

    /// False when `owner` has no such live session.
    pub fn revoke(&self, id: &str, owner: Uuid) -> bool {
        let mut inner = self.lock();
        inner.owned(id, owner).is_some() && inner.sessions.remove(id).is_some()
    }

    /// The account UUID a live game token belongs to.
    pub fn owner_of_token(&self, game_token: &str) -> Option<Uuid> {
        let mut inner = self.lock();
        inner.prune();
        inner
            .sessions
            .values()
            .find(|session| session.game_token == game_token)
            .map(|session| session.owner)
    }

    pub fn record_join(&self, player: Uuid, server_id: &str) {
        self.lock().joins.insert(player, server_id.to_owned());
    }

    pub fn has_joined(&self, player: Uuid, server_id: &str) -> bool {
        self.lock()
            .joins
            .get(&player)
            .is_some_and(|joined| joined == server_id)
    }
}

fn unknown_session() -> ApiError {
    ApiError::not_found("Unknown game session.")
}

pub(super) async fn create(
    State(state): State<Arc<AppState>>,
    authed: Authed,
    body: Bytes,
) -> Result<Json<GameSession>, ApiError> {
    let request: CreateSession = parse_body(&body)?;
    let kind = match ProfileId::new(&request.profile_id) {
        Ok(id) => kind_of(&state.storage_dir, &id)
            .await
            .map_err(ApiError::internal)?,
        Err(_) => None,
    };
    match kind {
        None => return Err(ApiError::not_found("Unknown profile.")),
        Some(Kind::Test) if !state.is_tester(&authed.account.username) => {
            return Err(ApiError::forbidden(
                "This account may not play this profile.",
            ));
        }
        Some(_) => {}
    }
    let created = state.sessions.create(authed.account.uuid);
    let ttl = state.sessions.ttl().as_secs();
    let auth_url = state
        .base_url
        .join("yggdrasil")
        .map_err(ApiError::internal)?;
    Ok(Json(GameSession {
        id: created.id,
        game_token: Secret::new(created.game_token),
        expires_in: ttl,
        extend_interval: (ttl / 3).max(1),
        values: [("auth_url".to_owned(), auth_url.to_string())].into(),
    }))
}

pub(super) async fn extend(
    State(state): State<Arc<AppState>>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<Json<ExtendedSession>, ApiError> {
    if state.sessions.extend(&id, authed.account.uuid) {
        Ok(Json(ExtendedSession {
            expires_in: state.sessions.ttl().as_secs(),
        }))
    } else {
        Err(unknown_session())
    }
}

pub(super) async fn delete(
    State(state): State<Arc<AppState>>,
    authed: Authed,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if state.sessions.revoke(&id, authed.account.uuid) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(unknown_session())
    }
}
