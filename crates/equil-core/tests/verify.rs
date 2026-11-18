// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use equil_core::data_dir::Layout;
use equil_core::sync::ModSelection;
use equil_core::verify::{TamperGuard, VerifyCache, WatchSet, watch_set};
use equil_format::hash::Blake3Hash;
use equil_format::manifest::Manifest;
use equil_format::paths::ProfileId;
use equil_format::platform::{Arch, Os, Platform};
use tempfile::TempDir;

const LINUX: Platform = Platform {
    os: Os::Linux,
    arch: Arch::X86_64,
};

const MANIFEST: &str = r#"{
    "format": 1,
    "profile": "main",
    "sequence": 1,
    "launch": {
        "main_class": "net.minecraft.Main",
        "java": {"dir": "runtimes/java17", "executable": "bin/java"}
    },
    "strict": ["mods", "libraries"]
}"#;

struct Env {
    _data: TempDir,
    layout: Layout,
    id: ProfileId,
    game: PathBuf,
    runtime: PathBuf,
    watch: WatchSet,
    hash: Blake3Hash,
    selection: ModSelection,
}

impl Env {
    fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        // Resolved, as `watch_set` reports real paths (/var is a link on macOS).
        let layout = Layout::new(data.path().canonicalize().unwrap());
        let manifest = Manifest::from_json(MANIFEST.as_bytes()).unwrap();
        let id = manifest.profile.clone();
        let game = layout.clients(&id);
        let runtime = layout.java_root().join("runtimes/java17-linux-x86_64");
        write(&game.join("mods/fun.jar"), b"fun");
        write(&game.join("libraries/lib.jar"), b"lib");
        write(&game.join("saves/x"), b"save");
        write(&runtime.join("bin/java"), b"java");
        let watch = watch_set(&layout, &manifest, LINUX, &game);
        Self {
            _data: data,
            layout,
            id,
            game,
            runtime,
            watch,
            hash: Blake3Hash([1; 32]),
            selection: ModSelection::default(),
        }
    }

    fn mark(&self, cache: &VerifyCache) {
        cache
            .mark_verified(&self.id, &self.hash, &self.selection, &self.watch)
            .unwrap();
    }

    fn clean(&self, cache: &VerifyCache) -> bool {
        cache.is_clean(&self.id, &self.hash, &self.selection)
    }
}

fn write(path: &Path, content: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// Polls `cond` for up to 5 s: notification latency differs per OS.
fn eventually(mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn watch_set_covers_strict_paths_and_runtime() {
    let env = Env::new();
    assert_eq!(env.watch.roots, [env.game.clone(), env.runtime.clone()]);
    assert_eq!(
        env.watch.filters,
        [
            env.game.join("mods"),
            env.game.join("libraries"),
            env.runtime.clone()
        ]
    );
}

#[test]
fn missing_runtime_is_a_filter_but_not_a_root() {
    let env = Env::new();
    fs::remove_dir_all(&env.runtime).unwrap();
    let manifest = Manifest::from_json(MANIFEST.as_bytes()).unwrap();
    let set = watch_set(&env.layout, &manifest, LINUX, &env.game);
    assert_eq!(set.roots, std::slice::from_ref(&env.game));
    assert!(set.filters.contains(&env.runtime));
}

#[test]
fn marked_profile_is_clean() {
    let env = Env::new();
    let cache = VerifyCache::default();
    assert!(!env.clean(&cache));
    env.mark(&cache);
    assert!(env.clean(&cache));
}

#[test]
fn editing_a_strict_file_makes_it_dirty() {
    let env = Env::new();
    let cache = VerifyCache::default();
    env.mark(&cache);
    fs::write(env.game.join("mods/fun.jar"), b"hacked").unwrap();
    assert!(eventually(|| !env.clean(&cache)));
}

#[test]
fn changing_the_runtime_makes_it_dirty() {
    let env = Env::new();
    let cache = VerifyCache::default();
    env.mark(&cache);
    fs::write(env.runtime.join("bin/extra"), b"x").unwrap();
    assert!(eventually(|| !env.clean(&cache)));
}

#[test]
fn a_change_outside_strict_paths_keeps_it_clean() {
    let env = Env::new();
    let cache = VerifyCache::default();
    env.mark(&cache);
    fs::write(env.game.join("saves/x"), b"changed").unwrap();
    write(&env.game.join("saves/new/y"), b"new");
    write(&env.game.join("options.txt"), b"o");
    std::thread::sleep(Duration::from_millis(500));
    assert!(env.clean(&cache));
}

#[test]
fn another_selection_or_manifest_is_not_clean() {
    let env = Env::new();
    let cache = VerifyCache::default();
    env.mark(&cache);
    let other = ModSelection(["fun".to_owned()].into());
    assert!(!cache.is_clean(&env.id, &env.hash, &other));
    assert!(!cache.is_clean(&env.id, &Blake3Hash([2; 32]), &env.selection));
    let another: ProfileId = "other".parse().unwrap();
    assert!(!cache.is_clean(&another, &env.hash, &env.selection));
    assert!(env.clean(&cache));
}

#[test]
fn invalidate_forgets_the_profile() {
    let env = Env::new();
    let cache = VerifyCache::default();
    env.mark(&cache);
    cache.invalidate(&env.id);
    assert!(!env.clean(&cache));
}

#[test]
fn marking_again_after_a_change_is_clean_again() {
    let env = Env::new();
    let cache = VerifyCache::default();
    env.mark(&cache);
    fs::write(env.game.join("mods/fun.jar"), b"hacked").unwrap();
    assert!(eventually(|| !env.clean(&cache)));
    env.mark(&cache);
    assert!(env.clean(&cache));
}

#[test]
fn watching_a_missing_directory_fails() {
    let env = Env::new();
    let cache = VerifyCache::default();
    let watch = WatchSet {
        roots: vec![env.game.join("nope")],
        filters: vec![],
    };
    assert!(
        cache
            .mark_verified(&env.id, &env.hash, &env.selection, &watch)
            .is_err()
    );
}

#[test]
fn tamper_guard_reports_a_changed_runtime_file() {
    let env = Env::new();
    let (_guard, mut rx) = TamperGuard::start(&env.watch).unwrap();
    let file = env.runtime.join("bin/java");
    fs::write(&file, b"patched").unwrap();
    let mut seen = Vec::new();
    assert!(eventually(|| {
        while let Ok(p) = rx.try_recv() {
            seen.push(p);
        }
        seen.contains(&file)
    }));
}

#[test]
fn tamper_guard_ignores_events_outside_filters() {
    let env = Env::new();
    let (_guard, mut rx) = TamperGuard::start(&env.watch).unwrap();
    fs::write(env.game.join("saves/x"), b"changed").unwrap();
    write(&env.game.join("options.txt"), b"o");
    // A later event in a counted path proves the earlier ones were delivered.
    let strict = env.game.join("mods/fun.jar");
    fs::write(&strict, b"hacked").unwrap();
    let mut seen = Vec::new();
    assert!(eventually(|| {
        while let Ok(p) = rx.try_recv() {
            seen.push(p);
        }
        seen.contains(&strict)
    }));
    assert!(seen.iter().all(|p| p.starts_with(env.game.join("mods"))));
}

#[test]
fn nothing_is_reported_after_drop() {
    let env = Env::new();
    let (guard, mut rx) = TamperGuard::start(&env.watch).unwrap();
    drop(guard);
    fs::write(env.game.join("mods/fun.jar"), b"hacked").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    // Either the channel is closed or empty, but never carries an event.
    assert!(rx.try_recv().is_err());
}

/// A data directory reached through a link, as when the home directory or a
/// drive is a symlink. Watch backends report real paths.
#[cfg(unix)]
#[test]
fn watch_set_resolves_links_in_the_data_dir() {
    let base = tempfile::tempdir().unwrap();
    let real_data = base.path().join("real");
    fs::create_dir_all(&real_data).unwrap();
    let linked_data = base.path().join("link");
    std::os::unix::fs::symlink(&real_data, &linked_data).unwrap();

    let layout = Layout::new(&linked_data);
    let manifest = Manifest::from_json(MANIFEST.as_bytes()).unwrap();
    let game = layout.clients(&manifest.profile);
    write(&game.join("libraries/lib.jar"), b"lib");
    write(
        &layout
            .java_root()
            .join("runtimes/java17-linux-x86_64/bin/java"),
        b"java",
    );

    let set = watch_set(&layout, &manifest, LINUX, &game);
    let real_game = real_data.canonicalize().unwrap().join("clients/main");
    let real_runtime = real_data
        .canonicalize()
        .unwrap()
        .join("java/runtimes/java17-linux-x86_64");
    assert_eq!(set.roots, [real_game.clone(), real_runtime.clone()]);
    // `mods` does not exist, but its parent is resolved all the same.
    assert_eq!(
        set.filters,
        [
            real_game.join("mods"),
            real_game.join("libraries"),
            real_runtime
        ]
    );

    let (_guard, mut rx) = TamperGuard::start(&set).unwrap();
    let lib = real_game.join("libraries/lib.jar");
    fs::write(&lib, b"patched").unwrap();
    let mut seen = Vec::new();
    assert!(eventually(|| {
        while let Ok(p) = rx.try_recv() {
            seen.push(p);
        }
        seen.contains(&lib)
    }));
}

#[cfg(unix)]
#[test]
fn a_strict_edit_through_a_linked_data_dir_makes_it_dirty() {
    let base = tempfile::tempdir().unwrap();
    let real_data = base.path().join("real");
    fs::create_dir_all(&real_data).unwrap();
    let linked_data = base.path().join("link");
    std::os::unix::fs::symlink(&real_data, &linked_data).unwrap();

    let layout = Layout::new(&linked_data);
    let manifest = Manifest::from_json(MANIFEST.as_bytes()).unwrap();
    let game = layout.clients(&manifest.profile);
    write(&game.join("mods/fun.jar"), b"fun");
    write(
        &layout
            .java_root()
            .join("runtimes/java17-linux-x86_64/bin/java"),
        b"java",
    );
    let set = watch_set(&layout, &manifest, LINUX, &game);

    let cache = VerifyCache::default();
    let (hash, selection) = (Blake3Hash([1; 32]), ModSelection::default());
    cache
        .mark_verified(&manifest.profile, &hash, &selection, &set)
        .unwrap();
    assert!(cache.is_clean(&manifest.profile, &hash, &selection));
    fs::write(game.join("mods/fun.jar"), b"hacked").unwrap();
    assert!(eventually(|| !cache.is_clean(
        &manifest.profile,
        &hash,
        &selection
    )));
}
