//! Meta and the profile list, both read from the storage directory on every
//! request.

use std::io;
use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use equil_api::SPEC_VERSION;
use equil_api::wire::{Meta, ProfileInfo, ProfileList, ProjectInfo};
use equil_format::manifest::Manifest;
use equil_format::paths::ProfileId;
use equil_format::signed_ref::SignedRef;
use equil_format::storage::object_key;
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

/// Why a profile's current manifest could not be read.
#[derive(Debug, thiserror::Error)]
enum ManifestReadError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Format(#[from] equil_format::FormatError),
}

async fn read_manifest(storage_dir: &Path, id: &ProfileId) -> Result<Manifest, ManifestReadError> {
    let signed = SignedRef::from_json(&tokio::fs::read(ref_path(storage_dir, id)).await?)?;
    let object = storage_dir.join(object_key(&signed.hash));
    Ok(Manifest::from_json(&tokio::fs::read(object).await?)?)
}

/// `minecraft_version` of the profile's current manifest. The demo trusts its
/// own storage directory and does not verify the signature; a manifest that
/// cannot be read gives no version.
async fn minecraft_version(storage_dir: &Path, id: &ProfileId) -> Option<String> {
    match read_manifest(storage_dir, id).await {
        Ok(manifest) => manifest.minecraft_version,
        Err(e) => {
            tracing::warn!(profile = %id, "cannot read the manifest for the version line: {e}");
            None
        }
    }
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
    let mut profiles = Vec::with_capacity(ids.len());
    for id in ids {
        let manifest_url = storage
            .join(&equil_format::storage::profile_ref_key(&id))
            .map_err(ApiError::internal)?;
        profiles.push(ProfileInfo {
            name: id.to_string(),
            id: id.to_string(),
            description: None,
            version: minecraft_version(&state.storage_dir, &id).await,
            test: false,
            manifest_url,
        });
    }
    Ok(Json(ProfileList { profiles }))
}
