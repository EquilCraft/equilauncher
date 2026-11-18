//! The optional Yggdrasil section under `/yggdrasil`, enough for a local
//! Minecraft server with authlib-injector to accept demo clients: metadata,
//! `join`, `hasJoined`, profile lookup by UUID and by names.
//!
//! Not served, because they need an RSA key pair and the demo has no RSA
//! crate: textures (profiles have no properties), signed properties, and
//! `minecraftservices/player/certificates`. A local server must therefore run
//! with `enforce-secure-profile=false`.

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use equil_api::wire::Account;
use equil_api::yggdrasil::{
    GameProfile, JoinRequest, Metadata, ProfileRef, ServerMeta, YggdrasilError, error_class,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::profiles::PROJECT_NAME;
use super::state::AppState;

/// A failure in the Yggdrasil error format.
#[derive(Debug)]
pub(super) struct YggError {
    status: StatusCode,
    body: YggdrasilError,
}

impl YggError {
    fn forbidden(message: &str) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            body: YggdrasilError::new(error_class::FORBIDDEN_OPERATION, message),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            body: YggdrasilError::new(error_class::ILLEGAL_ARGUMENT, message),
        }
    }
}

impl IntoResponse for YggError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

fn parse_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, YggError> {
    serde_json::from_slice(body)
        .map_err(|e| YggError::bad_request(format!("The request body is not valid: {e}.")))
}

/// The UUID the Yggdrasil API uses: no dashes.
fn undashed(uuid: Uuid) -> String {
    uuid.simple().to_string()
}

fn profile_of(account: &Account) -> GameProfile {
    GameProfile {
        id: undashed(account.uuid),
        name: account.username.clone(),
        properties: Vec::new(),
    }
}

/// `200` with the profile, or `204` without one.
fn profile_or_empty(account: Option<Account>) -> Response {
    match account {
        Some(account) => Json(profile_of(&account)).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

pub(super) async fn metadata() -> Json<Metadata> {
    Json(Metadata {
        meta: ServerMeta {
            server_name: PROJECT_NAME.to_owned(),
            implementation_name: "equilauncher demo backend".to_owned(),
            implementation_version: env!("CARGO_PKG_VERSION").to_owned(),
        },
        skin_domains: Vec::new(),
    })
}

pub(super) async fn join(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> Result<StatusCode, YggError> {
    let request: JoinRequest = parse_body(&body)?;
    let owner = state
        .sessions
        .owner_of_token(request.access_token.expose())
        .ok_or_else(|| YggError::forbidden("Invalid token."))?;
    if !request
        .selected_profile
        .eq_ignore_ascii_case(&undashed(owner))
    {
        return Err(YggError::forbidden("Invalid token."));
    }
    state.sessions.record_join(owner, &request.server_id);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
/// The optional `ip` parameter is accepted and ignored: unknown query keys are
/// skipped.
pub(super) struct HasJoinedQuery {
    username: Option<String>,
    #[serde(rename = "serverId")]
    server_id: Option<String>,
}

pub(super) async fn has_joined(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HasJoinedQuery>,
) -> Result<Response, YggError> {
    let (Some(username), Some(server_id)) = (query.username, query.server_id) else {
        return Err(YggError::bad_request("username and serverId are required."));
    };
    let joined = state
        .user_by_name(&username)
        .filter(|account| state.sessions.has_joined(account.uuid, &server_id));
    Ok(profile_or_empty(joined))
}

pub(super) async fn profile(
    State(state): State<Arc<AppState>>,
    Path(uuid): Path<String>,
) -> Result<Response, YggError> {
    let uuid =
        Uuid::parse_str(&uuid).map_err(|_| YggError::bad_request("The UUID is not valid."))?;
    Ok(profile_or_empty(state.user_by_uuid(uuid)))
}

pub(super) async fn profiles_by_name(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> Result<Json<Vec<ProfileRef>>, YggError> {
    let names: Vec<String> = parse_body(&body)?;
    let found = names
        .iter()
        .filter_map(|name| state.user_by_name(name))
        .map(|account| ProfileRef {
            id: undashed(account.uuid),
            name: account.username,
        })
        .collect();
    Ok(Json(found))
}
