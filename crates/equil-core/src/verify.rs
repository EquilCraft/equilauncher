//! Remembering that a profile was verified, and watching for tampering.
//!
//! Both rely on OS file notifications over the strict paths and the Java
//! runtime, never on file times. The cache lives in memory only: after a
//! restart the first Play hashes everything again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use equil_format::hash::Blake3Hash;
use equil_format::manifest::Manifest;
use equil_format::paths::ProfileId;
use equil_format::platform::Platform;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use crate::data_dir::Layout;
use crate::sync::ModSelection;

#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    #[error("cannot watch {path}: {source}")]
    Watch {
        path: PathBuf,
        source: notify::Error,
    },
}

/// What to watch: the directories to subscribe to and the paths whose events
/// matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchSet {
    /// Watched recursively.
    pub roots: Vec<PathBuf>,
    /// An event counts when its path equals or is under one of these.
    pub filters: Vec<PathBuf>,
}

impl WatchSet {
    fn counts(&self, path: &Path) -> bool {
        self.filters.iter().any(|f| path.starts_with(f))
    }
}

/// Resolves links in `path`, also when its tail does not exist yet: the
/// longest existing prefix is canonicalized and the rest appended. Watch
/// backends report events by the real path (macOS FSEvents does), so roots
/// and filters must be real paths to match them.
fn canonical(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut head = path;
    loop {
        if let Ok(real) = head.canonicalize() {
            return tail.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (head.parent(), head.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name);
                head = parent;
            }
            // Nothing of it exists: keep what we were given.
            _ => return path.to_owned(),
        }
    }
}

/// The strict paths of the client in `game_dir` and the Java runtime of
/// `platform`, with links resolved. The runtime directory is a root only when
/// it exists, since a missing directory cannot be watched.
pub fn watch_set(
    layout: &Layout,
    manifest: &Manifest,
    platform: Platform,
    game_dir: &Path,
) -> WatchSet {
    let game_dir = canonical(game_dir);
    let mut roots = vec![game_dir.clone()];
    let mut filters: Vec<_> = manifest
        .strict
        .iter()
        .map(|p| p.to_path(&game_dir))
        .collect();
    if let Some(runtime) = manifest.launch.for_platform(platform).java {
        let dir = canonical(&runtime.dir.to_path(&layout.java_root()));
        if dir.exists() {
            roots.push(dir.clone());
        }
        filters.push(dir);
    }
    WatchSet { roots, filters }
}

/// Starts a watcher over `set.roots`. `on_hit` gets the path of every counted
/// event, or `None` when the event has no path or the backend reports an
/// error, since then something may have been missed.
fn start_watcher(
    set: &WatchSet,
    mut on_hit: impl FnMut(Option<PathBuf>) + Send + 'static,
) -> Result<RecommendedWatcher, VerifyError> {
    let filters = set.clone();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let event = match res {
            Ok(event) => event,
            Err(_) => return on_hit(None),
        };
        // Opening or reading a file is not a change.
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        if event.paths.is_empty() {
            return on_hit(None);
        }
        for path in event.paths {
            if filters.counts(&path) {
                on_hit(Some(path));
            }
        }
    })
    .map_err(|source| VerifyError::Watch {
        path: set.roots.first().cloned().unwrap_or_default(),
        source,
    })?;
    for root in &set.roots {
        watcher
            .watch(root, RecursiveMode::Recursive)
            .map_err(|source| VerifyError::Watch {
                path: root.clone(),
                source,
            })?;
    }
    Ok(watcher)
}

struct Entry {
    manifest_hash: Blake3Hash,
    selection: ModSelection,
    dirty: Arc<AtomicBool>,
    /// Dropping it stops the watching.
    _watcher: RecommendedWatcher,
}

/// Which profiles were verified for which manifest and mod selection, and
/// have not been touched since.
#[derive(Default)]
pub struct VerifyCache {
    entries: Mutex<HashMap<ProfileId, Entry>>,
}

impl VerifyCache {
    /// True when `id` was marked verified for exactly this manifest and
    /// selection and no counted change happened since. The caller then syncs
    /// with `VerifyMode::PresenceOnly`.
    pub fn is_clean(
        &self,
        id: &ProfileId,
        manifest_hash: &Blake3Hash,
        selection: &ModSelection,
    ) -> bool {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.get(id).is_some_and(|e| {
            e.manifest_hash == *manifest_hash
                && e.selection == *selection
                && !e.dirty.load(Ordering::SeqCst)
        })
    }

    /// Records a finished verification and starts watching `watch`. Call it
    /// after the sync, so that its own writes are not seen as changes.
    pub fn mark_verified(
        &self,
        id: &ProfileId,
        manifest_hash: &Blake3Hash,
        selection: &ModSelection,
        watch: &WatchSet,
    ) -> Result<(), VerifyError> {
        let dirty = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&dirty);
        let watcher = start_watcher(watch, move |_| flag.store(true, Ordering::SeqCst))?;
        let entry = Entry {
            manifest_hash: *manifest_hash,
            selection: selection.clone(),
            dirty,
            _watcher: watcher,
        };
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), entry);
        Ok(())
    }

    /// Forgets `id`, e.g. after the manifest or the selection changed.
    pub fn invalidate(&self, id: &ProfileId) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
    }
}

/// Reports changes of the watched paths while the game runs.
pub struct TamperGuard {
    /// Dropping it stops the watching.
    _watcher: RecommendedWatcher,
}

impl TamperGuard {
    /// Every counted event sends its path on the channel.
    pub fn start(
        watch: &WatchSet,
    ) -> Result<(TamperGuard, mpsc::UnboundedReceiver<PathBuf>), VerifyError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let watcher = start_watcher(watch, move |path| {
            if let Some(path) = path {
                // The receiver being gone just means nobody listens any more.
                let _ = tx.send(path);
            }
        })?;
        Ok((TamperGuard { _watcher: watcher }, rx))
    }
}
