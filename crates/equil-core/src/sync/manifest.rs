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
use crate::download::{Conditional, Downloader};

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

/// `state/views/<id>/ref.json`: the ref the cached manifest was opened with
/// and the ETag the storage sent with it.
#[derive(Serialize, Deserialize)]
struct ViewMeta {
    etag: Option<String>,
    #[serde(rename = "ref")]
    signed: SignedRef,
}

/// A manifest cached by a view, verified on every read.
struct CachedView {
    meta: ViewMeta,
    bytes: Vec<u8>,
    manifest: Manifest,
}

/// `state/views/<id>/ref.json` and `state/views/<id>/manifest.json`. A profile
/// id cannot contain `/`, so no `state/<id>.json` can name these files.
fn view_paths(layout: &Layout, id: &ProfileId) -> (PathBuf, PathBuf) {
    let state = layout.state(id);
    let dir = state
        .parent()
        .map_or_else(PathBuf::new, |p| p.join("views"))
        .join(id.as_str());
    (dir.join("ref.json"), dir.join("manifest.json"))
}

/// Fetches and verifies the manifest that `manifest_url` points to, for
/// showing its mod groups: no file is hashed, nothing is stored in
/// `state/<id>.json` or `contacts.json`, and no lock is taken.
///
/// The ref is fetched with the ETag of the cached copy: on a `304`, or when
/// the ref names the cached manifest, the manifest object is not fetched
/// again. The verified copy replaces the cache under `state/`. The checks are
/// those of [`fetch_manifest`], except that the sequence is only compared
/// with the stored maximum, never stored. A cache that fails its checks is
/// ignored and replaced.
pub async fn view_manifest(
    dl: &Downloader,
    manifest_url: &Url,
    expected: &ProfileId,
    keys: &[PublicKey],
    layout: &Layout,
) -> Result<Manifest, SyncError> {
    let cached = {
        let (layout, expected, keys) = (layout.clone(), expected.clone(), keys.to_vec());
        blocking(layout.state(&expected), move || {
            load_cached(&layout, &expected, &keys)
        })
        .await?
    };
    let cached = cached.unwrap_or_else(|e| {
        tracing::warn!("ignoring the cached manifest: {e}");
        None
    });
    let etag = cached.as_ref().and_then(|c| c.meta.etag.as_deref());
    let (ref_bytes, etag) = match dl
        .fetch_url_conditional(manifest_url, MAX_REF_LEN, etag)
        .await?
    {
        Conditional::Fetched { bytes, etag } => (bytes, etag),
        Conditional::NotModified => {
            return match cached {
                Some(cached) => Ok(cached.manifest),
                // Only a request with an ETag can get a 304.
                None => Err(state_error(
                    &view_paths(layout, expected).0,
                    "a 304 answer to a request without a cache",
                )),
            };
        }
    };
    let signed = SignedRef::from_json(&ref_bytes)?;
    let reused = cached
        .as_ref()
        .is_some_and(|c| c.meta.signed.hash == signed.hash && c.meta.signed.size == signed.size);
    let (bytes, manifest) = match cached {
        // The new ref has its own signature, so a reused manifest is opened
        // again.
        Some(cached) if reused => {
            signed.open(&cached.bytes, keys)?;
            (cached.bytes, cached.manifest)
        }
        _ => {
            let bytes = dl
                .fetch_object(&ObjectRef {
                    hash: signed.hash,
                    size: signed.size,
                })
                .await?;
            signed.open(&bytes, keys)?;
            let manifest = Manifest::from_json(&bytes)?;
            (bytes, manifest)
        }
    };
    check_manifest(&manifest, expected)?;
    let (layout, id) = (layout.clone(), expected.clone());
    let sequence = manifest.sequence;
    let meta = ViewMeta { etag, signed };
    blocking(layout.state(&id), move || {
        check_sequence(&layout.state(&id), sequence)?;
        store_view(&layout, &id, &meta, &bytes, !reused)
    })
    .await??;
    Ok(manifest)
}

/// The manifest the last [`view_manifest`] cached, for when the backend or
/// the storage cannot be reached; `None` when nothing was cached. It is
/// verified like a fresh one: signature, profile id, and a sequence not below
/// the stored maximum.
pub fn cached_view(
    layout: &Layout,
    expected: &ProfileId,
    keys: &[PublicKey],
) -> Result<Option<Manifest>, SyncError> {
    Ok(load_cached(layout, expected, keys)?.map(|c| c.manifest))
}

fn load_cached(
    layout: &Layout,
    expected: &ProfileId,
    keys: &[PublicKey],
) -> Result<Option<CachedView>, SyncError> {
    let (meta_path, manifest_path) = view_paths(layout, expected);
    let meta_bytes = match std::fs::read(&meta_path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_at(&meta_path)(e)),
    };
    let meta: ViewMeta =
        serde_json::from_slice(&meta_bytes).map_err(|e| state_error(&meta_path, e))?;
    let bytes = match std::fs::read(&manifest_path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_at(&manifest_path)(e)),
    };
    meta.signed.open(&bytes, keys)?;
    let manifest = Manifest::from_json(&bytes)?;
    check_manifest(&manifest, expected)?;
    check_sequence(&layout.state(expected), manifest.sequence)?;
    Ok(Some(CachedView {
        meta,
        bytes,
        manifest,
    }))
}

fn check_manifest(manifest: &Manifest, expected: &ProfileId) -> Result<(), SyncError> {
    if &manifest.profile == expected {
        Ok(())
    } else {
        Err(SyncError::WrongProfile {
            expected: expected.clone(),
            got: manifest.profile.clone(),
        })
    }
}

/// Fails when `sequence` is below the stored maximum; stores nothing.
fn check_sequence(state_path: &Path, sequence: u64) -> Result<(), SyncError> {
    let seen = load_state(state_path)?.max_sequence;
    if sequence < seen {
        return Err(SyncError::Rollback {
            seen,
            got: sequence,
        });
    }
    Ok(())
}

/// Writes the manifest (when it is new) before the ref that names it, so a
/// crash in between leaves a cache that fails its check and is replaced.
fn store_view(
    layout: &Layout,
    id: &ProfileId,
    meta: &ViewMeta,
    manifest_bytes: &[u8],
    write_manifest: bool,
) -> Result<(), SyncError> {
    let (meta_path, manifest_path) = view_paths(layout, id);
    if let Some(dir) = meta_path.parent() {
        std::fs::create_dir_all(dir).map_err(io_at(&meta_path))?;
    }
    if write_manifest {
        write_atomic(&manifest_path, manifest_bytes, false).map_err(io_at(&manifest_path))?;
    }
    let bytes = serde_json::to_vec(meta).map_err(|e| state_error(&meta_path, e))?;
    write_atomic(&meta_path, &bytes, false).map_err(io_at(&meta_path))
}

/// Runs file work off the async threads.
async fn blocking<T: Send + 'static>(
    path: PathBuf,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, SyncError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| SyncError::Io {
            path,
            source: io::Error::other(e),
        })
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
