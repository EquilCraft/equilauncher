//! Installing a profile's Mojang assets into the shared `assets/` directory.
//!
//! The objects live at `assets/objects/<sha1[0..2]>/<sha1>`, as the game
//! expects, but they are downloaded from project storage by their BLAKE3 hash.
//! The `virtual` and `map_to_resources` index flags add copies under real
//! names, for the old games that read them.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use equil_format::assets::{AssetList, AssetObject, MojangIndex};
use equil_format::hash::hash_bytes;
use equil_format::manifest::{AssetsRef, ObjectRef};
use equil_format::paths::RelPath;
use tokio::sync::watch;

use crate::atomic::write_atomic;
use crate::cancel::CancelToken;
use crate::data_dir::Layout;
use crate::download::{DownloadItem, Downloader, Progress};
use crate::locks::lock_named_or_cancel;
use crate::sync::SyncError;

/// Where the assets of one index are, for the launch arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetsInfo {
    pub index_id: String,
    /// The shared `<data>/assets`.
    pub assets_dir: PathBuf,
    /// The directory the game reads assets from: `assets/virtual/<id>` for a
    /// `virtual` index, `<game_dir>/resources` for `map_to_resources`, else
    /// `assets_dir`.
    pub game_assets: PathBuf,
}

/// The result of [`sync_assets`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedAssets {
    pub info: AssetsInfo,
    /// The `map_to_resources` copies in `<game_dir>/resources`, one per valid
    /// index name; empty without that flag. A strict `resources` must keep them.
    pub resource_copies: Vec<PathBuf>,
}

/// Brings the shared assets directory to the asset list `assets` refers to and
/// lays out the copies the index flags ask for. Holds the shared `assets` lock
/// for the call.
pub async fn sync_assets(
    dl: &Downloader,
    layout: &Layout,
    assets: &AssetsRef,
    game_dir: &Path,
    progress: &watch::Sender<Progress>,
) -> Result<SyncedAssets, SyncError> {
    let cancel = dl.cancel_token();
    let _lock = lock_named_or_cancel(layout, "assets", cancel)
        .await?
        .ok_or(SyncError::Cancelled)?;
    let id = &assets.index_id;
    check_index_id(id)?;
    let list = AssetList::from_json(&dl.fetch_object(&assets.list).await?)?;
    if &list.index_id != id {
        return Err(SyncError::AssetIndex {
            reason: format!("the asset list is for index {}, not {id}", list.index_id),
        });
    }

    let assets_dir = layout.assets();
    let index_path = assets_dir.join("indexes").join(format!("{id}.json"));
    let index_bytes = local_or_fetch_index(dl, &list.index, &index_path).await?;
    let index = MojangIndex::from_json(&index_bytes)?;

    let objects_dir = assets_dir.join("objects");
    let (is_virtual, to_resources) = (index.is_virtual, index.map_to_resources);
    let items = {
        let dir = objects_dir.clone();
        let index = index.clone();
        let cancel = cancel.clone();
        blocking(&assets_dir, move || plan(&index, &list, &dir, &cancel)).await??
    };
    dl.download_all(items, progress).await?;

    let virtual_dir = assets_dir.join("virtual").join(id);
    let resources_dir = game_dir.join("resources");
    let mut targets = Vec::new();
    if is_virtual {
        targets.push(virtual_dir.clone());
    }
    if to_resources {
        targets.push(resources_dir.clone());
    }
    let resource_copies = if targets.is_empty() {
        Vec::new()
    } else {
        let resources = resources_dir.clone();
        let cancel = cancel.clone();
        blocking(&assets_dir, move || {
            let mut resource_copies = Vec::new();
            for target in &targets {
                let covered = copy_names(&index, &objects_dir, target, &cancel)?;
                if *target == resources {
                    resource_copies = covered;
                }
            }
            Ok::<_, SyncError>(resource_copies)
        })
        .await??
    };

    let game_assets = if is_virtual {
        virtual_dir
    } else if to_resources {
        resources_dir
    } else {
        assets_dir.clone()
    };
    Ok(SyncedAssets {
        info: AssetsInfo {
            index_id: id.clone(),
            assets_dir,
            game_assets,
        },
        resource_copies,
    })
}

async fn blocking<T: Send + 'static>(
    path: &Path,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, SyncError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| SyncError::Io {
            path: path.to_owned(),
            source: io::Error::other(e),
        })
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> SyncError {
    let path = path.to_owned();
    move |source| SyncError::Io { path, source }
}

/// The id names a file, so it must not be able to leave `assets/indexes`.
fn check_index_id(id: &str) -> Result<(), SyncError> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(SyncError::AssetIndex {
            reason: format!("invalid index id {id:?}"),
        })
    }
}

/// The local index file if it matches the published hash, else a fresh copy
/// from storage, written over it.
async fn local_or_fetch_index(
    dl: &Downloader,
    published: &ObjectRef,
    path: &Path,
) -> Result<Vec<u8>, SyncError> {
    let local = {
        let path = path.to_owned();
        let published = *published;
        blocking(&path.clone(), move || match fs::read(&path) {
            Ok(bytes)
                if bytes.len() as u64 == published.size && hash_bytes(&bytes) == published.hash =>
            {
                Some(bytes)
            }
            _ => None,
        })
        .await?
    };
    if let Some(bytes) = local {
        return Ok(bytes);
    }
    let bytes = dl.fetch_object(published).await?;
    let (target, to_write) = (path.to_owned(), bytes.clone());
    blocking(path, move || {
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(io_at(dir))?;
        }
        write_atomic(&target, &to_write, false).map_err(io_at(&target))
    })
    .await??;
    Ok(bytes)
}

/// `<objects>/<sha1[0..2]>/<sha1>`; `sha1` must be hex so it cannot escape.
fn object_path(objects: &Path, sha1: &str) -> Result<PathBuf, SyncError> {
    if sha1.len() < 3 || !sha1.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SyncError::AssetIndex {
            reason: format!("invalid object hash {sha1:?}"),
        });
    }
    Ok(objects.join(&sha1[..2]).join(sha1))
}

/// The objects of `index` that are not in `objects` yet. Every sha1 of the
/// index must be in `list`.
fn plan(
    index: &MojangIndex,
    list: &AssetList,
    objects: &Path,
    cancel: &CancelToken,
) -> Result<Vec<DownloadItem>, SyncError> {
    let known: BTreeMap<&str, &AssetObject> =
        list.objects.iter().map(|o| (o.sha1.as_str(), o)).collect();
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for object in index.objects.values() {
        if cancel.is_cancelled() {
            return Err(SyncError::Cancelled);
        }
        if !seen.insert(object.hash.as_str()) {
            continue;
        }
        let Some(entry) = known.get(object.hash.as_str()) else {
            return Err(SyncError::AssetMissing {
                sha1: object.hash.clone(),
            });
        };
        let dest = object_path(objects, &entry.sha1)?;
        if !dest.is_file() {
            items.push(DownloadItem {
                hash: entry.hash,
                size: entry.size,
                dest,
                executable: false,
            });
        }
    }
    Ok(items)
}

/// Copies the objects that are missing under their names into `target` and
/// returns the paths of all the copies there, old and new.
fn copy_names(
    index: &MojangIndex,
    objects: &Path,
    target: &Path,
    cancel: &CancelToken,
) -> Result<Vec<PathBuf>, SyncError> {
    let mut covered = Vec::new();
    for (name, object) in &index.objects {
        if cancel.is_cancelled() {
            return Err(SyncError::Cancelled);
        }
        let Ok(rel) = RelPath::new(name.as_str()) else {
            tracing::warn!(name, "skipping an asset with an invalid name");
            continue;
        };
        let dest = rel.to_path(target);
        covered.push(dest.clone());
        if dest.is_file() {
            continue;
        }
        let src = object_path(objects, &object.hash)?;
        if let Some(dir) = dest.parent() {
            fs::create_dir_all(dir).map_err(io_at(dir))?;
        }
        // A half-copied file must never look finished.
        let mut tmp = OsString::from(dest.as_os_str());
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        match fs::remove_file(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_at(&tmp)(e)),
            _ => {}
        }
        reflink_copy::reflink_or_copy(&src, &tmp).map_err(io_at(&src))?;
        fs::rename(&tmp, &dest).map_err(io_at(&dest))?;
    }
    Ok(covered)
}
