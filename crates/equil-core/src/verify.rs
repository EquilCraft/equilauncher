//! Remembering that a profile was verified, and watching for tampering.
//!
//! Both rely on OS file notifications over the strict paths and the Java
//! runtime, never on file times alone. The cache lives in memory only: after
//! a restart the first Play hashes everything again.
//!
//! On macOS a new FSEvents stream can still report changes made just before
//! it started: the kernel hands them to `fseventsd` late, and they get event
//! ids after the stream's "now". A watch started right after a sync would
//! see the sync's own writes. So there a watcher writes a marker file into
//! its first root and counts only the events that come after the marker's.
//!
//! FSEvents also reports events that change nothing. XNU's `clonefile` adds
//! an event for the source of an APFS clone as well as for the clone, and an
//! alt copy clones the client of a running game. So on macOS, when a file can
//! be cloned in its first root, a watcher stamps every path under its filters
//! on that device before it starts (see [`stamp`]) and does not count an
//! event on a path whose stamp is still the same: the change time in a stamp
//! moves with every change, also one undone since, and no program can set it
//! back. A rescan event always counts, since it stands for changes under its
//! path that the path's own stamp cannot show.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc as std_mpsc};
use std::time::Duration;

use equil_format::hash::Blake3Hash;
use equil_format::manifest::Manifest;
use equil_format::paths::ProfileId;
use equil_format::platform::Platform;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::data_dir::Layout;
use crate::sync::ModSelection;

mod stamp;

use stamp::{Snapshot, cloning_device};

/// What a watcher does about the quirks of FSEvents (see the module docs).
#[derive(Debug, Clone, Copy)]
struct Quirks {
    /// Wait for the event of a marker before counting events: only FSEvents
    /// reports changes from before the watch began.
    settle: bool,
    /// Count no event on a path whose stamp is still the same: only FSEvents
    /// reports events that change nothing.
    stamps: bool,
}

/// The quirks of this OS's backend.
const QUIRKS: Quirks = Quirks {
    settle: cfg!(target_os = "macos"),
    stamps: cfg!(target_os = "macos"),
};
/// How long a watcher waits for the event of its marker. After that it
/// counts every event, as a watcher without a marker does.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(5);
/// The start of a marker's file name; a random id follows.
const MARKER_PREFIX: &str = ".equil-watch-";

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

/// Whether an event on `path` counts: the path is under a filter, and the
/// event is a rescan or the path's stamp in `snapshot` no longer holds.
fn counts(set: &WatchSet, snapshot: Option<&Snapshot>, rescan: bool, path: &Path) -> bool {
    set.counts(path) && (rescan || !snapshot.is_some_and(|s| s.unchanged(path)))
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
/// error, since then something may have been missed. With `quirks.settle`,
/// events before the one of the watcher's marker do not count (see the module
/// docs); the call then blocks until that event has come, at most
/// [`SETTLE_TIMEOUT`]. With `quirks.stamps`, where a file can be cloned in the
/// first root, an event on a path that is still as it was when the call began
/// does not count.
fn start_watcher(
    set: &WatchSet,
    quirks: Quirks,
    mut on_hit: impl FnMut(Option<PathBuf>) + Send + 'static,
) -> Result<RecommendedWatcher, VerifyError> {
    // Before the watch: a change after its start must not be in the stamps.
    let snapshot = quirks
        .stamps
        .then(|| set.roots.first().and_then(|root| cloning_device(root)))
        .flatten()
        .map(|dev| Snapshot::take(&set.filters, dev));
    let filters = set.clone();
    let marker: OsString = format!("{MARKER_PREFIX}{}", Uuid::new_v4().simple()).into();
    let armed = Arc::new(AtomicBool::new(!quirks.settle));
    let (marker_seen, marker_rx) = std_mpsc::channel();
    let handler_marker = marker.clone();
    let handler_armed = Arc::clone(&armed);
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let event = match res {
            Ok(event) => event,
            Err(_) => return on_hit(None),
        };
        // The marker's own events never count; the first one arms the watcher.
        let marker_event = event
            .paths
            .iter()
            .any(|p| p.file_name() == Some(handler_marker.as_os_str()));
        if marker_event {
            if !handler_armed.swap(true, Ordering::SeqCst) {
                // Nobody waits any more after a timeout; that is fine.
                let _ = marker_seen.send(());
            }
            return;
        }
        // A change from before the watch began.
        if !handler_armed.load(Ordering::SeqCst) {
            return;
        }
        // Opening or reading a file is not a change.
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        if event.paths.is_empty() {
            return on_hit(None);
        }
        let rescan = event.need_rescan();
        for path in event.paths {
            if counts(&filters, snapshot.as_ref(), rescan, &path) {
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
    if quirks.settle {
        wait_for_marker(set.roots.first(), &marker, &marker_rx);
        armed.store(true, Ordering::SeqCst);
    }
    Ok(watcher)
}

/// Writes the marker `name` into `root`, waits until the watcher has seen it
/// and removes it. A failure only costs the wait: the caller arms the watcher
/// anyway.
fn wait_for_marker(root: Option<&PathBuf>, name: &OsString, seen: &std_mpsc::Receiver<()>) {
    let Some(root) = root else {
        return;
    };
    let path = root.join(name);
    if let Err(error) = fs::write(&path, b"") {
        tracing::warn!("cannot write the watch marker {}: {error}", path.display());
        return;
    }
    if seen.recv_timeout(SETTLE_TIMEOUT).is_err() {
        tracing::warn!(
            "the file watcher did not report {} within {SETTLE_TIMEOUT:?}",
            path.display()
        );
    }
    if let Err(error) = fs::remove_file(&path) {
        tracing::warn!("cannot remove the watch marker {}: {error}", path.display());
    }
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
        let watcher = start_watcher(watch, QUIRKS, move |_| {
            flag.store(true, Ordering::SeqCst);
        })?;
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
    /// Set on drop. Some backends stop after the drop has returned (the
    /// Windows one does), so the handler checks it before every send.
    stopped: Arc<AtomicBool>,
}

impl TamperGuard {
    /// Every counted event sends its path on the channel, until the guard is
    /// dropped.
    pub fn start(
        watch: &WatchSet,
    ) -> Result<(TamperGuard, mpsc::UnboundedReceiver<PathBuf>), VerifyError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let handler_stopped = Arc::clone(&stopped);
        let watcher = start_watcher(watch, QUIRKS, move |path| {
            if let Some(path) = path
                && !handler_stopped.load(Ordering::SeqCst)
            {
                // The receiver being gone just means nobody listens any more.
                let _ = tx.send(path);
            }
        })?;
        let guard = TamperGuard {
            _watcher: watcher,
            stopped,
        };
        Ok((guard, rx))
    }
}

impl Drop for TamperGuard {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use std::time::Instant;

    use super::*;

    /// The marker barrier that macOS needs, run on the backend of this OS:
    /// the watcher arms on its marker without waiting for the timeout,
    /// removes it, never reports it, and reports what changes after it.
    #[test]
    fn a_settled_watcher_arms_on_its_marker_and_never_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let set = WatchSet {
            roots: vec![root.clone()],
            filters: vec![root.clone()],
        };
        let (tx, rx) = std_mpsc::channel();
        let started = Instant::now();
        let quirks = Quirks {
            settle: true,
            stamps: false,
        };
        let watcher = start_watcher(&set, quirks, move |path| {
            let _ = tx.send(path);
        })
        .unwrap();
        assert!(
            started.elapsed() < SETTLE_TIMEOUT,
            "the marker was not seen"
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

        let file = root.join("changed");
        fs::write(&file, b"x").unwrap();
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen.contains(&Some(file.clone())) && Instant::now() < deadline {
            if let Ok(path) = rx.recv_timeout(Duration::from_millis(50)) {
                seen.push(path);
            }
        }
        drop(watcher);
        assert!(seen.contains(&Some(file.clone())), "{seen:?}");
        let marker = |path: &Option<PathBuf>| {
            path.as_ref()
                .and_then(|p| p.file_name())
                .is_some_and(|name| name.to_string_lossy().starts_with(MARKER_PREFIX))
        };
        assert!(!seen.iter().any(marker), "{seen:?}");
    }

    /// What the backend itself reports, for the message of a failed test.
    fn record_raw(root: &Path) -> (RecommendedWatcher, Arc<Mutex<Vec<String>>>) {
        let raw = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&raw);
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            // Windows may still deliver after the drop, also after a failed
            // assertion poisoned the lock.
            sink.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(format!("{res:?}"));
        })
        .unwrap();
        watcher.watch(root, RecursiveMode::Recursive).unwrap();
        (watcher, raw)
    }

    /// Copying a watched file out of the watch changes nothing and is not
    /// reported, also where the copy is a clone: an alt copy is made from
    /// the client of a running game.
    #[test]
    fn a_clone_of_a_watched_file_is_not_reported() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("client");
        let libraries = root.join("libraries");
        let mods = root.join("mods");
        fs::create_dir_all(&libraries).unwrap();
        fs::create_dir_all(&mods).unwrap();
        let lib = libraries.join("lib.jar");
        // In another folder: Windows also reports the folder of a written file.
        let canary = mods.join("canary");
        fs::write(&lib, b"library").unwrap();
        fs::write(&canary, b"x").unwrap();
        let set = WatchSet {
            roots: vec![root.clone()],
            filters: vec![libraries.clone(), mods],
        };
        let (tx, rx) = std_mpsc::channel();
        let watcher = start_watcher(&set, QUIRKS, move |path| {
            let _ = tx.send(path);
        })
        .unwrap();
        let (raw_watcher, raw) = record_raw(&root);

        crate::copy::clone_or_copy_file(&lib, &base.join("clone.jar")).unwrap();
        // Events come in order: once the canary's has come, so has the clone's.
        fs::write(&canary, b"changed").unwrap();
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen.contains(&Some(canary.clone())) && Instant::now() < deadline {
            if let Ok(path) = rx.recv_timeout(Duration::from_millis(50)) {
                seen.push(path);
            }
        }
        drop(watcher);
        drop(raw_watcher);
        let raw = raw.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert!(seen.contains(&Some(canary.clone())), "{seen:?}");
        assert!(
            !seen.iter().flatten().any(|p| p.starts_with(&libraries)),
            "{seen:?}\nthe backend reported: {raw:#?}"
        );
    }

    /// Stamps on the backend of this OS: every change is still reported,
    /// also a new file.
    #[test]
    fn a_watcher_with_stamps_still_reports_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let strict = root.join("mods");
        fs::create_dir_all(&strict).unwrap();
        let changed = strict.join("fun.jar");
        fs::write(&changed, b"fun").unwrap();
        let set = WatchSet {
            roots: vec![root.clone()],
            filters: vec![strict.clone()],
        };
        let (tx, rx) = std_mpsc::channel();
        let quirks = Quirks {
            settle: QUIRKS.settle,
            stamps: true,
        };
        let watcher = start_watcher(&set, quirks, move |path| {
            let _ = tx.send(path);
        })
        .unwrap();

        fs::write(&changed, b"hacked").unwrap();
        let added = strict.join("cheat.jar");
        fs::write(&added, b"cheat").unwrap();
        let wanted = [Some(changed), Some(added)];
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !wanted.iter().all(|w| seen.contains(w)) && Instant::now() < deadline {
            if let Ok(path) = rx.recv_timeout(Duration::from_millis(50)) {
                seen.push(path);
            }
        }
        drop(watcher);
        assert!(wanted.iter().all(|w| seen.contains(w)), "{seen:?}");
    }

    /// An event on a path under a filter is left out only when the path's
    /// stamp still holds and the event is no rescan.
    #[cfg(unix)]
    #[test]
    fn only_an_unchanged_path_outside_a_rescan_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let strict = root.join("libraries");
        fs::create_dir_all(&strict).unwrap();
        let lib = strict.join("lib.jar");
        fs::write(&lib, b"library").unwrap();
        let outside = root.join("options.txt");
        fs::write(&outside, b"fov=70").unwrap();
        let set = WatchSet {
            roots: vec![root.clone()],
            filters: vec![strict.clone()],
        };
        let dev = std::os::unix::fs::MetadataExt::dev(&fs::metadata(&root).unwrap());
        let snapshot = Snapshot::take(&set.filters, dev);

        assert!(!counts(&set, Some(&snapshot), false, &lib));
        assert!(!counts(&set, Some(&snapshot), false, &strict));
        assert!(counts(&set, Some(&snapshot), true, &lib));
        assert!(counts(&set, None, false, &lib));
        assert!(!counts(&set, Some(&snapshot), true, &outside));
        fs::write(&lib, b"hacked library").unwrap();
        assert!(counts(&set, Some(&snapshot), false, &lib));
    }
}
