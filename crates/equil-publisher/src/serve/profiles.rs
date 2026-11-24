//! Meta and the profile list, both read from the storage directory on every
//! request.

use std::io;
use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use equil_api::SPEC_VERSION;
use equil_api::wire::{Meta, ProfileInfo, ProfileList, ProjectInfo};
use equil_format::paths::ProfileId;
use equil_format::signed_ref::SignedRef;
use url::Url;

use super::ApiError;
use super::state::AppState;

pub(super) const PROJECT_NAME: &str = "equilauncher demo";

/// The profiles that have a `current.json`, sorted by id.
async fn published_profiles(storage_dir: &Path) -> io::Result<Vec<ProfileId>> {
    let mut entries = match tokio::fs::read_dir(storage_dir.join("profiles")).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut ids = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| ProfileId::new(name).ok())
        else {
            continue;
        };
        if tokio::fs::metadata(entry.path().join("current.json"))
            .await
            .is_ok_and(|meta| meta.is_file())
        {
            ids.push(id);
        }
    }
    ids.sort();
    Ok(ids)
}

fn ref_path(storage_dir: &Path, id: &ProfileId) -> std::path::PathBuf {
    storage_dir
        .join("profiles")
        .join(id.as_str())
        .join("current.json")
}

/// Whether the profile has a `current.json`.
pub(super) async fn is_published(storage_dir: &Path, id: &ProfileId) -> io::Result<bool> {
    match tokio::fs::metadata(ref_path(storage_dir, id)).await {
        Ok(meta) => Ok(meta.is_file()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The key of the first readable `profiles/*/current.json`.
async fn first_public_key(storage_dir: &Path, ids: &[ProfileId]) -> Option<String> {
    for id in ids {
        let Ok(bytes) = tokio::fs::read(ref_path(storage_dir, id)).await else {
            continue;
        };
        if let Ok(signed) = SignedRef::from_json(&bytes) {
            return Some(signed.signature.public_key.to_string());
        }
    }
    None
}

fn storage_url(state: &AppState) -> Result<Url, ApiError> {
    state.base_url.join("storage/").map_err(ApiError::internal)
}

pub(super) async fn meta(State(state): State<Arc<AppState>>) -> Result<Json<Meta>, ApiError> {
    let ids = published_profiles(&state.storage_dir)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(Meta {
        spec_version: SPEC_VERSION,
        project: ProjectInfo {
            name: PROJECT_NAME.to_owned(),
        },
        storage: vec![storage_url(&state)?],
        public_key: first_public_key(&state.storage_dir, &ids).await,
        launcher: None,
    }))
}

pub(super) async fn list(
    State(state): State<Arc<AppState>>,
    _authed: super::auth::Authed,
) -> Result<Json<ProfileList>, ApiError> {
    let ids = published_profiles(&state.storage_dir)
        .await
        .map_err(ApiError::internal)?;
    let storage = storage_url(&state)?;
    let profiles = ids
        .into_iter()
        .map(|id| {
            let manifest_url = storage
                .join(&equil_format::storage::profile_ref_key(&id))
                .map_err(ApiError::internal)?;
            Ok(ProfileInfo {
                name: id.to_string(),
                id: id.to_string(),
                description: None,
                version: None,
                manifest_url,
            })
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    Ok(Json(ProfileList { profiles }))
}
