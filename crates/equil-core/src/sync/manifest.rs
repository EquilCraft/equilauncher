//! Fetching a profile manifest: signature, profile id and rollback checks.

use std::io;
use std::path::{Path, PathBuf};

use equil_format::contacts::Contacts;
use equil_format::hash::Blake3Hash;
use equil_format::manifest::{Manifest, ObjectRef};
use equil_format::paths::ProfileId;
use equil_format::sign::PublicKey;
use equil_format::signed_ref::SignedRef;
use serde::{Deserialize, Serialize};
use url::Url;

use super::SyncError;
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
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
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
    let contacts_path = layout.last_contacts();
    let contacts = manifest.contacts.clone();
    tokio::task::spawn_blocking(move || {
        check_and_store(&path, sequence)?;
        store_contacts(&contacts_path, &contacts)
    })
    .await
    .map_err(|e| SyncError::Io {
        path: layout.state(expected),
        source: io::Error::other(e),
    })??;
    Ok((manifest, signed.hash))
}

/// The contact lines of the last manifest [`fetch_manifest`] accepted; empty
/// when none was stored yet.
pub fn last_contacts(layout: &Layout) -> Result<Contacts, SyncError> {
    load_contacts(&layout.last_contacts())
}

fn load_contacts(path: &Path) -> Result<Contacts, SyncError> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| state_error(path, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Contacts::default()),
        Err(e) => Err(io_at(path)(e)),
    }
}

fn store_contacts(path: &Path, contacts: &Contacts) -> Result<(), SyncError> {
    match load_contacts(path) {
        Ok(stored) if stored == *contacts => return Ok(()),
        Ok(_) => {}
        // The stored lines are only a hint for the UI: a broken file must
        // not fail the sync, it is replaced by the verified manifest's.
        Err(e) => tracing::warn!(path = %path.display(), "replacing unusable stored contacts: {e}"),
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io_at(path))?;
    }
    let bytes = serde_json::to_vec(contacts).map_err(|e| state_error(path, e))?;
    write_atomic(path, &bytes, false).map_err(io_at(path))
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
