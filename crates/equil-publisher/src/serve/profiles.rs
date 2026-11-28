//! Meta and the profile list, both read from the storage directory on every
//! request.

use std::io;
use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use equil_api::SPEC_VERSION;
use equil_api::wire::{LauncherInfo, Meta, ProfileInfo, ProfileList, ProjectInfo};
use equil_format::manifest::Manifest;
use equil_format::paths::ProfileId;
use equil_format::release::ReleaseManifest;
use equil_format::signed_ref::SignedRef;
use equil_format::storage::{RELEASE_REF_KEY, object_key, ref_key};
use url::Url;

use super::ApiError;
use super::state::AppState;

pub(super) const PROJECT_NAME: &str = "equilauncher demo";

/// Where a profile's ref lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    /// `profiles/<id>/current.json`, readable by anyone.
    Public,
    /// `test/profiles/<id>/current.json`, behind a keyed URL.
    Test,
}

/// The ids that have a `current.json` under `<storage>/<root>/`, sorted.
async fn scan_ids(storage_dir: &Path, root: &str) -> io::Result<Vec<ProfileId>> {
    let mut entries = match tokio::fs::read_dir(storage_dir.join(root)).await {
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

/// The profiles that have a `current.json` in `profiles/` or `test/profiles/`,
/// sorted by id. An id in both places counts as a test profile.
async fn published_profiles(storage_dir: &Path) -> io::Result<Vec<(ProfileId, Kind)>> {
    let test = scan_ids(storage_dir, "test/profiles").await?;
    let public = scan_ids(storage_dir, "profiles").await?;
    let mut all: Vec<_> = public
        .into_iter()
        .filter(|id| test.binary_search(id).is_err())
        .map(|id| (id, Kind::Public))
        .collect();
    all.extend(test.into_iter().map(|id| (id, Kind::Test)));
    all.sort();
    Ok(all)
}

fn ref_path(storage_dir: &Path, id: &ProfileId, kind: Kind) -> std::path::PathBuf {
    storage_dir.join(ref_key(id, kind == Kind::Test))
}

async fn is_file(path: &Path) -> io::Result<bool> {
    match tokio::fs::metadata(path).await {
        Ok(meta) => Ok(meta.is_file()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Where the profile's `current.json` is, if it has one; a test ref wins.
pub(super) async fn kind_of(storage_dir: &Path, id: &ProfileId) -> io::Result<Option<Kind>> {
    for kind in [Kind::Test, Kind::Public] {
        if is_file(&ref_path(storage_dir, id, kind)).await? {
            return Ok(Some(kind));
        }
    }
    Ok(None)
}

/// The key of the first readable ref.
async fn first_public_key(storage_dir: &Path, ids: &[(ProfileId, Kind)]) -> Option<String> {
    for (id, kind) in ids {
        let Ok(bytes) = tokio::fs::read(ref_path(storage_dir, id, *kind)).await else {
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

async fn read_manifest(
    storage_dir: &Path,
    id: &ProfileId,
    kind: Kind,
) -> Result<Manifest, ManifestReadError> {
    let signed = SignedRef::from_json(&tokio::fs::read(ref_path(storage_dir, id, kind)).await?)?;
    let object = storage_dir.join(object_key(&signed.hash));
    Ok(Manifest::from_json(&tokio::fs::read(object).await?)?)
}

/// `minecraft_version` of the profile's current manifest. The demo trusts its
/// own storage directory and does not verify the signature; a manifest that
/// cannot be read gives no version.
async fn minecraft_version(storage_dir: &Path, id: &ProfileId, kind: Kind) -> Option<String> {
    match read_manifest(storage_dir, id, kind).await {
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

/// Why the release could not be read.
#[derive(Debug, thiserror::Error)]
enum ReleaseReadError {
    #[error("{RELEASE_REF_KEY}: {0}")]
    Io(#[from] io::Error),
    #[error("{RELEASE_REF_KEY}: {0}")]
    Format(#[from] equil_format::FormatError),
    #[error("{0}")]
    Url(#[from] url::ParseError),
}

/// The launcher requirement from `launcher/current.json`, read on every
/// request; `None` while nothing is published. Like the version line, it
/// trusts the storage directory and does not verify the signature.
async fn launcher_info(state: &AppState) -> Result<Option<LauncherInfo>, ReleaseReadError> {
    let ref_bytes = match tokio::fs::read(state.storage_dir.join(RELEASE_REF_KEY)).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let signed = SignedRef::from_json(&ref_bytes)?;
    let manifest_bytes = tokio::fs::read(state.storage_dir.join(object_key(&signed.hash))).await?;
    let manifest = ReleaseManifest::from_json(&manifest_bytes)?;
    let release_url = state.base_url.join("storage/")?.join(RELEASE_REF_KEY)?;
    Ok(Some(LauncherInfo {
        required_build: manifest.build,
        release_url,
    }))
}

pub(super) async fn meta(State(state): State<Arc<AppState>>) -> Result<Json<Meta>, ApiError> {
    let ids = published_profiles(&state.storage_dir)
        .await
        .map_err(ApiError::internal)?;
    let launcher = launcher_info(&state).await.map_err(ApiError::internal)?;
    Ok(Json(Meta {
        spec_version: SPEC_VERSION,
        project: ProjectInfo {
            name: PROJECT_NAME.to_owned(),
        },
        storage: vec![storage_url(&state)?],
        public_key: first_public_key(&state.storage_dir, &ids).await,
        launcher,
    }))
}

pub(super) async fn list(
    State(state): State<Arc<AppState>>,
    authed: super::auth::Authed,
) -> Result<Json<ProfileList>, ApiError> {
    let ids = published_profiles(&state.storage_dir)
        .await
        .map_err(ApiError::internal)?;
    let storage = storage_url(&state)?;
    let tester = state.is_tester(&authed.account.username);
    let mut profiles = Vec::with_capacity(ids.len());
    for (id, kind) in ids {
        let test = kind == Kind::Test;
        // Test servers are listed only to testers.
        if test && !tester {
            continue;
        }
        let mut manifest_url = storage
            .join(&ref_key(&id, test))
            .map_err(ApiError::internal)?;
        if test {
            // A fresh short-lived key on every listing.
            manifest_url
                .query_pairs_mut()
                .append_pair("key", &state.issue_ref_key(&id));
        }
        profiles.push(ProfileInfo {
            name: id.to_string(),
            id: id.to_string(),
            description: None,
            version: minecraft_version(&state.storage_dir, &id, kind).await,
            test,
            maintenance: false,
            maintenance_message: None,
            manifest_url,
        });
    }
    Ok(Json(ProfileList { profiles }))
}
