//! Fetching a profile manifest: signature, profile id and rollback checks.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use equi_format::hash::Blake3Hash;
use equi_format::manifest::{Manifest, ObjectRef};
use equi_format::paths::ProfileId;
use equi_format::sign::PublicKey;
use equi_format::signed_ref::SignedRef;
use serde::{Deserialize, Serialize};
use url::Url;

use super::{ModSelection, SyncError};
use crate::atomic::write_atomic;
use crate::data_dir::Layout;
use crate::download::Downloader;

/// Upper bound of a `current.json` reference.
const MAX_REF_LEN: u64 = 64 * 1024;

/// `state/<id>.json`. Unknown fields are kept when the file is rewritten.
#[derive(Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    max_sequence: u64,
    /// What the real client directory was last brought to; `None` while a
    /// sync runs or after a failed one.
    #[serde(default)]
    synced: Option<Synced>,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Synced {
    manifest: Blake3Hash,
    selection: BTreeSet<String>,
}

/// Fetches and verifies the manifest that `manifest_url` (a signed reference)
/// points to, and returns it with the hash of its object.
///
/// The manifest must be signed by one of `keys`, belong to `expected` and not
/// be older than the highest sequence seen before; the new highest sequence is
/// stored. The caller holds the profile sync lock.
pub async fn fetch_manifest(
    dl: &Downloader,
    manifest_url: &Url,
    expected: &ProfileId,
    keys: &[PublicKey],
    layout: &Layout,
) -> Result<(Manifest, Blake3Hash), SyncError> {
    let ref_bytes = dl.fetch_url(manifest_url, MAX_REF_LEN).await?;
    let signed = SignedRef::from_json(&ref_bytes)?;
    let bytes = dl
        .fetch_object(&ObjectRef {
            hash: signed.hash,
            size: signed.size,
        })
        .await?;
    signed.open(&bytes, keys)?;
    let manifest = Manifest::from_json(&bytes)?;
    if &manifest.profile != expected {
        return Err(SyncError::WrongProfile {
            expected: expected.clone(),
            got: manifest.profile,
        });
    }
    let path = layout.state(expected);
    let sequence = manifest.sequence;
    tokio::task::spawn_blocking(move || check_and_store(&path, sequence))
        .await
        .map_err(|e| SyncError::Io {
            path: layout.state(expected),
            source: io::Error::other(e),
        })??;
    Ok((manifest, signed.hash))
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> SyncError {
    let path = path.to_owned();
    move |source| SyncError::Io { path, source }
}

fn state_error(path: &Path, e: impl ToString) -> SyncError {
    SyncError::State {
        path: PathBuf::from(path),
        reason: e.to_string(),
    }
}

fn load_state(path: &Path) -> Result<State, SyncError> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<State>(&bytes).map_err(|e| state_error(path, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(io_at(path)(e)),
    }
}

fn save_state(path: &Path, state: &State) -> Result<(), SyncError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io_at(path))?;
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| state_error(path, e))?;
    write_atomic(path, &bytes, false).map_err(io_at(path))
}

fn check_and_store(path: &Path, sequence: u64) -> Result<(), SyncError> {
    let mut state = load_state(path)?;
    if sequence < state.max_sequence {
        return Err(SyncError::Rollback {
            seen: state.max_sequence,
            got: sequence,
        });
    }
    if sequence > state.max_sequence || !path.exists() {
        state.max_sequence = sequence;
        save_state(path, &state)?;
    }
    Ok(())
}

async fn blocking_state<T: Send + 'static>(
    path: PathBuf,
    work: impl FnOnce(&Path) -> Result<T, SyncError> + Send + 'static,
) -> Result<T, SyncError> {
    let for_error = path.clone();
    tokio::task::spawn_blocking(move || work(&path))
        .await
        .map_err(|e| SyncError::Io {
            path: for_error,
            source: io::Error::other(e),
        })?
}

/// Notes what the real client directory of `id` is brought to, or, with
/// `None`, that it is changing or in an unknown state. Written before a sync
/// starts (`None`) and after it succeeds. The caller holds the profile sync
/// lock.
pub async fn record_synced(
    layout: &Layout,
    id: &ProfileId,
    synced: Option<(&Blake3Hash, &ModSelection)>,
) -> Result<(), SyncError> {
    let synced = synced.map(|(manifest, selection)| Synced {
        manifest: *manifest,
        selection: selection.0.clone(),
    });
    blocking_state(layout.state(id), move |path| {
        let mut state = load_state(path)?;
        state.synced = synced;
        save_state(path, &state)
    })
    .await
}

/// True when the real client directory of `id` was last brought to exactly
/// this manifest and mod selection by a finished sync.
pub async fn is_synced(
    layout: &Layout,
    id: &ProfileId,
    manifest: &Blake3Hash,
    selection: &ModSelection,
) -> Result<bool, SyncError> {
    let want = Synced {
        manifest: *manifest,
        selection: selection.0.clone(),
    };
    blocking_state(layout.state(id), move |path| {
        Ok(load_state(path)?.synced.as_ref() == Some(&want))
    })
    .await
}
