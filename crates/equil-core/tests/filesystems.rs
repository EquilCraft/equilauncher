//! Alt copies, data moves and the tamper guard on every file system of the M9
//! matrix.
//!
//! `EQUIL_FS_DIRS` lists the directories to run in (the OS path-list syntax);
//! unset or empty means the system temp dir only. The scripts in
//! `.github/scripts/` mount one image per file system and set it.
// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use equil_core::alt::{AltWarning, cleanup_leftovers, create, links_supported};
use equil_core::data_dir::{InstanceLock, Layout, move_data};
use equil_core::verify::{TamperGuard, WatchSet};
use equil_format::manifest::Linked;
use equil_format::paths::{ProfileId, RelPath};

fn fs_dirs() -> Vec<PathBuf> {
    let value = std::env::var_os("EQUIL_FS_DIRS").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&value)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    if dirs.is_empty() {
        vec![std::env::temp_dir()]
    } else {
        dirs
    }
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

/// True when the file system keeps the executable bit: both chmods are
/// accepted and read back.
#[cfg(unix)]
fn keeps_modes(dir: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    let probe = dir.join("mode-probe");
    if fs::write(&probe, b"x").is_err() {
        return false;
    }
    let mode_of = |mode: u32| {
        fs::set_permissions(&probe, fs::Permissions::from_mode(mode))
            .ok()
            .and_then(|()| fs::metadata(&probe).ok())
            .map(|m| m.permissions().mode() & 0o111)
    };
    let keeps = mode_of(0o755) == Some(0o111) && mode_of(0o644) == Some(0);
    let _ = fs::remove_file(&probe);
    keeps
}

/// True when the file system keeps a change time of its own: setting the
/// modification time does not set the change time to it. FAT and exFAT keep
/// none.
#[cfg(unix)]
fn keeps_change_time(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    let probe = dir.join("ctime-probe");
    let file = fs::File::create(&probe).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
    drop(file);
    let meta = fs::metadata(&probe).unwrap();
    fs::remove_file(&probe).unwrap();
    meta.ctime() != meta.mtime()
}

fn clone_supported(dir: &Path) -> bool {
    let from = dir.join("clone-from");
    let to = dir.join("clone-to");
    let result = fs::write(&from, b"clone me").is_ok() && reflink_copy::reflink(&from, &to).is_ok();
    let _ = fs::remove_file(&from);
    let _ = fs::remove_file(&to);
    result
}

fn write(path: &Path, content: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// An alt copy with `config` linked, and its removal.
fn check_alt_copy(dir: &Path, links: bool) {
    let layout = Layout::new(dir.join("data"));
    let id = ProfileId::new("main").unwrap();
    let real = layout.clients(&id);
    write(&real.join("config/options.txt"), b"fov=70");
    write(&real.join("libraries/lib.jar"), b"library");
    let linked = Linked::Dirs(vec![RelPath::new("config").unwrap()]);

    let copy = create(&layout, &id, &real, &linked).unwrap();
    assert!(copy.owned);
    let config = copy.dir.join("config");
    assert_eq!(fs::read(config.join("options.txt")).unwrap(), b"fov=70");
    assert_eq!(
        fs::read(copy.dir.join("libraries/lib.jar")).unwrap(),
        b"library"
    );
    if links {
        assert!(copy.warnings.is_empty(), "{:?}", copy.warnings);
        assert!(fs::symlink_metadata(&config).unwrap().is_symlink());
        write(&config.join("new.txt"), b"through the link");
        assert_eq!(
            fs::read(real.join("config/new.txt")).unwrap(),
            b"through the link"
        );
    } else {
        assert_eq!(copy.warnings, vec![AltWarning::LinksUnsupported]);
        assert!(!fs::symlink_metadata(&config).unwrap().is_symlink());
    }

    copy.remove().unwrap();
    assert_eq!(
        fs::read(real.join("config/options.txt")).unwrap(),
        b"fov=70"
    );
    assert_eq!(fs::read_dir(layout.alts()).unwrap().count(), 0);
}

/// A leftover copy holding a link to a directory outside it.
fn check_cleanup_keeps_link_targets(dir: &Path) {
    let layout = Layout::new(dir.join("cleanup"));
    let outside = dir.join("outside");
    write(&outside.join("keep.txt"), b"keep");
    let leftover = layout.alts().join("main-dead");
    fs::create_dir_all(&leftover).unwrap();
    write(&leftover.join("own.txt"), b"own");
    link_dir(&outside, &leftover.join("link")).unwrap();

    assert_eq!(cleanup_leftovers(&layout).unwrap(), 1);
    assert!(!leftover.exists());
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"keep");
}

/// Moves a data directory from the default temp dir into `dir` and back.
fn check_move_data(dir: &Path) {
    let default_tmp = tempfile::tempdir().unwrap();
    let default = default_tmp.path().join("default");
    let from = Layout::new(&default);
    write(&from.root().join("clients/main/mods/a.jar"), b"mod a");
    write(&from.root().join("assets/x"), b"asset");
    write(&from.root().join("run.sh"), b"#!/bin/sh\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            from.root().join("run.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }

    let mut lock = InstanceLock::acquire(&default).unwrap();
    let target = dir.join("moved");
    // Where the file system keeps modes, the executable bit must survive.
    #[cfg(unix)]
    let modes = keeps_modes(dir);

    let moved = move_data(&mut lock, &default, &from, &target).unwrap();
    assert_content(moved.root());
    #[cfg(unix)]
    if modes {
        assert_executable(&moved.root().join("run.sh"));
    }

    let back = move_data(&mut lock, &default, &moved, &default).unwrap();
    assert_content(back.root());
    assert!(!target.join("clients").exists());
    #[cfg(unix)]
    if modes {
        assert_executable(&back.root().join("run.sh"));
    }
}

#[cfg(unix)]
fn assert_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let mode = fs::metadata(path).unwrap().permissions().mode();
    assert_ne!(
        mode & 0o111,
        0,
        "{} lost the executable bit",
        path.display()
    );
}

fn assert_content(root: &Path) {
    assert_eq!(
        fs::read(root.join("clients/main/mods/a.jar")).unwrap(),
        b"mod a"
    );
    assert_eq!(fs::read(root.join("assets/x")).unwrap(), b"asset");
    assert_eq!(fs::read(root.join("run.sh")).unwrap(), b"#!/bin/sh\n");
}

/// A strict file changed in place and given back its size and modification
/// time is reported. Where the watchers compare stamps (macOS), FAT and exFAT
/// keep no change time that would show it.
fn check_guard_sees_an_undone_change(dir: &Path) {
    let root = dir.canonicalize().unwrap().join("guard");
    let jar = root.join("mods/fun.jar");
    write(&jar, b"fun");
    let mtime = fs::metadata(&jar).unwrap().modified().unwrap();
    let set = WatchSet {
        roots: vec![root.clone()],
        filters: vec![root.join("mods")],
    };
    let (guard, mut rx) = TamperGuard::start(&set).unwrap();

    fs::write(&jar, b"FUN").unwrap();
    fs::File::options()
        .write(true)
        .open(&jar)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !seen.contains(&jar) && Instant::now() < deadline {
        while let Ok(path) = rx.try_recv() {
            seen.push(path);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(guard);
    assert!(seen.contains(&jar), "{}: {seen:?}", dir.display());
}

#[test]
fn alt_copies_and_data_moves_work_in_every_directory() {
    for dir in fs_dirs() {
        assert!(
            dir.is_dir(),
            "EQUIL_FS_DIRS entry {} is not a directory",
            dir.display()
        );
        let fresh = tempfile::tempdir_in(&dir).unwrap();
        let root = fresh.path();

        let links = links_supported(root);
        let clone = clone_supported(root);
        println!(
            "{}: links {}, clone {}",
            dir.display(),
            if links { "yes" } else { "no" },
            if clone { "yes" } else { "no" },
        );

        check_alt_copy(root, links);
        if links {
            check_cleanup_keeps_link_targets(root);
        }
        check_move_data(root);
    }
}

#[test]
fn the_tamper_guard_sees_an_undone_change_in_every_directory() {
    for dir in fs_dirs() {
        let fresh = tempfile::tempdir_in(&dir).unwrap();
        // The macOS watchers compare stamps only where a clone works, which
        // needs a change time of the file system's own.
        #[cfg(unix)]
        {
            let clone = clone_supported(fresh.path());
            let ctime = keeps_change_time(fresh.path());
            println!(
                "{}: clone {}, own change time {}",
                dir.display(),
                if clone { "yes" } else { "no" },
                if ctime { "yes" } else { "no" },
            );
            assert!(
                !clone || ctime,
                "{} clones but keeps no change time",
                dir.display()
            );
        }
        check_guard_sees_an_undone_change(fresh.path());
    }
}
