// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::Path;
use std::time::Duration;

use equil_core::data_dir::{
    DataDirError, InstanceLock, Layout, default_root_for, move_data, resolve,
};
use equil_core::locks::{
    FileLock, LockError, lock_named, lock_sync, try_lock_play, try_lock_run, try_lock_runtime,
};
use equil_format::paths::{ProfileId, RelPath};
use equil_format::platform::Os;
use tempfile::TempDir;
use uuid::Uuid;

fn id(s: &str) -> ProfileId {
    ProfileId::new(s).unwrap()
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn default_root_per_os() {
    let home = Path::new("/home/p");
    let roaming = Path::new("/roaming");
    assert_eq!(
        default_root_for(Os::Windows, home, roaming, "proj"),
        roaming.join("proj")
    );
    for os in [Os::Linux, Os::Macos, Os::Bsd] {
        assert_eq!(
            default_root_for(os, home, roaming, "proj"),
            home.join(".proj")
        );
    }
}

#[test]
fn layout_paths() {
    let layout = Layout::new("/data");
    let p = id("main");
    assert_eq!(layout.root(), Path::new("/data"));
    assert_eq!(layout.clients(&p), Path::new("/data/clients/main"));
    assert_eq!(layout.java_root(), Path::new("/data/java"));
    assert_eq!(layout.assets(), Path::new("/data/assets"));
    assert_eq!(layout.state(&p), Path::new("/data/state/main.json"));
    assert_eq!(layout.locks(), Path::new("/data/locks"));
    assert_eq!(layout.alts(), Path::new("/data/alts"));
}

#[test]
fn resolve_with_and_without_pointer() {
    let tmp = TempDir::new().unwrap();
    let default = tmp.path().join("default");
    assert_eq!(resolve(&default).unwrap().root(), default);

    fs::create_dir_all(&default).unwrap();
    assert_eq!(resolve(&default).unwrap().root(), default);

    fs::write(default.join("relocated.txt"), "/elsewhere/data\n").unwrap();
    assert_eq!(
        resolve(&default).unwrap().root(),
        Path::new("/elsewhere/data")
    );

    fs::write(default.join("relocated.txt"), "  \n").unwrap();
    assert_eq!(resolve(&default).unwrap().root(), default);
}

fn fill(root: &Path) {
    fs::create_dir_all(root.join("clients/main/mods")).unwrap();
    fs::write(root.join("clients/main/mods/a.jar"), b"jar").unwrap();
    fs::create_dir_all(root.join("assets/objects/ab")).unwrap();
    fs::write(root.join("assets/objects/ab/abc"), b"obj").unwrap();
    fs::write(root.join("accounts.json"), b"{}").unwrap();
}

#[test]
fn move_there_and_back() {
    let tmp = TempDir::new().unwrap();
    let default = tmp.path().join("default");
    let target = tmp.path().join("elsewhere/data");
    let mut lock = InstanceLock::acquire(&default).unwrap();
    let from = resolve(&default).unwrap();
    fill(from.root());
    #[cfg(unix)]
    {
        fs::create_dir_all(from.root().join("java/jre")).unwrap();
        std::os::unix::fs::symlink("jre", from.root().join("java/current")).unwrap();
        // A link to something outside; it must stay a link.
        std::os::unix::fs::symlink(tmp.path(), from.root().join("outside")).unwrap();
    }

    let moved = move_data(&mut lock, &default, &from, &target).unwrap();
    assert_eq!(moved.root(), target);
    assert_eq!(names(&default), ["instance.lock", "relocated.txt"]);
    assert_eq!(resolve(&default).unwrap().root(), target);
    assert_eq!(
        fs::read(target.join("clients/main/mods/a.jar")).unwrap(),
        b"jar"
    );
    assert_eq!(
        fs::read(target.join("assets/objects/ab/abc")).unwrap(),
        b"obj"
    );
    #[cfg(unix)]
    {
        let link = target.join("java/current");
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("jre"));
        let outside = target.join("outside");
        assert!(
            fs::symlink_metadata(&outside)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        // The linked directory itself was not touched.
        assert!(tmp.path().join("default").exists());
    }

    // And back: the pointer goes away.
    let back = move_data(&mut lock, &default, &moved, &default).unwrap();
    assert_eq!(back.root(), default);
    assert!(!default.join("relocated.txt").exists());
    assert_eq!(resolve(&default).unwrap().root(), default);
    assert_eq!(fs::read(default.join("accounts.json")).unwrap(), b"{}");
    assert!(names(&target).is_empty());
}

#[test]
fn move_into_empty_existing_dir() {
    let tmp = TempDir::new().unwrap();
    let default = tmp.path().join("default");
    let target = tmp.path().join("empty");
    fs::create_dir(&target).unwrap();
    let mut lock = InstanceLock::acquire(&default).unwrap();
    let from = Layout::new(&default);
    fill(from.root());
    move_data(&mut lock, &default, &from, &target).unwrap();
    assert!(target.join("accounts.json").exists());
}

#[test]
fn move_keeps_the_single_instance_files_in_the_default_root() {
    let tmp = TempDir::new().unwrap();
    let default = tmp.path().join("default");
    let target = tmp.path().join("elsewhere");
    let mut lock = InstanceLock::acquire(&default).unwrap();
    let from = resolve(&default).unwrap();
    fill(from.root());
    fs::write(default.join("launcher.lock"), b"").unwrap();
    fs::write(default.join("launcher.sock"), b"").unwrap();

    let moved = move_data(&mut lock, &default, &from, &target).unwrap();
    assert_eq!(
        names(&default),
        [
            "instance.lock",
            "launcher.lock",
            "launcher.sock",
            "relocated.txt"
        ]
    );
    assert!(!target.join("launcher.lock").exists());

    // Moving back onto the default root is not blocked by them either.
    move_data(&mut lock, &default, &moved, &default).unwrap();
    assert!(default.join("launcher.lock").exists());
    assert!(default.join("accounts.json").exists());
}

#[test]
fn move_keeps_the_install_dir_in_the_default_root() {
    let tmp = TempDir::new().unwrap();
    let default = tmp.path().join("default");
    let target = tmp.path().join("elsewhere");
    let mut lock = InstanceLock::acquire(&default).unwrap();
    let from = resolve(&default).unwrap();
    fill(from.root());
    let install = default.join("launcher");
    fs::create_dir_all(&install).unwrap();
    fs::write(install.join("install.json"), b"{}").unwrap();
    fs::write(install.join("launcher"), b"bin").unwrap();

    let moved = move_data(&mut lock, &default, &from, &target).unwrap();
    assert_eq!(fs::read(install.join("launcher")).unwrap(), b"bin");
    assert_eq!(fs::read(install.join("install.json")).unwrap(), b"{}");
    assert!(!target.join("launcher").exists());
    assert!(target.join("accounts.json").exists());
    assert!(names(&default).contains(&"launcher".to_owned()));

    // Moving back onto the default root is not blocked by it, and it stays.
    move_data(&mut lock, &default, &moved, &default).unwrap();
    assert_eq!(fs::read(install.join("launcher")).unwrap(), b"bin");
    assert!(default.join("accounts.json").exists());
}

#[test]
fn move_rejects_non_empty_target_and_changes_nothing() {
    let tmp = TempDir::new().unwrap();
    let default = tmp.path().join("default");
    let target = tmp.path().join("busy");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("x"), b"x").unwrap();
    let mut lock = InstanceLock::acquire(&default).unwrap();
    let from = Layout::new(&default);
    fill(from.root());
    let err = move_data(&mut lock, &default, &from, &target).unwrap_err();
    assert!(matches!(err, DataDirError::TargetNotEmpty(_)), "{err:?}");
    assert!(default.join("accounts.json").exists());
    assert!(!default.join("relocated.txt").exists());
}

#[test]
fn move_rejects_target_inside_source() {
    let tmp = TempDir::new().unwrap();
    let default = tmp.path().join("default");
    let mut lock = InstanceLock::acquire(&default).unwrap();
    let from = Layout::new(&default);
    fill(from.root());
    for target in [default.clone(), default.join("sub/dir")] {
        let err = move_data(&mut lock, &default, &from, &target).unwrap_err();
        assert!(
            matches!(err, DataDirError::TargetInsideSource(_)),
            "{err:?}"
        );
    }
}

#[test]
fn second_instance_blocks_moving() {
    let tmp = TempDir::new().unwrap();
    let default = tmp.path().join("default");
    let target = tmp.path().join("elsewhere");
    let mut first = InstanceLock::acquire(&default).unwrap();
    let second = InstanceLock::acquire(&default).unwrap();
    let from = Layout::new(&default);
    fill(from.root());

    let err = move_data(&mut first, &default, &from, &target).unwrap_err();
    assert!(
        matches!(err, DataDirError::OtherInstancesRunning),
        "{err:?}"
    );
    assert!(default.join("accounts.json").exists());
    assert!(!target.exists());

    // The first instance is back to a shared lock: once the other one is
    // gone the move works.
    drop(second);
    move_data(&mut first, &default, &from, &target).unwrap();
    assert!(target.join("accounts.json").exists());
}

#[test]
fn shared_instance_locks_coexist() {
    let tmp = TempDir::new().unwrap();
    let a = InstanceLock::acquire(tmp.path()).unwrap();
    let b = InstanceLock::acquire(tmp.path()).unwrap();
    drop((a, b));
}

#[tokio::test]
async fn lock_sync_serializes() {
    let tmp = TempDir::new().unwrap();
    let layout = Layout::new(tmp.path());
    let p = id("main");
    let first = lock_sync(&layout, &p).await.unwrap();
    assert!(layout.locks().join("main.sync.lock").exists());

    let second = tokio::spawn({
        let layout = layout.clone();
        let p = p.clone();
        async move { lock_sync(&layout, &p).await.unwrap() }
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!second.is_finished());

    // Another profile is independent.
    let other = lock_sync(&layout, &id("other")).await.unwrap();
    drop(other);

    drop(first);
    let _second = tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn named_locks_serialize() {
    let tmp = TempDir::new().unwrap();
    let layout = Layout::new(tmp.path());
    let first = lock_named(&layout, "assets").await.unwrap();
    assert!(layout.locks().join("assets.lock").exists());
    let second = tokio::spawn({
        let layout = layout.clone();
        async move { lock_named(&layout, "assets").await.unwrap() }
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!second.is_finished());
    drop(first);
    tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn run_lock_is_exclusive() {
    let tmp = TempDir::new().unwrap();
    let layout = Layout::new(tmp.path());
    let p = id("main");
    let held = try_lock_run(&layout, &p).await.unwrap();
    assert!(held.is_some());
    assert!(try_lock_run(&layout, &p).await.unwrap().is_none());
    assert!(try_lock_run(&layout, &id("other")).await.unwrap().is_some());
    drop(held);
    assert!(try_lock_run(&layout, &p).await.unwrap().is_some());
}

#[tokio::test]
async fn play_lock_is_per_profile_and_account() {
    let tmp = TempDir::new().unwrap();
    let layout = Layout::new(tmp.path());
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let held = try_lock_play(&layout, &id("main"), a).await.unwrap();
    assert!(held.is_some());
    assert!(
        try_lock_play(&layout, &id("main"), a)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        try_lock_play(&layout, &id("main"), b)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        try_lock_play(&layout, &id("other"), a)
            .await
            .unwrap()
            .is_some()
    );
    drop(held);
    assert!(
        try_lock_play(&layout, &id("main"), a)
            .await
            .unwrap()
            .is_some()
    );
}

/// Starts `attempt` while `held` is held, so that its first try fails and it
/// waits, then lets `held` go: a later try of `attempt` must take the lock.
/// No clock decides the order, so a slow machine cannot change the outcome.
async fn taken_after_the_holder_lets_go(
    held: Option<FileLock>,
    attempt: impl Future<Output = Result<Option<FileLock>, LockError>>,
) {
    assert!(held.is_some());
    let mut attempt = std::pin::pin!(attempt);
    // The first poll makes the first try, which fails while `held` is held.
    tokio::select! {
        biased;
        _ = &mut attempt => panic!("the first try must wait for the holder"),
        () = std::future::ready(()) => {}
    }
    drop(held);
    assert!(attempt.await.unwrap().is_some());
}

#[tokio::test]
async fn try_locks_wait_briefly_for_a_holder_that_lets_go() {
    let tmp = TempDir::new().unwrap();
    let layout = Layout::new(tmp.path());
    let account = Uuid::from_u128(1);
    let runtime = RelPath::new("runtimes/java17").unwrap();

    let held = try_lock_run(&layout, &id("main")).await.unwrap();
    taken_after_the_holder_lets_go(held, try_lock_run(&layout, &id("main"))).await;

    let held = try_lock_play(&layout, &id("main"), account).await.unwrap();
    taken_after_the_holder_lets_go(held, try_lock_play(&layout, &id("main"), account)).await;

    let held = try_lock_runtime(&layout, &runtime).await.unwrap();
    taken_after_the_holder_lets_go(held, try_lock_runtime(&layout, &runtime)).await;
}
